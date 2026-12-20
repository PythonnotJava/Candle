//! Normalizes Candle calls to positional argument order.
//!
//! This pass runs after generic monomorphization and before semantic checking.
//! It validates named/default/required arguments and materializes omitted
//! default expressions at each call site, so the interpreter and CIR only see
//! ordinary positional calls.

use std::collections::HashMap;

use candle_ast::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindError {
    pub message: String,
}

impl BindError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

pub fn bind_calls(unit: &CompilationUnit) -> Result<CompilationUnit, BindError> {
    let mut unit = unit.clone();
    let signatures = collect_signatures(&unit);
    for declaration in &mut unit.declarations {
        rewrite_declaration(declaration, &signatures)?;
    }
    Ok(unit)
}

fn collect_signatures(unit: &CompilationUnit) -> HashMap<String, Vec<Parameter>> {
    let mut result = HashMap::new();
    for declaration in &unit.declarations {
        match declaration {
            Declaration::Function(function) => {
                result.insert(function.name.text.clone(), function.parameters.clone());
            }
            Declaration::Class(class) => {
                for method in &class.methods {
                    result.insert(
                        format!("{}::{}", class.name.text, method.function.name.text),
                        method.function.parameters.clone(),
                    );
                }
                // Constructor calls are ordinary `Name(...)` calls, so the class
                // name has to resolve to a parameter list for named arguments and
                // default values to be bound (`C(1, b: 5)`).
                if class.constructors.len() == 1 {
                    let constructor = &class.constructors[0];
                    let mut parameters = Vec::new();
                    let mut ok = true;
                    for parameter in &constructor.parameters {
                        match parameter {
                            ConstructorParameter::Value(value) => parameters.push(value.clone()),
                            ConstructorParameter::Field { name, span } => {
                                let Some(field) = class
                                    .fields
                                    .iter()
                                    .find(|field| field.name.text == name.text)
                                else {
                                    ok = false;
                                    break;
                                };
                                parameters.push(Parameter {
                                    span: *span,
                                    ty: field.ty.clone(),
                                    name: name.clone(),
                                    required: false,
                                    named: false,
                                    default_value: None,
                                });
                            }
                        }
                    }
                    if ok {
                        result.insert(class.name.text.clone(), parameters);
                    }
                }
            }
            Declaration::TypeAlias(_) | Declaration::Extension(_) => {}
        }
    }
    result
}

fn rewrite_declaration(
    declaration: &mut Declaration,
    signatures: &HashMap<String, Vec<Parameter>>,
) -> Result<(), BindError> {
    match declaration {
        Declaration::Function(function) => rewrite_function(function, signatures),
        Declaration::Class(class) => {
            // Inside a class body a bare method name (`this.var(ddof:)`) must
            // resolve to *this* class's method, not to some other class with the
            // same name, so the class's own signatures take precedence.
            let mut scoped = signatures.clone();
            for method in &class.methods {
                scoped.insert(
                    method.function.name.text.clone(),
                    method.function.parameters.clone(),
                );
            }
            let signatures = &scoped;
            for field in &mut class.fields {
                if let Some(value) = &mut field.initializer {
                    rewrite_expression(value, signatures)?;
                }
            }
            for constructor in &mut class.constructors {
                for parameter in &mut constructor.parameters {
                    if let ConstructorParameter::Value(parameter) = parameter {
                        if let Some(value) = &mut parameter.default_value {
                            rewrite_expression(value, signatures)?;
                        }
                    }
                }
                rewrite_block(&mut constructor.body, signatures)?;
            }
            for method in &mut class.methods {
                rewrite_function(&mut method.function, signatures)?;
            }
            Ok(())
        }
        Declaration::Extension(extension) => {
            for field in &mut extension.fields {
                if let Some(value) = &mut field.initializer {
                    rewrite_expression(value, signatures)?;
                }
            }
            for method in &mut extension.methods {
                rewrite_function(&mut method.function, signatures)?;
            }
            Ok(())
        }
        Declaration::TypeAlias(_) => Ok(()),
    }
}

