//! Closure conversion for Candle Lambda expressions.
//!
//! Every Lambda is lifted into a private top-level function. A Lambda that
//! refers to lexical variables becomes an internal `Closure` expression whose
//! environment stores those values. Lifted bodies read environment slots via
//! `ClosureCapture` expressions.

use std::collections::{HashMap, HashSet};

use candle_ast::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LambdaError {
    pub message: String,
}

struct MethodResult<'a> {
    ty: &'a TypeRef,
    operator: bool,
}
type MethodReturns<'a> = HashMap<(&'a str, &'a str), MethodResult<'a>>;

struct Lifted<'a> {
    functions: Vec<FunctionDeclaration>,
    methods: MethodReturns<'a>,
}

pub fn lift_lambdas(unit: &CompilationUnit) -> Result<CompilationUnit, LambdaError> {
    lift_with_elements(unit, &HashMap::new())
}

/// A specialized container may implement its indexer on an inherited carrier
/// type. Keep the logical result in callbacks until numerical lowering.
pub fn lift_with_elements(
    unit: &CompilationUnit, elements: &HashMap<String,TypeRef>,
) -> Result<CompilationUnit, LambdaError> {
    // Monomorphization has resolved class method signatures. Use their actual
    // return types when lifting callbacks such as `i => values._get_flat(i)`.
    let mut methods = HashMap::new();
    for decl in &unit.declarations {
        if let Declaration::Function(f) = decl {
            if f.type_parameters.is_empty() {
                methods.insert(("", f.name.text.as_str()), MethodResult {
                    ty: &f.return_type, operator: false,
                });
            }
        }
        if let Declaration::Class(class) = decl {
            if class.type_parameters.is_empty() {
                for method in &class.methods {
                    let f = &method.function;
                    if f.type_parameters.is_empty() && matches!(f.mode, FunctionMode::Sync | FunctionMode::Async) {
                        methods.insert(
                            (class.name.text.as_str(), f.name.text.as_str()),
                            MethodResult {
                                ty: &f.return_type,
                                operator: method
                                    .annotations
                                    .iter()
                                    .any(|a| a.name.text == "operator"),
                            },
                        );
                    }
                }
            }
        }
    }
    for (name, ty) in elements {
        for member in ["__get__", "get", "getFlat"] {
            methods.insert((name.as_str(), member), MethodResult { ty, operator: member == "__get__" });
        }
    }
    let mut unit = unit.clone();
    let mut lifted = Lifted {
        functions: Vec::new(),
        methods,
    };
    let mut next = 0usize;
    for declaration in &mut unit.declarations {
        lift_declaration(declaration, &mut lifted, &mut next)?;
    }
    unit.declarations
        .extend(lifted.functions.into_iter().map(Declaration::Function));
    Ok(unit)
}

fn lift_declaration(
    decl: &mut Declaration,
    out: &mut Lifted<'_>,
    next: &mut usize,
) -> Result<(), LambdaError> {
    match decl {
        Declaration::Function(function) => {
            let mut env = parameter_env(&function.parameters);
            collect_local_types(&function.body, &mut env);
            promote_mutable_captures(&mut function.body, &env);
            mark_cell_types(&function.body, &mut env);
            lift_block(&mut function.body, &env, out, next)
        }
        Declaration::Class(class) => {
            for field in &mut class.fields {
                if let Some(value) = &mut field.initializer {
                    lift_expr(value, &HashMap::new(), out, next)?;
                }
            }
            for method in &mut class.methods {
                let mut env = parameter_env(&method.function.parameters);
                collect_local_types(&method.function.body, &mut env);
                promote_mutable_captures(&mut method.function.body, &env);
                mark_cell_types(&method.function.body, &mut env);
                lift_block(&mut method.function.body, &env, out, next)?;
            }
            for constructor in &mut class.constructors {
                let mut env = HashMap::new();
                for parameter in &constructor.parameters {
                    if let ConstructorParameter::Value(parameter) = parameter {
                        env.insert(parameter.name.text.clone(), parameter.ty.clone());
                    }
                }
                collect_local_types(&constructor.body, &mut env);
                promote_mutable_captures(&mut constructor.body, &env);
                mark_cell_types(&constructor.body, &mut env);
                lift_block(&mut constructor.body, &env, out, next)?;
            }
            Ok(())
        }
        Declaration::Extension(extension) => {
            for field in &mut extension.fields {
                if let Some(value) = &mut field.initializer {
                    lift_expr(value, &HashMap::new(), out, next)?;
                }
            }
            for method in &mut extension.methods {
                let mut env = parameter_env(&method.function.parameters);
                collect_local_types(&method.function.body, &mut env);
                promote_mutable_captures(&mut method.function.body, &env);
                mark_cell_types(&method.function.body, &mut env);
                lift_block(&mut method.function.body, &env, out, next)?;
            }
            Ok(())
        }
        Declaration::TypeAlias(_) => Ok(()),
    }
}

fn parameter_env(parameters: &[Parameter]) -> HashMap<String, TypeRef> {
    parameters
        .iter()
        .map(|p| (p.name.text.clone(), p.ty.clone()))
        .collect()
}

fn collect_local_types(block: &Block, env: &mut HashMap<String, TypeRef>) {
    for statement in &block.statements {
        match statement {
            Statement::Variable(variable) => {
                if let Some(ty) = variable.ty.clone().or_else(|| {
                    variable
                        .initializer
                        .as_ref()
                        .and_then(|value| expr_type(value, env))
                }) {
                    env.insert(variable.name.text.clone(), ty);
                }
            }
            Statement::Block(value) => collect_local_types(value, env),
            Statement::If(value) => {
                collect_local_types(&value.then_branch, env);
                if let Some(other) = &value.else_branch {
                    collect_statement_types(other, env);
                }
            }
            Statement::When(value) => collect_local_types(&value.body, env),
            Statement::For(value) | Statement::ParallelFor(value) => {
                if let Some(initializer) = &value.initializer {
                    collect_statement_types(initializer, env);
                }
                collect_local_types(&value.body, env);
            }
            Statement::Try(value) => {
                collect_local_types(&value.body, env);
                for clause in &value.catches {
                    collect_local_types(&clause.body, env);
                }
                if let Some(finalizer) = &value.finalizer {
                    collect_local_types(finalizer, env);
                }
            }
            Statement::Parallel(value) => {
                for section in &value.sections {
                    collect_local_types(&section.body, env);
                }
            }
            Statement::Signal(value) => collect_local_types(&value.body, env),
            _ => {}
        }
    }
}

