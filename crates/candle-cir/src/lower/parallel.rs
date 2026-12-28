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
    pub(super) task: ParallelTask,
    pub(super) is_double: bool,
    pub(super) reduction: Option<String>,
    pub(super) reduction_op: Option<crate::ParallelReductionOp>,
}

#[derive(Default)]
pub(super) struct ParallelPlans {
    pub(super) sections: HashMap<ParallelPlanKey, SectionPlan>,
    pub(super) signals: HashMap<ParallelPlanKey, u32>,
    // A nested team captures its parent's environment as well as its locals.
    pub(super) capture_slots: HashMap<String, HashMap<String, usize>>,
    pub(super) loops: HashMap<ParallelPlanKey, ParallelForPlan>,
}

pub(super) struct SectionPlan {
    pub(super) tasks: Vec<ParallelTask>,
    pub(super) dependencies: Vec<(u32, u32)>,
}

/// One task of a `parallel { section { ... } }` batch.
///
/// Every section runs as a **closure**: the lifted function takes a hidden
/// `__closure` first parameter, and the section body's free variables were
/// rewritten to `Expression::ClosureCapture`. A section that reads nothing
/// from the enclosing frame still becomes a closure, with zero captures — the
/// runtime calls every task through the same `void f(env)` shape.
///
/// A reduction with read-only captures also takes an environment, followed
/// by the loop index. Plain loops retain their index-only calling convention.
#[derive(Clone)]
pub(super) struct ParallelTask {
    pub(super) function: String,
    /// Expressions evaluated in the **enclosing** frame, in slot order.
    pub(super) captures: Vec<Expression>,
    pub(super) capture_types: Vec<TypeRef>,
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

// The comparison and assignment are two syntax nodes with different spans.
// Only collapse them to a single evaluation when they are the same pure
// expression. In particular, "if (i > best) { best = 2 * i; }" is NOT max(i).
fn same_reduction_value(a: &Expression, b: &Expression) -> bool {
    use Expression::*;
    match (a, b) {
        (Group { expression, .. }, other) | (other, Group { expression, .. }) => {
            same_reduction_value(expression, other)
        }
        (Name(a), Name(b)) => a.text == b.text,
        (Integer { value: x, .. }, Integer { value: y, .. }) => x == y,
        (Float { value: x, .. }, Float { value: y, .. }) => x == y,
        (Unary { operator: x, operand: a, .. }, Unary { operator: y, operand: b, .. }) => {
            x == y && !matches!(x, UnaryOperator::PreIncrement | UnaryOperator::PreDecrement)
                && same_reduction_value(a, b)
        }
        (Binary { left: l, operator: x, right: r, .. },
         Binary { left: a, operator: y, right: b, .. }) => {
            x == y && same_reduction_value(l, a) && same_reduction_value(r, b)
        }
        _ => false,
    }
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
            if !same_reduction_value(contribution, value) {
                return None;
            }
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
        env: &HashMap<String, TypeRef>,
    ) -> Result<(), LowerError> {
        // Variables declared in this block are visible to the statements that
        // follow them (a `parallel` block reads whatever is in scope when it
        // is reached).
        let mut scope = env.clone();
        for statement in &block.statements {
            match statement {
                Statement::Variable(variable) => {
                    if let Some(ty) = variable
                        .ty
                        .clone()
                        .or_else(|| variable.initializer.as_ref().and_then(|v| describe_type(v, &scope)))
                    {
                        scope.insert(variable.name.text.clone(), ty);
                    }
                }
                Statement::Block(value) => {
                    visit_block(value, plans, generated, next_id, &scope)?
                }
                Statement::If(value) => {
                    visit_block(&value.then_branch, plans, generated, next_id, &scope)?;
                    if let Some(branch) = &value.else_branch {
                        visit_statement(branch, plans, generated, next_id, &scope)?;
                    }
                }
                Statement::When(value) => {
                    visit_block(&value.body, plans, generated, next_id, &scope)?
                }
                Statement::For(value) => {
                    // The loop variable is declared by the `for` initializer;
                    // a `parallel` inside the body may capture it.
                    let mut inner = scope.clone();
                    if let Some(initializer) = &value.initializer {
                        if let Some(variable) = initializer_variable(initializer, &inner) {
                            inner.insert(variable.0, variable.1);
                        }
                    }
                    visit_block(&value.body, plans, generated, next_id, &inner)?;
                }
                Statement::ForEach(value) => {
                    let mut inner = scope.clone();
                    inner.insert(value.variable.text.clone(), value.variable_type.clone());
                    visit_block(&value.body, plans, generated, next_id, &inner)?
                }
                Statement::Try(value) => {
                    visit_block(&value.body, plans, generated, next_id, &scope)?;
                    for clause in &value.catches {
                        visit_block(&clause.body, plans, generated, next_id, &scope)?;
                    }
                    if let Some(finalizer) = &value.finalizer {
                        visit_block(finalizer, plans, generated, next_id, &scope)?;
                    }
                }
                Statement::Signal(value) => {
                    visit_block(&value.body, plans, generated, next_id, &scope)?
                }
                Statement::ParallelFor(value) => {
                    visit_block(&value.body, plans, generated, next_id, &scope)?;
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
                    let targets: Vec<&str> = reductions.iter().flatten()
                        .map(|(target, _, _)| target.as_str()).collect();
                    let mut runs = Vec::new();
                    let push_run = |return_type_name: &str,
                                        mut body: Block,
                                        reduction_name: Option<String>,
                                        reduction_op: Option<crate::ParallelReductionOp>,
                                        next_id: &mut usize,
                                        generated: &mut Vec<Declaration>,
                                        runs: &mut Vec<ParallelForRun>| -> Result<(), LowerError> {
                        let is_double = return_type_name == "double";
                        let (captures, capture_types) = if reduction_name.is_some() {
                            bind_parallel_captures(&mut body, &scope, Some(&variable.name.text), &targets, value.span)?
                        } else {
                            (Vec::new(), Vec::new())
                        };
                        let name = format!("__parallel_for_task_{}", *next_id);
                        *next_id += 1;
                        generated.push(Declaration::Function(FunctionDeclaration {
                            annotations: Vec::new(),
                            is_closure: is_double || !captures.is_empty(),
                            is_external: false,
                            closure_capture_types: capture_types.clone(),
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
                            task: ParallelTask { function: name, captures, capture_types },
                            is_double,
                            reduction: reduction_name,
                            reduction_op,
                        });
                        Ok(())
                    };
                    if let Some(reductions) = &reductions {
                        for (target, contribution, op) in reductions {
                            let body = Block {
                                statements: vec![Statement::Return(ReturnStatement {
                                    value: Some(contribution.clone()),
                                    span: value.body.span,
                                })],
                                span: value.body.span,
                            };
                            let ty = scope.get(target).map(|ty| ty.name.text.as_str());
                            push_run(
                                if ty == Some("double") { "double" } else { "int" },
                                body,
                                Some(target.clone()),
                                *op,
                                next_id,
                                generated,
                                &mut runs,
                            )?;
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
                        )?;
                    }
                    plans
                        .loops
                        .insert(parallel_plan_key(value.span), ParallelForPlan { runs });
                }
                Statement::Parallel(value) => {
                    // IDs are local to one invocation. Only signals with waiters
                    // need runtime publication. Keep the plain team fast path.
                    let mut ids = HashMap::new();
                    let mut dependencies = Vec::new();
                    for (index, section) in value.sections.iter().enumerate() {
                        let mut seen = HashSet::new();
                        for delay in &section.delays {
                            let next = ids.len() as u32;
                            let id = *ids.entry(delay.text.as_str()).or_insert(next);
                            if seen.insert(id) {
                                dependencies.push((id, index as u32));
                            }
                        }
                    }
                    let mut tasks = Vec::with_capacity(value.sections.len());
                    for section in &value.sections {
                        visit_block(&section.body, plans, generated, next_id, &scope)?;
                        for stmt in &section.body.statements {
                            if let Statement::Signal(signal) = stmt {
                                if let Some(&id) = ids.get(signal.name.text.as_str()) {
                                    plans.signals.insert(parallel_plan_key(signal.span), id);
                                }
                            }
                        }
                        let task = build_task(section, &scope, generated, next_id)?;
                        if !task.captures.is_empty() {
                            let slots = task.captures.iter().enumerate().filter_map(|(i, capture)| {
                                match capture {
                                    Expression::Name(name) => Some((name.text.clone(), i)),
                                    _ => None,
                                }
                            }).collect();
                            plans.capture_slots.insert(task.function.clone(), slots);
                        }
                        tasks.push(task);
                    }
                    plans.sections.insert(
                        parallel_plan_key(value.span), SectionPlan { tasks, dependencies },
                    );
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
        env: &HashMap<String, TypeRef>,
    ) -> Result<(), LowerError> {
        match statement {
            Statement::Block(block) => visit_block(block, plans, generated, next_id, env),
            Statement::If(value) => {
                visit_block(&value.then_branch, plans, generated, next_id, env)?;
                if let Some(branch) = &value.else_branch {
                    visit_statement(branch, plans, generated, next_id, env)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    for declaration in &unit.declarations {
        match declaration {
            Declaration::Function(function) => visit_block(
                &function.body,
                &mut plans,
                &mut generated,
                &mut next_id,
                &parameter_env(&function.parameters),
            )?,
            Declaration::Class(class) => {
                for constructor in &class.constructors {
                    let mut env = HashMap::new();
                    for parameter in &constructor.parameters {
                        if let ConstructorParameter::Value(parameter) = parameter {
                            env.insert(parameter.name.text.clone(), parameter.ty.clone());
                        }
                    }
                    visit_block(
                        &constructor.body,
                        &mut plans,
                        &mut generated,
                        &mut next_id,
                        &env,
                    )?;
                }
                for method in &class.methods {
                    visit_block(
                        &method.function.body,
                        &mut plans,
                        &mut generated,
                        &mut next_id,
                        &parameter_env(&method.function.parameters),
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
                        &parameter_env(&method.function.parameters),
                    )?;
                }
            }
            Declaration::TypeAlias(_) => {}
        }
    }
    unit.declarations.extend(generated);
    Ok(plans)
}

/// `(name, type)` of a `for (int i = 0; ...)` initializer.
fn initializer_variable(
    statement: &Statement,
    env: &HashMap<String, TypeRef>,
) -> Option<(String, TypeRef)> {
    match statement {
        Statement::Variable(variable) => {
            let ty = variable
                .ty
                .clone()
                .or_else(|| {
                    variable
                        .initializer
                        .as_ref()
                        .and_then(|value| describe_type(value, env))
                })
                .unwrap_or_else(|| TypeRef {
                    name: Name {
                        text: "int".into(),
                        span: variable.span,
                    },
                    arguments: vec![],
                    nullable: false,
                    span: variable.span,
                });
            Some((variable.name.text.clone(), ty))
        }
        Statement::Block(block) => block
            .statements
            .iter()
            .find_map(|statement| initializer_variable(statement, env)),
        _ => None,
    }
}

fn parameter_env(parameters: &[Parameter]) -> HashMap<String, TypeRef> {
    parameters
        .iter()
        .map(|parameter| (parameter.name.text.clone(), parameter.ty.clone()))
        .collect()
}

/// Rough type of an expression, used only to give a capture the right slot
/// width. Anything unrecognised is `Object` (a pointer) — capturing a value of
/// an unknown type is still better than refusing to compile the program.
fn describe_type(expression: &Expression, env: &HashMap<String, TypeRef>) -> Option<TypeRef> {
    let span = expression.span();
    let named = |name: &str| TypeRef {
        name: Name {
            text: name.into(),
            span,
        },
        arguments: vec![],
        nullable: false,
        span,
    };
    match expression {
        Expression::Integer { .. } => Some(named("int")),
        Expression::Float { .. } => Some(named("double")),
        Expression::Bool { .. } => Some(named("bool")),
        Expression::Character { .. } => Some(named("char")),
        Expression::String { .. } | Expression::FormattedString { .. } => Some(named("String")),
        Expression::Name(name) => Some(
            env.get(&name.text)
                .cloned()
                .unwrap_or_else(|| named("Object")),
        ),
        _ => Some(named("Object")),
    }
}

fn bind_parallel_captures(
    body: &mut Block,
    env: &HashMap<String, TypeRef>,
    loop_variable: Option<&str>,
    targets: &[&str],
    span: Span,
) -> Result<(Vec<Expression>, Vec<TypeRef>), LowerError> {
    let mut locals = declared_names(body);
    if let Some(index) = loop_variable {
        locals.insert(index.to_owned());
    }
    let mut names = Vec::new();
    collect_outer_names_block(body, &mut names);
    let mut seen = HashSet::new();
    names.retain(|name| !locals.contains(name) && env.contains_key(name) && seen.insert(name.clone()));

    if let Some(name) = names.iter().find(|n| targets.contains(&n.as_str())) {
        return Err(error(format!("parallel reduction cannot read its own or another reduction target `{name}`")));
    }

    // Writing an outer local from a section would be a data race: sections
    // really run concurrently. Reject it with a message that names the fix.
    let mut written = Vec::new();
    collect_written_outer_names_block(body, &locals, &mut written);
    if let Some(name) = written
        .iter()
        .find(|name| env.contains_key(*name))
    {
        return Err(error(format!(
            "parallel section cannot write outer local `{name}` (sections run concurrently): use an AtomicInt, a shared object, or a `parallel for` reduction"
        )));
    }

    let capture_types: Vec<TypeRef> = names
        .iter()
        .map(|name| env[name].clone())
        .collect();
    let captures: Vec<Expression> = names
        .iter()
        .map(|name| {
            Expression::Name(Name {
                text: name.clone(),
                span,
            })
        })
        .collect();
    if !captures.is_empty() {
        let slots: HashMap<String, (usize, TypeRef)> = names
            .iter()
            .enumerate()
            .map(|(index, name)| (name.clone(), (index, env[name].clone())))
            .collect();
        rewrite_captures_block(body, &slots);
    }

    Ok((captures, capture_types))
}

/// Builds the closure task for one section: collects the outer names the body
/// reads, rewrites them to `ClosureCapture`, and emits the lifted function
/// (`is_closure = true`, so its CIR signature starts with the hidden
/// `__closure` pointer parameter).
fn build_task(
    section: &ParallelSection,
    env: &HashMap<String, TypeRef>,
    generated: &mut Vec<Declaration>,
    next_id: &mut usize,
) -> Result<ParallelTask, LowerError> {
    let mut body = section.body.clone();
    let (captures, capture_types) = bind_parallel_captures(
        &mut body, env, None, &[], section.span,
    )?;
    let name = format!("__parallel_task_{}", *next_id);
    *next_id += 1;
    generated.push(Declaration::Function(FunctionDeclaration {
        annotations: Vec::new(),
        is_closure: true,
        is_external: false,
        closure_capture_types: capture_types.clone(),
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
            text: name.clone(),
            span: section.span,
        },
        type_parameters: vec![],
        parameters: vec![],
        body,
        span: section.span,
    }));
    Ok(ParallelTask {
        function: name,
        captures,
        capture_types,
    })
}

/// Names the body *assigns to* (plain `x = ...`, `x += ...`, `x++` / `--x`).
fn collect_written_outer_names_block(
    block: &Block,
    locals: &HashSet<String>,
    out: &mut Vec<String>,
) {
    for statement in &block.statements {
        collect_written_outer_names_statement(statement, locals, out);
    }
}

fn collect_written_outer_names_statement(
    statement: &Statement,
    locals: &HashSet<String>,
    out: &mut Vec<String>,
) {
    match statement {
        Statement::Block(value) => collect_written_outer_names_block(value, locals, out),
        Statement::Variable(value) => {
            if let Some(value) = &value.initializer {
                collect_written_outer_names_expr(value, locals, out);
            }
        }
        Statement::Expression(value) => collect_written_outer_names_expr(&value.expression, locals, out),
        Statement::If(value) => {
            collect_written_outer_names_expr(&value.condition, locals, out);
            collect_written_outer_names_block(&value.then_branch, locals, out);
            if let Some(other) = &value.else_branch {
                collect_written_outer_names_statement(other, locals, out);
            }
        }
        Statement::When(value) => {
            collect_written_outer_names_expr(&value.condition, locals, out);
            collect_written_outer_names_block(&value.body, locals, out);
        }
        Statement::For(value) | Statement::ParallelFor(value) => {
            if let Some(initializer) = &value.initializer {
                collect_written_outer_names_statement(initializer, locals, out);
            }
            if let Some(condition) = &value.condition {
                collect_written_outer_names_expr(condition, locals, out);
            }
            if let Some(increment) = &value.increment {
                collect_written_outer_names_expr(increment, locals, out);
            }
            collect_written_outer_names_block(&value.body, locals, out);
        }
        Statement::ForEach(value) => {
            collect_written_outer_names_expr(&value.iterable, locals, out);
            collect_written_outer_names_block(&value.body, locals, out);
        }
        Statement::Return(value) => {
            if let Some(value) = &value.value {
                collect_written_outer_names_expr(value, locals, out);
            }
        }
        Statement::Throw(value) => collect_written_outer_names_expr(&value.value, locals, out),
        Statement::Try(value) => {
            collect_written_outer_names_block(&value.body, locals, out);
            for clause in &value.catches {
                collect_written_outer_names_block(&clause.body, locals, out);
            }
            if let Some(finalizer) = &value.finalizer {
                collect_written_outer_names_block(finalizer, locals, out);
            }
        }
        Statement::Parallel(value) => {
            for section in &value.sections {
                collect_written_outer_names_block(&section.body, locals, out);
            }
        }
        Statement::Signal(value) => collect_written_outer_names_block(&value.body, locals, out),
        Statement::Yield(value) => collect_written_outer_names_expr(&value.value, locals, out),
        Statement::Break(_) | Statement::Continue(_) => {}
    }
}

fn collect_written_outer_names_expr(
    expression: &Expression,
    locals: &HashSet<String>,
    out: &mut Vec<String>,
) {
    match expression {
        Expression::Assignment { target, value, .. } => {
            if let Expression::Name(name) = target.as_ref() {
                if !locals.contains(&name.text) {
                    out.push(name.text.clone());
                }
            }
            collect_written_outer_names_expr(target, locals, out);
            collect_written_outer_names_expr(value, locals, out);
        }
        Expression::Unary {
            operator: UnaryOperator::PreIncrement | UnaryOperator::PreDecrement,
            operand,
            span,
        }
        | Expression::Postfix {
            operand,
            operator: PostfixOperator::Increment | PostfixOperator::Decrement,
            span,
        } => {
            let _ = span;
            if let Expression::Name(name) = operand.as_ref() {
                if !locals.contains(&name.text) {
                    out.push(name.text.clone());
                }
            }
            collect_written_outer_names_expr(operand, locals, out);
        }
        Expression::Binary { left, right, .. }
        | Expression::Index { object: left, index: right, .. }
        | Expression::SafeIndex { object: left, index: right, .. }
        | Expression::NullCoalesce { left, right, .. } => {
            collect_written_outer_names_expr(left, locals, out);
            collect_written_outer_names_expr(right, locals, out);
        }
        Expression::Conditional { condition, then_expression, else_expression, .. } => {
            collect_written_outer_names_expr(condition, locals, out);
            collect_written_outer_names_expr(then_expression, locals, out);
            collect_written_outer_names_expr(else_expression, locals, out);
        }
        Expression::Call { callee, arguments, .. } => {
            collect_written_outer_names_expr(callee, locals, out);
            for argument in arguments {
                collect_written_outer_names_expr(argument, locals, out);
            }
        }
        Expression::ListLiteral { elements, .. } | Expression::Closure { captures: elements, .. } => {
            for value in elements {
                collect_written_outer_names_expr(value, locals, out);
            }
        }
        Expression::MapLiteral { entries, .. } => {
            for (key, value) in entries {
                collect_written_outer_names_expr(key, locals, out);
                collect_written_outer_names_expr(value, locals, out);
            }
        }
        Expression::CellNew { value, .. } | Expression::CellGet { cell: value, .. } => {
            collect_written_outer_names_expr(value, locals, out)
        }
        Expression::CellSet { cell, value, .. } => {
            collect_written_outer_names_expr(cell, locals, out);
            collect_written_outer_names_expr(value, locals, out);
        }
        Expression::FormattedString { parts, .. } => {
            for part in parts {
                if let FormattedStringPart::Expression(value) = part {
                    collect_written_outer_names_expr(value, locals, out);
                }
            }
        }
        Expression::NamedArgument { value, .. }
        | Expression::TypeApply { callee: value, .. }
        | Expression::Member { object: value, .. }
        | Expression::SafeMember { object: value, .. }
        | Expression::TypeAssert { expression: value, .. }
        | Expression::Group { expression: value, .. }
        | Expression::Const { expression: value, .. }
        | Expression::Await { expression: value, .. } => {
            collect_written_outer_names_expr(value, locals, out)
        }
        _ => {}
    }
}

/// Names declared inside the block (locals, parameters, loop variables).
fn declared_names(block: &Block) -> HashSet<String> {
    let mut names = HashSet::new();
    fn visit(block: &Block, names: &mut HashSet<String>) {
        for statement in &block.statements {
            match statement {
                Statement::Variable(value) => {
                    names.insert(value.name.text.clone());
                }
                Statement::Block(value) => visit(value, names),
                Statement::If(value) => {
                    visit(&value.then_branch, names);
                    if let Some(other) = &value.else_branch {
                        visit_statement(other, names);
                    }
                }
                Statement::When(value) => visit(&value.body, names),
                Statement::For(value) | Statement::ParallelFor(value) => {
                    if let Some(initializer) = &value.initializer {
                        visit_statement(initializer, names);
                    }
                    visit(&value.body, names);
                }
                Statement::ForEach(value) => {
                    names.insert(value.variable.text.clone());
                    visit(&value.body, names);
                }
                Statement::Try(value) => {
                    visit(&value.body, names);
                    for clause in &value.catches {
                        names.insert(clause.name.text.clone());
                        visit(&clause.body, names);
                    }
                    if let Some(finalizer) = &value.finalizer {
                        visit(finalizer, names);
                    }
                }
                Statement::Parallel(value) => {
                    for section in &value.sections {
                        visit(&section.body, names);
                    }
                }
                Statement::Signal(value) => visit(&value.body, names),
                _ => {}
            }
        }
    }
    fn visit_statement(statement: &Statement, names: &mut HashSet<String>) {
        match statement {
            Statement::Block(block) => visit(block, names),
            Statement::Variable(value) => {
                names.insert(value.name.text.clone());
            }
            _ => {}
        }
    }
    visit(block, &mut names);
    names
}

fn collect_outer_names_block(block: &Block, out: &mut Vec<String>) {
    for statement in &block.statements {
        collect_outer_names_statement(statement, out);
    }
}

fn collect_outer_names_statement(statement: &Statement, out: &mut Vec<String>) {
    match statement {
        Statement::Block(value) => collect_outer_names_block(value, out),
        Statement::Variable(value) => {
            if let Some(value) = &value.initializer {
                collect_outer_names(value, out);
            }
        }
        Statement::Expression(value) => collect_outer_names(&value.expression, out),
        Statement::If(value) => {
            collect_outer_names(&value.condition, out);
            collect_outer_names_block(&value.then_branch, out);
            if let Some(other) = &value.else_branch {
                collect_outer_names_statement(other, out);
            }
        }
        Statement::When(value) => {
            collect_outer_names(&value.condition, out);
            collect_outer_names_block(&value.body, out);
        }
        Statement::For(value) | Statement::ParallelFor(value) => {
            if let Some(initializer) = &value.initializer {
                collect_outer_names_statement(initializer, out);
            }
            if let Some(condition) = &value.condition {
                collect_outer_names(condition, out);
            }
            if let Some(increment) = &value.increment {
                collect_outer_names(increment, out);
            }
            collect_outer_names_block(&value.body, out);
        }
        Statement::ForEach(value) => {
            collect_outer_names(&value.iterable, out);
            collect_outer_names_block(&value.body, out);
        }
        Statement::Yield(value) => collect_outer_names(&value.value, out),
        Statement::Return(value) => {
            if let Some(value) = &value.value {
                collect_outer_names(value, out);
            }
        }
        Statement::Throw(value) => collect_outer_names(&value.value, out),
        Statement::Try(value) => {
            collect_outer_names_block(&value.body, out);
            for clause in &value.catches {
                collect_outer_names_block(&clause.body, out);
            }
            if let Some(finalizer) = &value.finalizer {
                collect_outer_names_block(finalizer, out);
            }
        }
        Statement::Parallel(value) => {
            for section in &value.sections {
                collect_outer_names_block(&section.body, out);
            }
        }
        Statement::Signal(value) => collect_outer_names_block(&value.body, out),
        Statement::Break(_) | Statement::Continue(_) => {}
    }
}

fn collect_outer_names(expression: &Expression, out: &mut Vec<String>) {
    match expression {
        Expression::Name(name) => out.push(name.text.clone()),
        Expression::FormattedString { parts, .. } => {
            for part in parts {
                if let FormattedStringPart::Expression(value) = part {
                    collect_outer_names(value, out);
                }
            }
        }
        Expression::Lambda { .. } => {}
        Expression::Closure { captures, .. } | Expression::ListLiteral { elements: captures, .. } => {
            for value in captures {
                collect_outer_names(value, out);
            }
        }
        Expression::MapLiteral { entries, .. } => {
            for (key, value) in entries {
                collect_outer_names(key, out);
                collect_outer_names(value, out);
            }
        }
        Expression::CellNew { value, .. } | Expression::CellGet { cell: value, .. } => {
            collect_outer_names(value, out)
        }
        Expression::CellSet { cell, value, .. } => {
            collect_outer_names(cell, out);
            collect_outer_names(value, out);
        }
        Expression::ClosureSelf { .. }
        | Expression::ClosureCapture { .. }
        | Expression::Integer { .. }
        | Expression::Float { .. }
        | Expression::Bool { .. }
        | Expression::String { .. }
        | Expression::Character { .. }
        | Expression::Null { .. } => {}
        Expression::NamedArgument { value, .. }
        | Expression::TypeApply { callee: value, .. }
        | Expression::Member { object: value, .. }
        | Expression::SafeMember { object: value, .. }
        | Expression::TypeAssert { expression: value, .. }
        | Expression::Group { expression: value, .. }
        | Expression::Const { expression: value, .. }
        | Expression::Await { expression: value, .. }
        | Expression::Unary { operand: value, .. }
        | Expression::Postfix { operand: value, .. } => collect_outer_names(value, out),
        Expression::Index { object, index, .. }
        | Expression::SafeIndex { object, index, .. }
        | Expression::Binary { left: object, right: index, .. }
        | Expression::NullCoalesce { left: object, right: index, .. } => {
            collect_outer_names(object, out);
            collect_outer_names(index, out);
        }
        Expression::Conditional { condition, then_expression, else_expression, .. } => {
            collect_outer_names(condition, out);
            collect_outer_names(then_expression, out);
            collect_outer_names(else_expression, out);
        }
        Expression::Assignment { target, value, .. } => {
            collect_outer_names(target, out);
            collect_outer_names(value, out);
        }
        Expression::Call { callee, arguments, .. } => {
            collect_outer_names(callee, out);
            for argument in arguments {
                collect_outer_names(argument, out);
            }
        }
    }
}

fn rewrite_captures_block(block: &mut Block, slots: &HashMap<String, (usize, TypeRef)>) {
    for statement in &mut block.statements {
        rewrite_captures_statement(statement, slots);
    }
}

fn rewrite_captures_statement(
    statement: &mut Statement,
    slots: &HashMap<String, (usize, TypeRef)>,
) {
    match statement {
        Statement::Block(value) => rewrite_captures_block(value, slots),
        Statement::Variable(value) => {
            if let Some(value) = &mut value.initializer {
                rewrite_captures(value, slots);
            }
        }
        Statement::Expression(value) => rewrite_captures(&mut value.expression, slots),
        Statement::If(value) => {
            rewrite_captures(&mut value.condition, slots);
            rewrite_captures_block(&mut value.then_branch, slots);
            if let Some(other) = &mut value.else_branch {
                rewrite_captures_statement(other, slots);
            }
        }
        Statement::When(value) => {
            rewrite_captures(&mut value.condition, slots);
            rewrite_captures_block(&mut value.body, slots);
        }
        Statement::For(value) | Statement::ParallelFor(value) => {
            if let Some(initializer) = &mut value.initializer {
                rewrite_captures_statement(initializer, slots);
            }
            if let Some(condition) = &mut value.condition {
                rewrite_captures(condition, slots);
            }
            if let Some(increment) = &mut value.increment {
                rewrite_captures(increment, slots);
            }
            rewrite_captures_block(&mut value.body, slots);
        }
        Statement::ForEach(value) => {
            rewrite_captures(&mut value.iterable, slots);
            rewrite_captures_block(&mut value.body, slots);
        }
        Statement::Yield(value) => rewrite_captures(&mut value.value, slots),
        Statement::Return(value) => {
            if let Some(value) = &mut value.value {
                rewrite_captures(value, slots);
            }
        }
        Statement::Throw(value) => rewrite_captures(&mut value.value, slots),
        Statement::Try(value) => {
            rewrite_captures_block(&mut value.body, slots);
            for clause in &mut value.catches {
                rewrite_captures_block(&mut clause.body, slots);
            }
            if let Some(finalizer) = &mut value.finalizer {
                rewrite_captures_block(finalizer, slots);
            }
        }
        Statement::Parallel(value) => {
            for section in &mut value.sections {
                rewrite_captures_block(&mut section.body, slots);
            }
        }
        Statement::Signal(value) => rewrite_captures_block(&mut value.body, slots),
        Statement::Break(_) | Statement::Continue(_) => {}
    }
}

fn rewrite_captures(expression: &mut Expression, slots: &HashMap<String, (usize, TypeRef)>) {
    if let Expression::Name(name) = expression {
        if let Some((index, ty)) = slots.get(&name.text) {
            *expression = Expression::ClosureCapture {
                index: *index,
                ty: ty.clone(),
                span: name.span,
            };
            return;
        }
    }
    match expression {
        Expression::MapLiteral { entries, .. } => {
            for (key, value) in entries {
                rewrite_captures(key, slots);
                rewrite_captures(value, slots);
            }
        }
        Expression::CellNew { value, .. } | Expression::CellGet { cell: value, .. } => {
            rewrite_captures(value, slots)
        }
        Expression::CellSet { cell, value, .. } => {
            rewrite_captures(cell, slots);
            rewrite_captures(value, slots);
        }
        Expression::FormattedString { parts, .. } => {
            for part in parts {
                if let FormattedStringPart::Expression(value) = part {
                    rewrite_captures(value, slots);
                }
            }
        }
        Expression::NamedArgument { value, .. }
        | Expression::TypeApply { callee: value, .. }
        | Expression::Member { object: value, .. }
        | Expression::SafeMember { object: value, .. }
        | Expression::TypeAssert { expression: value, .. }
        | Expression::Group { expression: value, .. }
        | Expression::Unary { operand: value, .. }
        | Expression::Postfix { operand: value, .. } => rewrite_captures(value, slots),
        Expression::Index { object, index, .. }
        | Expression::SafeIndex { object, index, .. }
        | Expression::Binary { left: object, right: index, .. }
        | Expression::NullCoalesce { left: object, right: index, .. } => {
            rewrite_captures(object, slots);
            rewrite_captures(index, slots);
        }
        Expression::Conditional { condition, then_expression, else_expression, .. } => {
            rewrite_captures(condition, slots);
            rewrite_captures(then_expression, slots);
            rewrite_captures(else_expression, slots);
        }
        Expression::Assignment { target, value, .. } => {
            rewrite_captures(target, slots);
            rewrite_captures(value, slots);
        }
        Expression::Call { callee, arguments, .. } => {
            rewrite_captures(callee, slots);
            for argument in arguments {
                rewrite_captures(argument, slots);
            }
        }
        Expression::ListLiteral { elements, .. }
        | Expression::Closure { captures: elements, .. } => {
            for value in elements {
                rewrite_captures(value, slots);
            }
        }
        _ => {}
    }
}