fn rewrite_function(
    function: &mut FunctionDeclaration,
    signatures: &HashMap<String, Vec<Parameter>>,
) -> Result<(), BindError> {
    for parameter in &mut function.parameters {
        if let Some(value) = &mut parameter.default_value {
            rewrite_expression(value, signatures)?;
        }
    }
    rewrite_block(&mut function.body, signatures)
}

fn rewrite_block(
    block: &mut Block,
    signatures: &HashMap<String, Vec<Parameter>>,
) -> Result<(), BindError> {
    for statement in &mut block.statements {
        rewrite_statement(statement, signatures)?;
    }
    Ok(())
}

fn rewrite_statement(
    statement: &mut Statement,
    signatures: &HashMap<String, Vec<Parameter>>,
) -> Result<(), BindError> {
    match statement {
        Statement::Block(value) => rewrite_block(value, signatures)?,
        Statement::Variable(value) => {
            if let Some(expression) = &mut value.initializer {
                rewrite_expression(expression, signatures)?;
            }
        }
        Statement::Expression(value) => rewrite_expression(&mut value.expression, signatures)?,
        Statement::If(value) => {
            rewrite_expression(&mut value.condition, signatures)?;
            rewrite_block(&mut value.then_branch, signatures)?;
            if let Some(branch) = &mut value.else_branch {
                rewrite_statement(branch, signatures)?;
            }
        }
        Statement::When(value) => {
            rewrite_expression(&mut value.condition, signatures)?;
            rewrite_block(&mut value.body, signatures)?;
        }
        Statement::For(value) | Statement::ParallelFor(value) => {
            if let Some(initializer) = &mut value.initializer {
                rewrite_statement(initializer, signatures)?;
            }
            if let Some(condition) = &mut value.condition {
                rewrite_expression(condition, signatures)?;
            }
            if let Some(increment) = &mut value.increment {
                rewrite_expression(increment, signatures)?;
            }
            rewrite_block(&mut value.body, signatures)?;
        }
        Statement::ForEach(value) => {
            rewrite_expression(&mut value.iterable, signatures)?;
            rewrite_block(&mut value.body, signatures)?;
        }
        Statement::Yield(value) => rewrite_expression(&mut value.value, signatures)?,
        Statement::Return(value) => {
            if let Some(expression) = &mut value.value {
                rewrite_expression(expression, signatures)?;
            }
        }
        Statement::Throw(value) => rewrite_expression(&mut value.value, signatures)?,
        Statement::Try(value) => {
            rewrite_block(&mut value.body, signatures)?;
            for clause in &mut value.catches {
                rewrite_block(&mut clause.body, signatures)?;
            }
            if let Some(finalizer) = &mut value.finalizer {
                rewrite_block(finalizer, signatures)?;
            }
        }
        Statement::Parallel(value) => {
            for section in &mut value.sections {
                rewrite_block(&mut section.body, signatures)?;
            }
        }
        Statement::Signal(value) => rewrite_block(&mut value.body, signatures)?,
        Statement::Break(_) | Statement::Continue(_) => {}
    }
    Ok(())
}