fn collect_statement_types(statement: &Statement, env: &mut HashMap<String, TypeRef>) {
    match statement {
        Statement::Block(block) => collect_local_types(block, env),
        Statement::Variable(variable) => {
            if let Some(ty) = variable.ty.clone().or_else(|| {
                variable
                    .initializer
                    .as_ref()
                    .and_then(|v| expr_type(v, env))
            }) {
                env.insert(variable.name.text.clone(), ty);
            }
        }
        _ => {}
    }
}

fn lift_block(
    block: &mut Block,
    env: &HashMap<String, TypeRef>,
    out: &mut Lifted<'_>,
    next: &mut usize,
) -> Result<(), LambdaError> {
    for statement in &mut block.statements {
        lift_stmt(statement, env, out, next)?;
    }
    Ok(())
}

fn lift_stmt(
    statement: &mut Statement,
    env: &HashMap<String, TypeRef>,
    out: &mut Lifted<'_>,
    next: &mut usize,
) -> Result<(), LambdaError> {
    match statement {
        Statement::Block(value) => lift_block(value, env, out, next),
        Statement::Variable(value) => lift_opt(&mut value.initializer, env, out, next),
        Statement::Expression(value) => lift_expr(&mut value.expression, env, out, next),
        Statement::If(value) => {
            lift_expr(&mut value.condition, env, out, next)?;
            lift_block(&mut value.then_branch, env, out, next)?;
            if let Some(other) = &mut value.else_branch {
                lift_stmt(other, env, out, next)?;
            }
            Ok(())
        }
        Statement::When(value) => {
            lift_expr(&mut value.condition, env, out, next)?;
            lift_block(&mut value.body, env, out, next)
        }
        Statement::For(value) | Statement::ParallelFor(value) => {
            if let Some(initializer) = &mut value.initializer {
                lift_stmt(initializer, env, out, next)?;
            }
            lift_opt(&mut value.condition, env, out, next)?;
            lift_opt(&mut value.increment, env, out, next)?;
            lift_block(&mut value.body, env, out, next)
        }
        Statement::ForEach(value) => {
            lift_expr(&mut value.iterable, env, out, next)?;
            lift_block(&mut value.body, env, out, next)
        }
        Statement::Yield(value) => lift_expr(&mut value.value, env, out, next),
        Statement::Return(value) => lift_opt(&mut value.value, env, out, next),
        Statement::Throw(value) => lift_expr(&mut value.value, env, out, next),
        Statement::Try(value) => {
            lift_block(&mut value.body, env, out, next)?;
            for clause in &mut value.catches {
                lift_block(&mut clause.body, env, out, next)?;
            }
            if let Some(finalizer) = &mut value.finalizer {
                lift_block(finalizer, env, out, next)?;
            }
            Ok(())
        }
        Statement::Parallel(value) => {
            for section in &mut value.sections {
                lift_block(&mut section.body, env, out, next)?;
            }
            Ok(())
        }
        Statement::Signal(value) => lift_block(&mut value.body, env, out, next),
        Statement::Break(_) | Statement::Continue(_) => Ok(()),
    }
}

fn lift_opt(
    value: &mut Option<Expression>,
    env: &HashMap<String, TypeRef>,
    out: &mut Lifted<'_>,
    next: &mut usize,
) -> Result<(), LambdaError> {
    if let Some(value) = value {
        lift_expr(value, env, out, next)
    } else {
        Ok(())
    }
}

