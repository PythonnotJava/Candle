use std::collections::{HashMap, HashSet};

use candle_ast::*;
use candle_source::Span;

use super::{error, LowerError};
use crate::ParallelReductionOp;

type ParallelPlanKey = (u32, u32, u32);

#[derive(Default, Clone)]
pub(super) struct ParallelForPlan {
    /// One entry per independent reduction, or a single plain (non-reducing)
    /// run. A body with several reducible statements is split by loop fission:
    /// each statement becomes its own task, and each task runs its own
    /// `parallel for` over the same range.
    pub(super) runs: Vec<ParallelForRun>,
}

#[derive(Clone)]
pub(super) struct ParallelForRun {
    pub(super) function: String,
    pub(super) reduction: Option<String>,
    pub(super) reduction_op: Option<crate::ParallelReductionOp>,
}

#[derive(Default)]
pub(super) struct ParallelPlans {
    pub(super) sections: HashMap<ParallelPlanKey, Vec<Vec<String>>>,
    pub(super) loops: HashMap<ParallelPlanKey, ParallelForPlan>,
}

pub(super) fn parallel_plan_key(span: Span) -> ParallelPlanKey {
    (span.file.0, span.start, span.end)
}

/// Recognizes the parallel `for` bodies that the runtime can reduce.
///
/// Accepted shapes (all single-statement bodies):
///   `total += expr;`               -> Add
///   `total -= expr;`               -> Subtract
///   `total *= expr;`               -> Multiply
///   `if (expr < total) { total = expr; }`   -> Min
///   `if (expr > total) { total = expr; }`   -> Max
///
/// Returns `(target name, contribution expression, op)`.
type Reduction = (String, Expression, Option<crate::ParallelReductionOp>);

/// Recognizes every reducible statement of a parallel `for` body.
///
/// All statements must be reducible and must target distinct variables;
/// otherwise `None` (the loop then runs as a plain capture-free task).
fn detect_reductions(body: &Block, loop_variable: &str) -> Option<Vec<Reduction>> {
    if body.statements.is_empty() {
        return None;
    }
    let mut found: Vec<Reduction> = Vec::new();
    for statement in &body.statements {
        let reduction = detect_reduction_statement(statement, loop_variable)?;
        if found.iter().any(|(name, _, _)| *name == reduction.0) {
            return None;
        }
        found.push(reduction);
    }
    Some(found)
}

fn detect_reduction_statement(statement: &Statement, loop_variable: &str) -> Option<Reduction> {
    fn target_name(target: &Expression, loop_variable: &str) -> Option<String> {
        match target {
            Expression::Name(name) if name.text != loop_variable => Some(name.text.clone()),
            _ => None,
        }
    }

    match statement {
        Statement::Expression(statement) => match &statement.expression {
            Expression::Assignment {
                target,
                operator,
                value: contribution,
                ..
            } => {
                let op = match operator {
                    AssignmentOperator::Add => ParallelReductionOp::Add,
                    AssignmentOperator::Subtract => ParallelReductionOp::Subtract,
                    AssignmentOperator::Multiply => ParallelReductionOp::Multiply,
                    _ => return None,
                };
                let name = target_name(target, loop_variable)?;
                Some((name, contribution.as_ref().clone(), Some(op)))
            }
            _ => None,
        },
        // min / max: `if (expr > best) { best = expr; }` (no else)
        Statement::If(if_statement) if if_statement.else_branch.is_none() => {
            let Expression::Binary {
                left,
                operator,
                right,
                ..
            } = &if_statement.condition
            else {
                return None;
            };
            let [Statement::Expression(update)] = if_statement.then_branch.statements.as_slice()
            else {
                return None;
            };
            let Expression::Assignment {
                target,
                operator: AssignmentOperator::Assign,
                value,
                ..
            } = &update.expression
            else {
                return None;
            };
            let name = target_name(target, loop_variable)?;
            // Which side of the comparison is the reduction target decides the op:
            //   `expr > best` (target on the right) -> Max
            //   `expr < best` (target on the right) -> Min
            //   `best < expr` (target on the left)  -> Max
            //   `best > expr` (target on the left)  -> Min
            let left_is_target = matches!(left.as_ref(), Expression::Name(n) if n.text == name);
            let right_is_target = matches!(right.as_ref(), Expression::Name(n) if n.text == name);
            let (contribution, op) = match (operator, left_is_target, right_is_target) {
                (BinaryOperator::Greater | BinaryOperator::GreaterEqual, false, true) => {
                    (left.as_ref(), ParallelReductionOp::Max)
                }
                (BinaryOperator::Less | BinaryOperator::LessEqual, false, true) => {
                    (left.as_ref(), ParallelReductionOp::Min)
                }
                (BinaryOperator::Less | BinaryOperator::LessEqual, true, false) => {
                    (right.as_ref(), ParallelReductionOp::Max)
                }
                (BinaryOperator::Greater | BinaryOperator::GreaterEqual, true, false) => {
                    (right.as_ref(), ParallelReductionOp::Min)
                }
                _ => return None,
            };
            Some((name, contribution.clone(), Some(op)))
        }
        _ => None,
    }
}