fn rewrite_expression(
    expression: &mut Expression,
    signatures: &HashMap<String, Vec<Parameter>>,
) -> Result<(), BindError> {
    match expression {
        Expression::Call {
            callee, arguments, ..
        } => {
            rewrite_expression(callee, signatures)?;
            for argument in arguments.iter_mut() {
                rewrite_expression(argument, signatures)?;
            }
            let key = match callee.as_ref() {
                Expression::Name(name) => Some(name.text.clone()),
                // Method signatures need receiver type information. Until HIR
                // carries it, method calls keep their source argument order.
                Expression::Member { .. } => None,
                _ => None,
            };
            if key.as_deref() == Some("File") {
                *arguments = bind_file_arguments(arguments, callee.span())?;
            } else if matches!(callee.as_ref(), Expression::Member { member, .. } if member.text == "seek")
                && arguments.len() == 1
            {
                arguments.push(builtin_member("SeekOrigin", "start", callee.span()));
            } else if matches!(callee.as_ref(), Expression::Member { member, .. } if member.text == "readBytes")
                && arguments.is_empty()
            {
                arguments.push(Expression::Integer {
                    value: -1,
                    span: callee.span(),
                });
            } else if let Some(parameters) = key.as_ref().and_then(|key| signatures.get(key)) {
                *arguments = bind_arguments(key.as_ref().unwrap(), parameters, arguments)?;
            } else if let Expression::Member { object, member, .. } = callee.as_ref() {
                // Static call on a class name: `Stats.var(a, ddof: 1)` — the owner
                // is written out, so the signature is exactly `Class::method`.
                let qualified = match object.as_ref() {
                    Expression::Name(class) => Some(format!("{}::{}", class.text, member.text)),
                    _ => None,
                };
                let is_this = matches!(object.as_ref(), Expression::Name(name) if name.text == "this");
                let resolved = if is_this {
                    signatures.get(&member.text)
                } else {
                    qualified.as_ref().and_then(|key| signatures.get(key))
                }
                    // Method calls on a value carry no receiver type here, so the
                    // signature is looked up by bare member name (`this.var(ddof:)`).
                    .or_else(|| method_signature(signatures, &member.text, arguments));
                if let Some(parameters) = resolved {
                    *arguments = bind_arguments(&member.text, parameters, arguments)?;
                } else if arguments.iter().any(is_named_argument) {
                    return Err(BindError::new(
                        "named arguments require a statically known function target",
                    ));
                }
            } else if arguments.iter().any(is_named_argument) {
                return Err(BindError::new(
                    "named arguments require a statically known function target",
                ));
            }
        }
        Expression::FormattedString { parts, .. } => {
            for part in parts {
                if let FormattedStringPart::Expression(value) = part {
                    rewrite_expression(value, signatures)?;
                }
            }
        }
        Expression::Closure { captures, .. } => {
            for capture in captures {
                rewrite_expression(capture, signatures)?;
            }
        }
        Expression::CellNew { value, .. } | Expression::CellGet { cell: value, .. } => {
            rewrite_expression(value, signatures)?
        }
        Expression::CellSet { cell, value, .. } => {
            rewrite_expression(cell, signatures)?;
            rewrite_expression(value, signatures)?;
        }
        Expression::ClosureSelf { .. } | Expression::ClosureCapture { .. } => {}
        Expression::Lambda {
            parameters, body, ..
        } => {
            for parameter in parameters {
                if let Some(value) = &mut parameter.default_value {
                    rewrite_expression(value, signatures)?;
                }
            }
            rewrite_block(body, signatures)?;
        }
        Expression::NamedArgument { value, .. } => rewrite_expression(value, signatures)?,
        Expression::TypeApply { callee, .. }
        | Expression::Group {
            expression: callee, ..
        }
        | Expression::Const {
            expression: callee, ..
        }
        | Expression::Await {
            expression: callee, ..
        }
        | Expression::Unary {
            operand: callee, ..
        }
        | Expression::Postfix {
            operand: callee, ..
        } => rewrite_expression(callee, signatures)?,
        Expression::Member { object, .. } | Expression::SafeMember { object, .. } => {
            rewrite_expression(object, signatures)?
        }
        Expression::Index { object, index, .. } | Expression::SafeIndex { object, index, .. } => {
            rewrite_expression(object, signatures)?;
            rewrite_expression(index, signatures)?;
        }
        Expression::TypeAssert { expression, .. } => rewrite_expression(expression, signatures)?,
        Expression::Binary { left, right, .. } | Expression::NullCoalesce { left, right, .. } => {
            rewrite_expression(left, signatures)?;
            rewrite_expression(right, signatures)?;
        }
        Expression::Conditional {
            condition,
            then_expression,
            else_expression,
            ..
        } => {
            rewrite_expression(condition, signatures)?;
            rewrite_expression(then_expression, signatures)?;
            rewrite_expression(else_expression, signatures)?;
        }
        Expression::Assignment { target, value, .. } => {
            rewrite_expression(target, signatures)?;
            rewrite_expression(value, signatures)?;
        }
        Expression::MapLiteral { entries, .. } => {
            for (key, value) in entries {
                rewrite_expression(key, signatures)?;
                rewrite_expression(value, signatures)?;
            }
        }
        Expression::ListLiteral { elements, .. } => {
            for element in elements {
                rewrite_expression(element, signatures)?;
            }
        }
        Expression::Integer { .. }
        | Expression::Float { .. }
        | Expression::Bool { .. }
        | Expression::String { .. }
        | Expression::Character { .. }
        | Expression::Null { .. }
        | Expression::Name(_) => {}
    }
    Ok(())
}