fn lift_expr(
    expression: &mut Expression,
    env: &HashMap<String, TypeRef>,
    out: &mut Lifted<'_>,
    next: &mut usize,
) -> Result<(), LambdaError> {
    match expression {
        Expression::Lambda {
            mode,
            parameters,
            body,
            local_name,
            local_type,
            span,
            ..
        } => {
            let mut nested_env = env.clone();
            for parameter in parameters.iter() {
                nested_env.insert(parameter.name.text.clone(), parameter.ty.clone());
            }
            collect_local_types(body, &mut nested_env);
            lift_block(body, &nested_env, out, next)?;

            let mut local_names = declared_names(body, parameters);
            if let Some(local_name) = local_name.as_ref() {
                local_names.insert(local_name.text.clone());
            }
            let mut names = Vec::new();
            collect_referenced_names_block(body, &mut names);
            let mut seen = HashSet::new();
            names.retain(|name| {
                !local_names.contains(name) && env.contains_key(name) && seen.insert(name.clone())
            });
            let captures = names
                .iter()
                .map(|name| {
                    Expression::Name(Name {
                        text: name.clone(),
                        span: *span,
                    })
                })
                .collect::<Vec<_>>();
            let capture_types = names
                .iter()
                .map(|name| env[name].clone())
                .collect::<Vec<_>>();
            let slots = names
                .iter()
                .enumerate()
                .map(|(index, name)| (name.clone(), (index, env[name].clone())))
                .collect::<HashMap<_, _>>();
            if let (Some(local_name), Some(local_type)) = (local_name.as_ref(), local_type.as_ref())
            {
                rewrite_self_references_block(body, &local_name.text, local_type);
            }
            rewrite_captures_block(body, &slots);

            // A named local function already has an explicit result type.
            // Inferring it from the RHS can lose an overloaded operation's type.
            let return_type = local_type
                .as_ref()
                .and_then(|ty| ty.arguments.first().cloned())
                .or_else(|| infer_return_type(*mode, body, parameters, &slots, &out.methods))
                .unwrap_or_else(|| void_type(*span));
            let name = Name {
                text: format!("__candle_lambda_{}", *next),
                span: *span,
            };
            *next += 1;
            out.functions.push(FunctionDeclaration {
                annotations: Vec::new(),
                is_closure: true,
                is_external: false,
                closure_capture_types: capture_types.clone(),
                mode: *mode,
                return_type,
                type_parameters: vec![],
                name: name.clone(),
                parameters: parameters.clone(),
                body: body.clone(),
                span: *span,
            });
            *expression = Expression::Closure {
                function: name,
                captures,
                capture_types,
                span: *span,
            };
            Ok(())
        }
        Expression::Closure { captures, .. } => {
            for capture in captures {
                lift_expr(capture, env, out, next)?;
            }
            Ok(())
        }
        Expression::CellNew { value, .. } | Expression::CellGet { cell: value, .. } => {
            lift_expr(value, env, out, next)
        }
        Expression::CellSet { cell, value, .. } => {
            lift_expr(cell, env, out, next)?;
            lift_expr(value, env, out, next)
        }
        Expression::ClosureSelf { .. } | Expression::ClosureCapture { .. } => Ok(()),
        Expression::FormattedString { parts, .. } => {
            for part in parts {
                if let FormattedStringPart::Expression(value) = part {
                    lift_expr(value, env, out, next)?;
                }
            }
            Ok(())
        }
        Expression::NamedArgument { value, .. }
        | Expression::TypeApply { callee: value, .. }
        | Expression::Member { object: value, .. }
        | Expression::SafeMember { object: value, .. }
        | Expression::TypeAssert {
            expression: value, ..
        }
        | Expression::Group {
            expression: value, ..
        }
        | Expression::Const {
            expression: value, ..
        }
        | Expression::Await {
            expression: value, ..
        }
        | Expression::Unary { operand: value, .. }
        | Expression::Postfix { operand: value, .. } => lift_expr(value, env, out, next),
        Expression::Index { object, index, .. }
        | Expression::SafeIndex { object, index, .. }
        | Expression::Binary {
            left: object,
            right: index,
            ..
        }
        | Expression::NullCoalesce {
            left: object,
            right: index,
            ..
        } => {
            lift_expr(object, env, out, next)?;
            lift_expr(index, env, out, next)
        }
        Expression::Conditional {
            condition,
            then_expression,
            else_expression,
            ..
        } => {
            lift_expr(condition, env, out, next)?;
            lift_expr(then_expression, env, out, next)?;
            lift_expr(else_expression, env, out, next)
        }
        Expression::Assignment { target, value, .. } => {
            lift_expr(target, env, out, next)?;
            lift_expr(value, env, out, next)
        }
        Expression::Call {
            callee, arguments, ..
        } => {
            lift_expr(callee, env, out, next)?;
            for argument in arguments {
                lift_expr(argument, env, out, next)?;
            }
            Ok(())
        }
        Expression::ListLiteral { elements, .. } => {
            for value in elements {
                lift_expr(value, env, out, next)?;
            }
            Ok(())
        }
        Expression::MapLiteral { entries, .. } => {
            for (key, value) in entries {
                lift_expr(key, env, out, next)?;
                lift_expr(value, env, out, next)?;
            }
            Ok(())
        }
        Expression::Integer { .. }
        | Expression::Float { .. }
        | Expression::Bool { .. }
        | Expression::String { .. }
        | Expression::Character { .. }
        | Expression::Null { .. }
        | Expression::Name(_) => Ok(()),
    }
}

fn mark_cell_types(block: &Block, env: &mut HashMap<String, TypeRef>) {
    for statement in &block.statements {
        if let Statement::Variable(variable) = statement {
            if matches!(variable.initializer, Some(Expression::CellNew { .. })) {
                if let Some(ty) = &variable.ty {
                    env.insert(variable.name.text.clone(), ty.clone());
                }
            }
        }
    }
}

fn promote_mutable_captures(block: &mut Block, env: &HashMap<String, TypeRef>) {
    let mut promoted = HashSet::new();
    collect_mutated_captures_in_block(block, env, &mut promoted);
    // Only actual mutable slots in this scope can own a promoted cell. In
    // particular, a callback must not turn a final binding into a writable one.
    promoted.retain(|name| block.statements.iter().any(|s| matches!(s,
        Statement::Variable(v) if &v.name.text == name && v.initializer.is_some()
            && matches!(v.binding, BindingKind::Mutable | BindingKind::Inferred))));
    if promoted.is_empty() {
        return;
    }
    for statement in &mut block.statements {
        if let Statement::Variable(variable) = statement {
            if promoted.contains(&variable.name.text) {
                if let (Some(initializer), Some(ty)) = (
                    variable.initializer.take(),
                    variable
                        .ty
                        .clone()
                        .or_else(|| env.get(&variable.name.text).cloned()),
                ) {
                    variable.initializer = Some(Expression::CellNew {
                        value: Box::new(initializer),
                        value_type: ty,
                        span: variable.span,
                    });
                    variable.ty = Some(TypeRef {
                        name: Name {
                            text: "__Cell".into(),
                            span: variable.span,
                        },
                        arguments: vec![],
                        nullable: false,
                        span: variable.span,
                    });
                }
            }
        }
    }
    rewrite_promoted_outer_block(block, &promoted, env, false);
}