pub(super) fn extract_parallel_tasks(
    unit: &mut CompilationUnit,
) -> Result<ParallelPlans, LowerError> {
    let mut plans = ParallelPlans::default();
    let mut generated = Vec::new();
    let mut next_id = 0usize;

    fn visit_block(
        block: &Block,
        plans: &mut ParallelPlans,
        generated: &mut Vec<Declaration>,
        next_id: &mut usize,
    ) -> Result<(), LowerError> {
        for statement in &block.statements {
            match statement {
                Statement::Block(value) => visit_block(value, plans, generated, next_id)?,
                Statement::If(value) => {
                    visit_block(&value.then_branch, plans, generated, next_id)?;
                    if let Some(branch) = &value.else_branch {
                        visit_statement(branch, plans, generated, next_id)?;
                    }
                }
                Statement::When(value) => visit_block(&value.body, plans, generated, next_id)?,
                Statement::For(value) => {
                    visit_block(&value.body, plans, generated, next_id)?;
                }
                Statement::ParallelFor(value) => {
                    visit_block(&value.body, plans, generated, next_id)?;
                    let variable = match value.initializer.as_deref() {
                        Some(Statement::Variable(variable)) if variable.initializer.is_some() => {
                            variable
                        }
                        _ => {
                            return Err(error(
                                "native parallel for requires an initialized loop variable",
                            ));
                        }
                    };
                    let valid_condition = matches!(
                        value.condition.as_ref(),
                        Some(Expression::Binary { left, operator, .. })
                            if matches!(operator, BinaryOperator::Less | BinaryOperator::LessEqual)
                                && matches!(left.as_ref(), Expression::Name(name) if name.text == variable.name.text)
                    );
                    let valid_increment = matches!(
                        value.increment.as_ref(),
                        Some(Expression::Postfix { operand, operator: PostfixOperator::Increment, .. })
                            if matches!(operand.as_ref(), Expression::Name(name) if name.text == variable.name.text)
                    );
                    if !valid_condition || !valid_increment {
                        return Err(error(
                            "native parallel for currently requires `int i = start; i < end; i++`",
                        ));
                    }
                    // Several reducible statements fan out into several runs
                    // (loop fission): each one gets its own worker-local fold.
                    let reductions = detect_reductions(&value.body, &variable.name.text);
                    let mut runs = Vec::new();
                    let mut push_run = |return_type_name: &str,
                                        body: Block,
                                        reduction_name: Option<String>,
                                        reduction_op: Option<crate::ParallelReductionOp>,
                                        next_id: &mut usize,
                                        generated: &mut Vec<Declaration>,
                                        runs: &mut Vec<ParallelForRun>| {
                        let name = format!("__parallel_for_task_{}", *next_id);
                        *next_id += 1;
                        generated.push(Declaration::Function(FunctionDeclaration {
                            is_closure: false,
                            closure_capture_types: vec![],
                            mode: FunctionMode::Sync,
                            return_type: TypeRef {
                                name: Name {
                                    text: return_type_name.into(),
                                    span: value.span,
                                },
                                arguments: vec![],
                                nullable: false,
                                span: value.span,
                            },
                            name: Name {
                                text: name.clone(),
                                span: value.span,
                            },
                            type_parameters: vec![],
                            parameters: vec![candle_ast::Parameter {
                                ty: variable.ty.clone().unwrap_or(TypeRef {
                                    name: Name {
                                        text: "int".into(),
                                        span: variable.span,
                                    },
                                    arguments: vec![],
                                    nullable: false,
                                    span: variable.span,
                                }),
                                name: variable.name.clone(),
                                required: false,
                                named: false,
                                default_value: None,
                                span: variable.span,
                            }],
                            body,
                            span: value.span,
                        }));
                        runs.push(ParallelForRun {
                            function: name,
                            reduction: reduction_name,
                            reduction_op,
                        });
                    };
                    if let Some(reductions) = reductions {
                        for (target, contribution, op) in reductions {
                            let body = Block {
                                statements: vec![Statement::Return(ReturnStatement {
                                    value: Some(contribution),
                                    span: value.body.span,
                                })],
                                span: value.body.span,
                            };
                            push_run(
                                "int",
                                body,
                                Some(target),
                                op,
                                next_id,
                                generated,
                                &mut runs,
                            );
                        }
                    } else {
                        push_run(
                            "void",
                            value.body.clone(),
                            None,
                            None,
                            next_id,
                            generated,
                            &mut runs,
                        );
                    }
                    plans
                        .loops
                        .insert(parallel_plan_key(value.span), ParallelForPlan { runs });
                }
                Statement::ForEach(value) => visit_block(&value.body, plans, generated, next_id)?,
                Statement::Try(value) => {
                    visit_block(&value.body, plans, generated, next_id)?;
                    for clause in &value.catches {
                        visit_block(&clause.body, plans, generated, next_id)?;
                    }
                    if let Some(finalizer) = &value.finalizer {
                        visit_block(finalizer, plans, generated, next_id)?;
                    }
                }
                Statement::Signal(value) => visit_block(&value.body, plans, generated, next_id)?,
                Statement::Parallel(value) => {
                    let mut completed = std::collections::HashSet::new();
                    let mut remaining: Vec<usize> = (0..value.sections.len()).collect();
                    let mut batches = Vec::new();
                    let mut names = HashMap::new();
                    for (index, section) in value.sections.iter().enumerate() {
                        visit_block(&section.body, plans, generated, next_id)?;
                        let name = format!("__parallel_task_{}", *next_id);
                        *next_id += 1;
                        names.insert(index, name.clone());
                        generated.push(Declaration::Function(FunctionDeclaration {
                            is_closure: false,
                            closure_capture_types: vec![],
                            mode: FunctionMode::Sync,
                            return_type: TypeRef {
                                name: Name {
                                    text: "void".into(),
                                    span: section.span,
                                },
                                arguments: vec![],
                                nullable: false,
                                span: section.span,
                            },
                            name: Name {
                                text: name,
                                span: section.span,
                            },
                            type_parameters: vec![],
                            parameters: vec![],
                            body: section.body.clone(),
                            span: section.span,
                        }));
                    }
                    while !remaining.is_empty() {
                        let ready = remaining
                            .iter()
                            .copied()
                            .filter(|index| {
                                value.sections[*index]
                                    .delays
                                    .iter()
                                    .all(|delay| completed.contains(&delay.text))
                            })
                            .collect::<Vec<_>>();
                        if ready.is_empty() {
                            return Err(error("parallel deadlock during task planning"));
                        }
                        batches.push(ready.iter().map(|index| names[index].clone()).collect());
                        for index in &ready {
                            collect_parallel_signals(&value.sections[*index].body, &mut completed);
                        }
                        remaining.retain(|index| !ready.contains(index));
                    }
                    plans
                        .sections
                        .insert(parallel_plan_key(value.span), batches);
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn visit_statement(
        statement: &Statement,
        plans: &mut ParallelPlans,
        generated: &mut Vec<Declaration>,
        next_id: &mut usize,
    ) -> Result<(), LowerError> {
        match statement {
            Statement::Block(block) => visit_block(block, plans, generated, next_id),
            Statement::If(value) => {
                visit_block(&value.then_branch, plans, generated, next_id)?;
                if let Some(branch) = &value.else_branch {
                    visit_statement(branch, plans, generated, next_id)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    for declaration in &unit.declarations {
        match declaration {
            Declaration::Function(function) => {
                visit_block(&function.body, &mut plans, &mut generated, &mut next_id)?
            }
            Declaration::Class(class) => {
                for constructor in &class.constructors {
                    visit_block(&constructor.body, &mut plans, &mut generated, &mut next_id)?;
                }
                for method in &class.methods {
                    visit_block(
                        &method.function.body,
                        &mut plans,
                        &mut generated,
                        &mut next_id,
                    )?;
                }
            }
            Declaration::Extension(extension) => {
                for method in &extension.methods {
                    visit_block(
                        &method.function.body,
                        &mut plans,
                        &mut generated,
                        &mut next_id,
                    )?;
                }
            }
            Declaration::TypeAlias(_) => {}
        }
    }
    unit.declarations.extend(generated);
    Ok(plans)
}

fn collect_parallel_signals(block: &Block, completed: &mut HashSet<String>) {
    for statement in &block.statements {
        if let Statement::Signal(signal) = statement {
            completed.insert(signal.name.text.clone());
        }
    }
}