/// Signature of a method looked up by bare name.
///
/// A method name is not scoped by its receiver type at this stage of the
/// pipeline, so several declarations can share the name (`Array.std` and
/// `Stats.std`). Candidates are narrowed by the actual call shape: every named
/// argument must exist in the signature and there may be no more positional
/// arguments than parameters. Exactly one candidate must survive.
fn method_signature<'a>(
    signatures: &'a HashMap<String, Vec<Parameter>>,
    name: &str,
    arguments: &[Expression],
) -> Option<&'a Vec<Parameter>> {
    let suffix = format!("::{name}");
    let named: Vec<&str> = arguments
        .iter()
        .filter_map(|argument| match argument {
            Expression::NamedArgument { name, .. } => Some(name.text.as_str()),
            _ => None,
        })
        .collect();
    let positional = arguments.len() - named.len();
    let mut found: Option<&Vec<Parameter>> = None;
    for (key, parameters) in signatures {
        if key != name && !key.ends_with(&suffix) {
            continue;
        }
        if positional > parameters.len() {
            continue;
        }
        // The candidate must be fully bindable with this call shape: every
        // positional parameter that no named argument supplies needs a value.
        let unbound_positional = parameters
            .iter()
            .filter(|parameter| {
                !parameter.named
                    && !parameter.required
                    && parameter.default_value.is_none()
                    && !named.contains(&parameter.name.text.as_str())
            })
            .count();
        if positional < unbound_positional {
            continue;
        }
        if !named
            .iter()
            .all(|argument| parameters.iter().any(|p| p.name.text == *argument))
        {
            continue;
        }
        if let Some(previous) = found {
            // Generic + specialized copies of the same class both declare the
            // method (`Array.var` and `Array__double.var`), so identical
            // parameter lists are not a real ambiguity.
            let same_shape = previous.len() == parameters.len()
                && previous
                    .iter()
                    .zip(parameters.iter())
                    .all(|(left, right)| left.name.text == right.name.text);
            if !same_shape {
                return None;
            }
            continue;
        }
        found = Some(parameters);
    }
    found
}

fn is_named_argument(expression: &Expression) -> bool {
    matches!(expression, Expression::NamedArgument { .. })
}

fn builtin_member(owner: &str, member: &str, span: candle_source::Span) -> Expression {
    Expression::Member {
        object: Box::new(Expression::Name(Name {
            text: owner.into(),
            span,
        })),
        member: Name {
            text: member.into(),
            span,
        },
        span,
    }
}

fn bind_file_arguments(
    arguments: &[Expression],
    span: candle_source::Span,
) -> Result<Vec<Expression>, BindError> {
    let names = ["path", "mode", "contentType", "encoding"];
    let defaults = [
        None,
        Some(builtin_member("FileMode", "ReadOnly", span)),
        Some(builtin_member("FileContentType", "text", span)),
        Some(builtin_member("Encoding", "utf8", span)),
    ];
    let mut bound: Vec<Option<Expression>> = vec![None; 4];
    let mut positional = 0usize;
    let mut saw_named = false;
    for argument in arguments {
        match argument {
            Expression::NamedArgument { name, value, .. } => {
                saw_named = true;
                let index = names
                    .iter()
                    .position(|candidate| *candidate == name.text)
                    .ok_or_else(|| {
                        BindError::new(format!("File has no parameter named `{}`", name.text))
                    })?;
                if bound[index].is_some() {
                    return Err(BindError::new(format!(
                        "argument `{}` was provided more than once",
                        name.text
                    )));
                }
                bound[index] = Some((**value).clone());
            }
            value => {
                if saw_named {
                    return Err(BindError::new(
                        "positional arguments cannot follow named arguments",
                    ));
                }
                if positional >= 4 {
                    return Err(BindError::new("File received too many arguments"));
                }
                bound[positional] = Some(value.clone());
                positional += 1;
            }
        }
    }
    if bound[0].is_none() {
        return Err(BindError::new("File requires path"));
    }
    for index in 1..4 {
        if bound[index].is_none() {
            bound[index] = defaults[index].clone();
        }
    }
    Ok(bound.into_iter().map(Option::unwrap).collect())
}