fn collect_mutated_captures_in_block(
    block: &Block,
    env: &HashMap<String, TypeRef>,
    out: &mut HashSet<String>,
) {
    // Inline callbacks are expressions inside calls (including named
    // arguments). They share the same capture semantics as local lambdas.
    fn inspect(e: &Expression, env: &HashMap<String, TypeRef>, out: &mut HashSet<String>) {
        match e {
            Expression::Lambda { body, parameters, .. } => {
                let locals = declared_names(body, parameters);
                collect_mutated_names_block(body, &locals, env, out);
            }
            Expression::Call { arguments, .. } => {
                for arg in arguments { inspect(arg, env, out); }
            }
            Expression::NamedArgument { value, .. }
            | Expression::Group { expression: value, .. }
            | Expression::Await { expression: value, .. }
            | Expression::Assignment { value, .. } => inspect(value, env, out),
            _ => {}
        }
    }
    for statement in &block.statements {
        match statement {
            Statement::Variable(v) => {
                if let Some(e) = &v.initializer { inspect(e, env, out); }
            }
            Statement::Expression(v) => inspect(&v.expression, env, out),
            Statement::Return(v) => {
                if let Some(e) = &v.value { inspect(e, env, out); }
            }
            Statement::Block(value) => collect_mutated_captures_in_block(value, env, out),
            Statement::If(value) => {
                collect_mutated_captures_in_block(&value.then_branch, env, out);
                if let Some(other) = &value.else_branch {
                    if let Statement::Block(block) = other.as_ref() {
                        collect_mutated_captures_in_block(block, env, out);
                    }
                }
            }
            Statement::When(value) => collect_mutated_captures_in_block(&value.body, env, out),
            Statement::For(value) | Statement::ParallelFor(value) => {
                collect_mutated_captures_in_block(&value.body, env, out)
            }
            _ => {}
        }
    }
}
fn collect_mutated_names_block(
    block: &Block,
    locals: &HashSet<String>,
    env: &HashMap<String, TypeRef>,
    out: &mut HashSet<String>,
) {
    for statement in &block.statements {
        let mut visit =
            |expression: &Expression| collect_mutated_names_expr(expression, locals, env, out);
        match statement {
            Statement::Expression(value) => visit(&value.expression),
            Statement::Variable(value) => {
                if let Some(value) = &value.initializer {
                    visit(value);
                }
            }
            Statement::Return(value) => {
                if let Some(value) = &value.value {
                    visit(value);
                }
            }
            Statement::If(value) => {
                visit(&value.condition);
                collect_mutated_names_block(&value.then_branch, locals, env, out);
            }
            Statement::When(value) => {
                visit(&value.condition);
                collect_mutated_names_block(&value.body, locals, env, out);
            }
            Statement::Block(value) => collect_mutated_names_block(value, locals, env, out),
            _ => {}
        }
    }
}
fn collect_mutated_names_expr(
    expression: &Expression,
    locals: &HashSet<String>,
    env: &HashMap<String, TypeRef>,
    out: &mut HashSet<String>,
) {
    match expression {
        Expression::Assignment { target, value, .. } => {
            if let Expression::Name(name) = target.as_ref() {
                if !locals.contains(&name.text) && env.contains_key(&name.text) {
                    out.insert(name.text.clone());
                }
            }
            collect_mutated_names_expr(value, locals, env, out);
        }
        Expression::Unary {
            operator: UnaryOperator::PreIncrement | UnaryOperator::PreDecrement,
            operand,
            ..
        }
        | Expression::Postfix {
            operator: PostfixOperator::Increment | PostfixOperator::Decrement,
            operand,
            ..
        } => {
            if let Expression::Name(name) = operand.as_ref() {
                if !locals.contains(&name.text) && env.contains_key(&name.text) {
                    out.insert(name.text.clone());
                }
            }
        }
        Expression::Binary { left, right, .. }
        | Expression::Index {
            object: left,
            index: right,
            ..
        } => {
            collect_mutated_names_expr(left, locals, env, out);
            collect_mutated_names_expr(right, locals, env, out);
        }
        Expression::Call {
            callee, arguments, ..
        } => {
            collect_mutated_names_expr(callee, locals, env, out);
            for value in arguments {
                collect_mutated_names_expr(value, locals, env, out);
            }
        }
        _ => {}
    }
}
fn rewrite_promoted_outer_block(
    block: &mut Block,
    promoted: &HashSet<String>,
    env: &HashMap<String, TypeRef>,
    inside_lambda: bool,
) {
    for statement in &mut block.statements {
        match statement {
            Statement::Variable(variable) => {
                if let Some(value) = &mut variable.initializer {
                    let defining = promoted.contains(&variable.name.text)
                        && matches!(value, Expression::CellNew { .. });
                    rewrite_promoted_expr(value, promoted, env, inside_lambda || defining);
                }
            }
            Statement::Expression(value) => {
                rewrite_promoted_expr(&mut value.expression, promoted, env, inside_lambda)
            }
            Statement::Return(value) => {
                if let Some(value) = &mut value.value {
                    rewrite_promoted_expr(value, promoted, env, inside_lambda);
                }
            }
            Statement::If(value) => {
                rewrite_promoted_expr(&mut value.condition, promoted, env, inside_lambda);
                rewrite_promoted_outer_block(&mut value.then_branch, promoted, env, inside_lambda);
                if let Some(other) = &mut value.else_branch {
                    if let Statement::Block(block) = other.as_mut() {
                        rewrite_promoted_outer_block(block, promoted, env, inside_lambda);
                    }
                }
            }
            Statement::When(value) => {
                rewrite_promoted_expr(&mut value.condition, promoted, env, inside_lambda);
                rewrite_promoted_outer_block(&mut value.body, promoted, env, inside_lambda);
            }
            Statement::Block(value) => {
                rewrite_promoted_outer_block(value, promoted, env, inside_lambda)
            }
            _ => {}
        }
    }
}
fn rewrite_promoted_expr(
    expression: &mut Expression,
    promoted: &HashSet<String>,
    env: &HashMap<String, TypeRef>,
    skip_cell_new_value: bool,
) {
    if let Expression::Name(name) = expression {
        if promoted.contains(&name.text) {
            let ty = env[&name.text].clone();
            *expression = Expression::CellGet {
                cell: Box::new(Expression::Name(name.clone())),
                value_type: ty,
                span: name.span,
            };
            return;
        }
    }
    match expression {
        Expression::CellNew { value, .. } if !skip_cell_new_value => {
            rewrite_promoted_expr(value, promoted, env, false)
        }
        Expression::Assignment {
            target,
            operator,
            value,
            span,
        } => {
            if let Expression::Name(name) = target.as_ref() {
                if promoted.contains(&name.text) {
                    let ty = env[&name.text].clone();
                    // Compound operations need the slot as an lvalue so an
                    // in-place overload can take precedence over the binary one.
                    rewrite_promoted_expr(value, promoted, env, false);
                    if *operator == AssignmentOperator::Assign {
                        *expression = Expression::CellSet {
                            cell: Box::new(Expression::Name(name.clone())),
                            value: value.clone(),
                            value_type: ty,
                            span: *span,
                        };
                    } else {
                        rewrite_promoted_expr(target, promoted, env, false);
                    }
                    return;
                }
            }
            rewrite_promoted_expr(target, promoted, env, false);
            rewrite_promoted_expr(value, promoted, env, false);
        }
        Expression::Binary { left, right, .. }
        | Expression::Index {
            object: left,
            index: right,
            ..
        } => {
            rewrite_promoted_expr(left, promoted, env, false);
            rewrite_promoted_expr(right, promoted, env, false);
        }
        Expression::Call {
            callee, arguments, ..
        } => {
            rewrite_promoted_expr(callee, promoted, env, false);
            for value in arguments {
                rewrite_promoted_expr(value, promoted, env, false);
            }
        }
        Expression::Lambda { body, parameters, .. } => {
            let locals = declared_names(body, parameters);
            let captured = promoted.difference(&locals).cloned().collect();
            rewrite_promoted_outer_block(body, &captured, env, true);
        }
        Expression::NamedArgument { value, .. }
        | Expression::Await { expression: value, .. }
        | Expression::Group {
            expression: value, ..
        }
        | Expression::Unary { operand: value, .. }
        | Expression::Postfix { operand: value, .. }
        | Expression::Member { object: value, .. }
        | Expression::SafeMember { object: value, .. } => {
            rewrite_promoted_expr(value, promoted, env, false)
        }
        _ => {}
    }
}

