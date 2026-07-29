use std::collections::{HashMap, HashSet};

use candle_ast::*;
use candle_source::Span;

use super::{error, LowerError};

type ParallelPlanKey = (u32, u32, u32);

#[derive(Default)]
pub(super) struct ParallelForPlan {
    pub(super) function: String,
    pub(super) reduction: Option<String>,
}

#[derive(Default)]
pub(super) struct ParallelPlans {
    pub(super) sections: HashMap<ParallelPlanKey, Vec<Vec<String>>>,
    pub(super) loops: HashMap<ParallelPlanKey, ParallelForPlan>,
}

pub(super) fn parallel_plan_key(span: Span) -> ParallelPlanKey {
    (span.file.0, span.start, span.end)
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
                        Some(Expression::Binary { left, operator: BinaryOperator::Less, .. })
                            if matches!(left.as_ref(), Expression::Name(name) if name.text == variable.name.text)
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
                    let reduction = match value.body.statements.as_slice() {
                        [Statement::Expression(statement)] => match &statement.expression {
                            Expression::Assignment {
                                target,
                                operator: AssignmentOperator::Add,
                                value: contribution,
                                ..
                            } => match target.as_ref() {
                                Expression::Name(name) if name.text != variable.name.text => {
                                    Some((name.text.clone(), contribution.as_ref().clone()))
                                }
                                _ => None,
                            },
                            _ => None,
                        },
                        _ => None,
                    };
                    let name = format!("__parallel_for_task_{}", *next_id);
                    *next_id += 1;
                    let (return_type_name, body, reduction_name) =
                        if let Some((target, contribution)) = reduction {
                            (
                                "int",
                                Block {
                                    statements: vec![Statement::Return(ReturnStatement {
                                        value: Some(contribution),
                                        span: value.body.span,
                                    })],
                                    span: value.body.span,
                                },
                                Some(target),
                            )
                        } else {
                            ("void", value.body.clone(), None)
                        };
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
                    plans.loops.insert(
                        parallel_plan_key(value.span),
                        ParallelForPlan {
                            function: name,
                            reduction: reduction_name,
                        },
                    );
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