fn bind_arguments(
    function: &str,
    parameters: &[Parameter],
    arguments: &[Expression],
) -> Result<Vec<Expression>, BindError> {
    let mut bound: Vec<Option<Expression>> = vec![None; parameters.len()];
    let mut positional_index = 0usize;
    let mut saw_named = false;

    for argument in arguments {
        match argument {
            Expression::NamedArgument { name, value, .. } => {
                saw_named = true;
                let Some(index) = parameters
                    .iter()
                    .position(|parameter| parameter.name.text == name.text)
                else {
                    return Err(BindError::new(format!(
                        "function `{function}` has no parameter named `{}`",
                        name.text
                    )));
                };
                if bound[index].is_some() {
                    return Err(BindError::new(format!(
                        "argument `{}` was provided more than once",
                        name.text
                    )));
                }
                bound[index] = Some((**value).clone());
            }
            value => {
                if saw_named {
                    return Err(BindError::new(
                        "positional arguments cannot follow named arguments",
                    ));
                }
                while positional_index < parameters.len()
                    && (parameters[positional_index].named || parameters[positional_index].required)
                {
                    positional_index += 1;
                }
                if positional_index >= parameters.len() {
                    return Err(BindError::new(format!(
                        "function `{function}` received too many positional arguments"
                    )));
                }
                bound[positional_index] = Some(value.clone());
                positional_index += 1;
            }
        }
    }

    let mut result = Vec::with_capacity(parameters.len());
    for (index, parameter) in parameters.iter().enumerate() {
        if let Some(value) = bound[index].take() {
            result.push(value);
        } else if let Some(default) = &parameter.default_value {
            result.push(default.clone());
        } else {
            return Err(BindError::new(format!(
                "missing {}argument `{}` for function `{function}`",
                if parameter.required { "required " } else { "" },
                parameter.name.text
            )));
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use candle_ast::{Name, TypeRef};
    use candle_source::{FileId, Span};

    fn span() -> Span {
        Span::new(FileId(0), 0, 1)
    }
    fn name(text: &str) -> Name {
        Name {
            text: text.into(),
            span: span(),
        }
    }
    fn int(value: i64) -> Expression {
        Expression::Integer {
            value,
            span: span(),
        }
    }
    fn parameter(
        text: &str,
        named: bool,
        required: bool,
        default: Option<Expression>,
    ) -> Parameter {
        Parameter {
            ty: TypeRef {
                name: name("int"),
                arguments: vec![],
                nullable: false,
                span: span(),
            },
            name: name(text),
            required,
            named,
            default_value: default,
            span: span(),
        }
    }

    #[test]
    fn reorders_named_arguments_and_materializes_defaults() {
        let parameters = vec![
            parameter("a", false, false, None),
            parameter("b", false, false, Some(int(5))),
            parameter("c", true, true, None),
        ];
        let args = vec![
            int(1),
            Expression::NamedArgument {
                name: name("c"),
                value: Box::new(int(8)),
                span: span(),
            },
        ];
        let bound = bind_arguments("add", &parameters, &args).unwrap();
        assert!(matches!(bound[0], Expression::Integer { value: 1, .. }));
        assert!(matches!(bound[1], Expression::Integer { value: 5, .. }));
        assert!(matches!(bound[2], Expression::Integer { value: 8, .. }));
    }

    #[test]
    fn rejects_missing_required_named_argument() {
        let parameters = vec![parameter("value", true, true, None)];
        let error = bind_arguments("work", &parameters, &[]).unwrap_err();
        assert!(error.message.contains("required"));
    }
}