fn declared_names(block: &Block, parameters: &[Parameter]) -> HashSet<String> {
    let mut names = parameters
        .iter()
        .map(|p| p.name.text.clone())
        .collect::<HashSet<_>>();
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
                        if let Statement::Block(block) = other.as_ref() {
                            visit(block, names);
                        }
                    }
                }
                Statement::When(value) => visit(&value.body, names),
                Statement::For(value) | Statement::ParallelFor(value) => visit(&value.body, names),
                _ => {}
            }
        }
    }
    visit(block, &mut names);
    names
}

fn collect_referenced_names_block(block: &Block, out: &mut Vec<String>) {
    for statement in &block.statements {
        collect_referenced_names_statement(statement, out);
    }
}
fn collect_referenced_names_statement(statement: &Statement, out: &mut Vec<String>) {
    match statement {
        Statement::Block(value) => collect_referenced_names_block(value, out),
        Statement::Variable(value) => {
            if let Some(value) = &value.initializer {
                collect_referenced_names(value, out);
            }
        }
        Statement::Expression(value) => collect_referenced_names(&value.expression, out),
        Statement::If(value) => {
            collect_referenced_names(&value.condition, out);
            collect_referenced_names_block(&value.then_branch, out);
            if let Some(other) = &value.else_branch {
                collect_referenced_names_statement(other, out);
            }
        }
        Statement::When(value) => {
            collect_referenced_names(&value.condition, out);
            collect_referenced_names_block(&value.body, out);
        }
        Statement::For(value) | Statement::ParallelFor(value) => {
            if let Some(initializer) = &value.initializer {
                collect_referenced_names_statement(initializer, out);
            }
            let start = out.len();
            if let Some(condition) = &value.condition {
                collect_referenced_names(condition, out);
            }
            if let Some(increment) = &value.increment {
                collect_referenced_names(increment, out);
            }
            collect_referenced_names_block(&value.body, out);
            if let Some(Statement::Variable(binding)) = value.initializer.as_deref() {
                // The loop variable shadows an outer binding only until the
                // end of this loop, including in the increment expression.
                let references = out.split_off(start);
                out.extend(
                    references
                        .into_iter()
                        .filter(|name| *name != binding.name.text),
                );
            }
        }
        Statement::ForEach(value) => {
            collect_referenced_names(&value.iterable, out);
            let mut names = Vec::new();
            collect_referenced_names_block(&value.body, &mut names);
            out.extend(
                names
                    .into_iter()
                    .filter(|name| *name != value.variable.text),
            );
        }
        Statement::Yield(value) => collect_referenced_names(&value.value, out),
        Statement::Return(value) => {
            if let Some(value) = &value.value {
                collect_referenced_names(value, out);
            }
        }
        Statement::Throw(value) => collect_referenced_names(&value.value, out),
        Statement::Try(value) => {
            collect_referenced_names_block(&value.body, out);
            for clause in &value.catches {
                collect_referenced_names_block(&clause.body, out);
            }
            if let Some(finalizer) = &value.finalizer {
                collect_referenced_names_block(finalizer, out);
            }
        }
        Statement::Parallel(value) => {
            for section in &value.sections {
                collect_referenced_names_block(&section.body, out);
            }
        }
        Statement::Signal(value) => collect_referenced_names_block(&value.body, out),
        Statement::Break(_) | Statement::Continue(_) => {}
    }
}
fn collect_referenced_names(expression: &Expression, out: &mut Vec<String>) {
    match expression {
        Expression::Name(name) => out.push(name.text.clone()),
        Expression::FormattedString { parts, .. } => {
            for part in parts {
                if let FormattedStringPart::Expression(value) = part {
                    collect_referenced_names(value, out);
                }
            }
        }
        Expression::Lambda { .. } => {}
        Expression::Closure { captures, .. }
        | Expression::ListLiteral {
            elements: captures, ..
        } => {
            for value in captures {
                collect_referenced_names(value, out);
            }
        }
        Expression::MapLiteral { entries, .. } => {
            for (key, value) in entries {
                collect_referenced_names(key, out);
                collect_referenced_names(value, out);
            }
        }
        Expression::CellNew { value, .. } | Expression::CellGet { cell: value, .. } => {
            collect_referenced_names(value, out)
        }
        Expression::CellSet { cell, value, .. } => {
            collect_referenced_names(cell, out);
            collect_referenced_names(value, out);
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
        | Expression::TypeAssert {
            expression: value, ..
        }
        | Expression::Group {
            expression: value, ..
        }
        | Expression::Const {
            expression: value, ..
        }
        | Expression::Await {
            expression: value, ..
        }
        | Expression::Unary { operand: value, .. }
        | Expression::Postfix { operand: value, .. } => collect_referenced_names(value, out),
        Expression::Index { object, index, .. }
        | Expression::SafeIndex { object, index, .. }
        | Expression::Binary {
            left: object,
            right: index,
            ..
        }
        | Expression::NullCoalesce {
            left: object,
            right: index,
            ..
        } => {
            collect_referenced_names(object, out);
            collect_referenced_names(index, out);
        }
        Expression::Conditional {
            condition,
            then_expression,
            else_expression,
            ..
        } => {
            collect_referenced_names(condition, out);
            collect_referenced_names(then_expression, out);
            collect_referenced_names(else_expression, out);
        }
        Expression::Assignment { target, value, .. } => {
            collect_referenced_names(target, out);
            collect_referenced_names(value, out);
        }
        Expression::Call {
            callee, arguments, ..
        } => {
            collect_referenced_names(callee, out);
            for argument in arguments {
                collect_referenced_names(argument, out);
            }
        }
    }
}

fn rewrite_self_references_block(block: &mut Block, name: &str, ty: &TypeRef) {
    for statement in &mut block.statements {
        rewrite_self_references_statement(statement, name, ty);
    }
}
fn rewrite_self_references_statement(statement: &mut Statement, name: &str, ty: &TypeRef) {
    match statement {
        Statement::Block(block) => rewrite_self_references_block(block, name, ty),
        Statement::Variable(value) => {
            if let Some(value) = &mut value.initializer {
                rewrite_self_references(value, name, ty);
            }
        }
        Statement::Expression(value) => rewrite_self_references(&mut value.expression, name, ty),
        Statement::If(value) => {
            rewrite_self_references(&mut value.condition, name, ty);
            rewrite_self_references_block(&mut value.then_branch, name, ty);
            if let Some(other) = &mut value.else_branch {
                rewrite_self_references_statement(other, name, ty);
            }
        }
        Statement::When(value) => {
            rewrite_self_references(&mut value.condition, name, ty);
            rewrite_self_references_block(&mut value.body, name, ty);
        }
        Statement::For(value) | Statement::ParallelFor(value) => {
            if let Some(initializer) = &mut value.initializer {
                rewrite_self_references_statement(initializer, name, ty);
            }
            if let Some(condition) = &mut value.condition {
                rewrite_self_references(condition, name, ty);
            }
            if let Some(increment) = &mut value.increment {
                rewrite_self_references(increment, name, ty);
            }
            rewrite_self_references_block(&mut value.body, name, ty);
        }
        Statement::ForEach(value) => {
            rewrite_self_references(&mut value.iterable, name, ty);
            rewrite_self_references_block(&mut value.body, name, ty);
        }
        Statement::Yield(value) => rewrite_self_references(&mut value.value, name, ty),
        Statement::Return(value) => {
            if let Some(value) = &mut value.value {
                rewrite_self_references(value, name, ty);
            }
        }
        Statement::Throw(value) => rewrite_self_references(&mut value.value, name, ty),
        _ => {}
    }
}
fn rewrite_self_references(expression: &mut Expression, name: &str, ty: &TypeRef) {
    if let Expression::Name(found) = expression {
        if found.text == name {
            *expression = Expression::ClosureSelf {
                ty: ty.clone(),
                span: found.span,
            };
            return;
        }
    }
    match expression {
        Expression::FormattedString { parts, .. } => {
            for part in parts {
                if let FormattedStringPart::Expression(value) = part {
                    rewrite_self_references(value, name, ty);
                }
            }
        }
        Expression::NamedArgument { value, .. }
        | Expression::TypeApply { callee: value, .. }
        | Expression::Member { object: value, .. }
        | Expression::SafeMember { object: value, .. }
        | Expression::TypeAssert {
            expression: value, ..
        }
        | Expression::Group {
            expression: value, ..
        }
        | Expression::Const {
            expression: value, ..
        }
        | Expression::Await {
            expression: value, ..
        }
        | Expression::Unary { operand: value, .. }
        | Expression::Postfix { operand: value, .. } => rewrite_self_references(value, name, ty),
        Expression::Index { object, index, .. }
        | Expression::SafeIndex { object, index, .. }
        | Expression::Binary {
            left: object,
            right: index,
            ..
        }
        | Expression::NullCoalesce {
            left: object,
            right: index,
            ..
        } => {
            rewrite_self_references(object, name, ty);
            rewrite_self_references(index, name, ty);
        }
        Expression::Conditional {
            condition,
            then_expression,
            else_expression,
            ..
        } => {
            rewrite_self_references(condition, name, ty);
            rewrite_self_references(then_expression, name, ty);
            rewrite_self_references(else_expression, name, ty);
        }
        Expression::Assignment { target, value, .. } => {
            rewrite_self_references(target, name, ty);
            rewrite_self_references(value, name, ty);
        }
        Expression::Call {
            callee, arguments, ..
        } => {
            rewrite_self_references(callee, name, ty);
            for argument in arguments {
                rewrite_self_references(argument, name, ty);
            }
        }
        Expression::ListLiteral { elements, .. }
        | Expression::Closure {
            captures: elements, ..
        } => {
            for value in elements {
                rewrite_self_references(value, name, ty);
            }
        }
        Expression::MapLiteral { entries, .. } => {
            for (key, value) in entries {
                rewrite_self_references(key, name, ty);
                rewrite_self_references(value, name, ty);
            }
        }
        Expression::CellNew { value, .. } | Expression::CellGet { cell: value, .. } => {
            rewrite_self_references(value, name, ty)
        }
        Expression::CellSet { cell, value, .. } => {
            rewrite_self_references(cell, name, ty);
            rewrite_self_references(value, name, ty);
        }
        Expression::Lambda { .. }
        | Expression::ClosureSelf { .. }
        | Expression::ClosureCapture { .. }
        | Expression::Integer { .. }
        | Expression::Float { .. }
        | Expression::Bool { .. }
        | Expression::String { .. }
        | Expression::Character { .. }
        | Expression::Null { .. }
        | Expression::Name(_) => {}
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
            let mut scoped;
            let slots = match value.initializer.as_deref() {
                Some(Statement::Variable(binding)) if slots.contains_key(&binding.name.text) => {
                    scoped = slots.clone();
                    scoped.remove(&binding.name.text);
                    &scoped
                }
                _ => slots,
            };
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
            let mut scoped = slots.clone();
            scoped.remove(&value.variable.text);
            rewrite_captures_block(&mut value.body, &scoped);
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
        | Expression::TypeAssert {
            expression: value, ..
        }
        | Expression::Group {
            expression: value, ..
        }
        | Expression::Unary { operand: value, .. }
        | Expression::Postfix { operand: value, .. } => rewrite_captures(value, slots),
        Expression::Index { object, index, .. }
        | Expression::SafeIndex { object, index, .. }
        | Expression::Binary {
            left: object,
            right: index,
            ..
        }
        | Expression::NullCoalesce {
            left: object,
            right: index,
            ..
        } => {
            rewrite_captures(object, slots);
            rewrite_captures(index, slots);
        }
        Expression::Conditional {
            condition,
            then_expression,
            else_expression,
            ..
        } => {
            rewrite_captures(condition, slots);
            rewrite_captures(then_expression, slots);
            rewrite_captures(else_expression, slots);
        }
        Expression::Assignment { target, value, .. } => {
            rewrite_captures(target, slots);
            rewrite_captures(value, slots);
        }
        Expression::Call {
            callee, arguments, ..
        } => {
            rewrite_captures(callee, slots);
            for argument in arguments {
                rewrite_captures(argument, slots);
            }
        }
        Expression::ListLiteral { elements, .. }
        | Expression::Closure {
            captures: elements, ..
        } => {
            for value in elements {
                rewrite_captures(value, slots);
            }
        }
        _ => {}
    }
}


fn void_type(span: candle_source::Span) -> TypeRef {
    TypeRef {
        name: Name {
            text: "void".into(),
            span,
        },
        arguments: vec![],
        nullable: false,
        span,
    }
}

fn infer_return_type(
    mode: FunctionMode,
    block: &Block,
    parameters: &[Parameter],
    slots: &HashMap<String, (usize, TypeRef)>,
    methods: &MethodReturns<'_>,
) -> Option<TypeRef> {
    let mut env = parameter_env(parameters);
    for (name, (_, ty)) in slots {
        env.insert(name.clone(), ty.clone());
    }
    if matches!(
        mode,
        FunctionMode::SyncGenerator | FunctionMode::AsyncGenerator
    ) {
        let element = first_yield_type(block, &env)?;
        let name = match mode {
            FunctionMode::SyncGenerator => "Iterable",
            FunctionMode::AsyncGenerator => "Stream",
            _ => unreachable!(),
        };
        return Some(TypeRef {
            name: Name {
                text: name.into(),
                span: block.span,
            },
            arguments: vec![element],
            nullable: false,
            span: block.span,
        });
    }
    for statement in &block.statements {
        match statement {
            // Only declarations preceding this return in the same scope are
            // visible. In particular a nested block cannot shadow the result.
            Statement::Variable(_) => collect_statement_types(statement, &mut env),
            Statement::Return(value) => {
                if let Some(value) = &value.value {
                    return expr_type_with_methods(value, &env, Some(methods));
                }
            }
            _ => {}
        }
    }
    None
}

fn first_yield_type(block: &Block, env: &HashMap<String, TypeRef>) -> Option<TypeRef> {
    for statement in &block.statements {
        let found = match statement {
            Statement::Yield(value) => expr_type(&value.value, env),
            Statement::Block(value) => first_yield_type(value, env),
            Statement::If(value) => first_yield_type(&value.then_branch, env).or_else(|| {
                value
                    .else_branch
                    .as_deref()
                    .and_then(|statement| match statement {
                        Statement::Block(block) => first_yield_type(block, env),
                        Statement::If(nested) => first_yield_type(&nested.then_branch, env),
                        _ => None,
                    })
            }),
            Statement::When(value) => first_yield_type(&value.body, env),
            Statement::For(value) | Statement::ParallelFor(value) => {
                first_yield_type(&value.body, env)
            }
            Statement::ForEach(value) => first_yield_type(&value.body, env),
            Statement::Try(value) => first_yield_type(&value.body, env)
                .or_else(|| {
                    value
                        .catches
                        .iter()
                        .find_map(|clause| first_yield_type(&clause.body, env))
                })
                .or_else(|| {
                    value
                        .finalizer
                        .as_ref()
                        .and_then(|block| first_yield_type(block, env))
                }),
            _ => None,
        };
        if found.is_some() {
            return found;
        }
    }
    None
}
fn expr_type(expression: &Expression, env: &HashMap<String, TypeRef>) -> Option<TypeRef> {
    expr_type_with_methods(expression, env, None)
}

fn expr_type_with_methods(
    expression: &Expression,
    env: &HashMap<String, TypeRef>,
    methods: Option<&MethodReturns<'_>>,
) -> Option<TypeRef> {
    let infer = |expr: &Expression| expr_type_with_methods(expr, env, methods);
    let span = expression.span();
    let primitive = |name: &str| TypeRef {
        name: Name {
            text: name.into(),
            span,
        },
        arguments: vec![],
        nullable: false,
        span,
    };
    match expression {
        Expression::Name(name) => env.get(&name.text).cloned(),
        Expression::CellNew { .. } => Some(primitive("Object")),
        Expression::CellGet { value_type, .. } | Expression::CellSet { value_type, .. } => {
            Some(value_type.clone())
        }
        Expression::ClosureSelf { ty, .. } | Expression::ClosureCapture { ty, .. } => {
            Some(ty.clone())
        }
        Expression::Postfix {
            operand, operator, ..
        } => {
            let mut ty = infer(operand)?;
            if matches!(operator, PostfixOperator::NullAssert) {
                ty.nullable = false;
            }
            Some(ty)
        }
        Expression::Assignment { target, .. } => infer(target),
        Expression::Index { object, .. } | Expression::SafeIndex { object, .. } => {
            let owner = infer(object)?;
            let mut result = methods?.get(&(owner.name.text.as_str(), "__get__"))?.ty.clone();
            result.nullable |= matches!(expression, Expression::SafeIndex {..});
            Some(result)
        }
        Expression::Binary {
            left,
            operator,
            right,
            ..
        } => {
            use BinaryOperator::*;
            let lhs = infer(left);
            let rhs = infer(right);
            if let Some(table) = methods {
                for (ty, method) in [
                    (&lhs, magic::binary(*operator)),
                    (&rhs, magic::reflected(*operator)),
                ] {
                    if let (Some(owner), Some(name)) = (ty, method) {
                        if let Some(result) = table
                            .get(&(owner.name.text.as_str(), name))
                            .filter(|m| m.operator)
                        {
                            return Some(result.ty.clone());
                        }
                    }
                }
            }
            if matches!(
                operator,
                Equal
                    | NotEqual
                    | Less
                    | LessEqual
                    | Greater
                    | GreaterEqual
                    | LogicalAnd
                    | LogicalOr
            ) {
                return Some(primitive("bool"));
            }
            // Range mappers often start with the integer iteration index.
            // Numeric promotion applies to either operand of `i * scale`.
            if matches!(
                operator,
                Add | Subtract | Multiply | Divide | Remainder | Power | FloorDivide
            ) && lhs.as_ref().is_some_and(|ty| ty.name.text == "int")
            {
                if rhs.as_ref().is_some_and(|ty| ty.name.text == "double") {
                    return rhs;
                }
            }
            lhs.or(rhs)
        }
        Expression::Integer { .. } => Some(primitive("int")),
        Expression::Float { .. } => Some(primitive("double")),
        Expression::Bool { .. } => Some(primitive("bool")),
        Expression::Character { .. } => Some(primitive("char")),
        Expression::String { .. } | Expression::FormattedString { .. } => Some(primitive("String")),
        // `(x < 0 ? -x : x)` — both branches must agree; take the first that is known.
        Expression::Conditional {
            then_expression,
            else_expression,
            ..
        } => infer(then_expression).or_else(|| infer(else_expression)),
        // `-x`, `!flag`, `~bits`: the operand's type is preserved (except `!`).
        Expression::Unary { operator, operand, .. } => {
            let ty = infer(operand);
            if let (Some(table), Some(owner)) = (methods, &ty) {
                if let Some(result) = table
                    .get(&(owner.name.text.as_str(), magic::unary(*operator)))
                    .filter(|m| m.operator)
                {
                    return Some(result.ty.clone());
                }
            }
            if matches!(operator, UnaryOperator::Not) {
                Some(primitive("bool"))
            } else {
                ty
            }
        }
        // `x ?? y` keeps the left type (its nullable form is stripped by semantic).
        Expression::NullCoalesce { left, right, .. } => infer(left).or_else(|| infer(right)),
        Expression::Group { expression, .. } => infer(expression),
        Expression::TypeAssert { target, .. } => Some(target.clone()),
        Expression::Call { callee, .. } => match callee.as_ref() {
            Expression::Member { object, member, .. } => {
                let receiver = infer(object);
                let owner = match (&receiver, object.as_ref()) {
                    (Some(ty), _) => ty.name.text.as_str(),
                    (None, Expression::Name(class)) => class.text.as_str(),
                    _ => return None,
                };
                if let Some(ty) =
                    methods.and_then(|table| table.get(&(owner, member.text.as_str())))
                {
                    return Some(ty.ty.clone());
                }
                // AtomicInt lives in the semantic prelude, so there is no
                // method declaration for the closure converter to consult.
                if owner == "AtomicInt" {
                    return Some(primitive(match member.text.as_str() {
                        "load" | "fetchAdd" => "int",
                        "compareAndSwap" => "bool",
                        "store" | "add" | "subtract" => "void",
                        _ => return None,
                    }));
                }
                // Numeric extensions such as x.sqrt() preserve the receiver type.
                receiver
            }
            Expression::Name(name) => {
                if !env.contains_key(&name.text) {
                    if let Some(result) = methods.and_then(|m| m.get(&("", name.text.as_str()))) {
                        return Some(result.ty.clone());
                    }
                }
                if let (Some(table), Some(receiver)) = (methods, env.get(&name.text)) {
                    if let Some(result) = table
                        .get(&(receiver.name.text.as_str(), "__call__"))
                        .filter(|m| m.operator)
                    {
                        return Some(result.ty.clone());
                    }
                }
                Some(primitive(match name.text.as_str() {
                    "len" | "hash" => "int",
                    "contains" => "bool",
                    "repr" | "format" | "str" => "String",
                    other => other,
                }))
            }
            _ => None,
        },
        _ => None,
    }
}
