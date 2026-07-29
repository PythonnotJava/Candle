//! Expands Candle `typedef` declarations into their target types.
//!
//! This pass runs before generic monomorphization so an alias such as
//! `typedef IntList = List<int>` still causes the concrete `List<int>`
//! specialization to be generated.

use std::collections::{HashMap, HashSet};

use candle_ast::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AliasError {
    pub message: String,
}

impl AliasError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

pub fn expand_aliases(unit: &CompilationUnit) -> Result<CompilationUnit, AliasError> {
    let aliases = collect_aliases(unit)?;
    validate_aliases(&aliases)?;
    let mut unit = unit.clone();
    for declaration in &mut unit.declarations {
        rewrite_declaration(declaration, &aliases)?;
    }
    // Aliases are compile-time names and do not need CIR declarations after
    // every use has been expanded.
    unit.declarations
        .retain(|declaration| !matches!(declaration, Declaration::TypeAlias(_)));
    Ok(unit)
}

fn collect_aliases(unit: &CompilationUnit) -> Result<HashMap<String, TypeRef>, AliasError> {
    let mut aliases = HashMap::new();
    for declaration in &unit.declarations {
        let Declaration::TypeAlias(alias) = declaration else {
            continue;
        };
        if aliases
            .insert(alias.name.text.clone(), alias.target.clone())
            .is_some()
        {
            return Err(AliasError::new(format!(
                "type alias `{}` is declared more than once",
                alias.name.text
            )));
        }
    }
    Ok(aliases)
}

fn validate_aliases(aliases: &HashMap<String, TypeRef>) -> Result<(), AliasError> {
    for name in aliases.keys() {
        let mut visiting = HashSet::new();
        validate_alias(name, aliases, &mut visiting)?;
    }
    Ok(())
}

fn validate_alias(
    name: &str,
    aliases: &HashMap<String, TypeRef>,
    visiting: &mut HashSet<String>,
) -> Result<(), AliasError> {
    if !visiting.insert(name.to_owned()) {
        let mut cycle: Vec<_> = visiting.iter().cloned().collect();
        cycle.sort();
        cycle.push(name.to_owned());
        return Err(AliasError::new(format!(
            "cyclic type alias involving `{name}` ({})",
            cycle.join(" -> ")
        )));
    }
    if let Some(target) = aliases.get(name) {
        validate_type(target, aliases, visiting)?;
    }
    visiting.remove(name);
    Ok(())
}

fn validate_type(
    ty: &TypeRef,
    aliases: &HashMap<String, TypeRef>,
    visiting: &mut HashSet<String>,
) -> Result<(), AliasError> {
    if aliases.contains_key(&ty.name.text) {
        validate_alias(&ty.name.text, aliases, visiting)?;
    }
    for argument in &ty.arguments {
        validate_type(argument, aliases, visiting)?;
    }
    Ok(())
}

fn expand_type(ty: &mut TypeRef, aliases: &HashMap<String, TypeRef>) -> Result<(), AliasError> {
    for argument in &mut ty.arguments {
        expand_type(argument, aliases)?;
    }
    if let Some(target) = aliases.get(&ty.name.text) {
        if !ty.arguments.is_empty() {
            return Err(AliasError::new(format!(
                "non-generic type alias `{}` cannot receive type arguments",
                ty.name.text
            )));
        }
        let outer_nullable = ty.nullable;
        let outer_span = ty.span;
        *ty = target.clone();
        expand_type(ty, aliases)?;
        ty.nullable |= outer_nullable;
        ty.span = outer_span;
    }
    Ok(())
}

fn rewrite_declaration(
    declaration: &mut Declaration,
    aliases: &HashMap<String, TypeRef>,
) -> Result<(), AliasError> {
    match declaration {
        Declaration::Function(value) => rewrite_function(value, aliases),
        Declaration::Class(value) => {
            if let Some(superclass) = &mut value.superclass {
                expand_type(superclass, aliases)?;
            }
            for interface in &mut value.interfaces {
                expand_type(interface, aliases)?;
            }
            for field in &mut value.fields {
                expand_type(&mut field.ty, aliases)?;
                if let Some(initializer) = &mut field.initializer {
                    rewrite_expression(initializer, aliases)?;
                }
            }
            for constructor in &mut value.constructors {
                for parameter in &mut constructor.parameters {
                    if let ConstructorParameter::Value(parameter) = parameter {
                        expand_type(&mut parameter.ty, aliases)?;
                        if let Some(default) = &mut parameter.default_value {
                            rewrite_expression(default, aliases)?;
                        }
                    }
                }
                rewrite_block(&mut constructor.body, aliases)?;
            }
            for method in &mut value.methods {
                rewrite_function(&mut method.function, aliases)?;
            }
            Ok(())
        }
        Declaration::Extension(value) => {
            expand_type(&mut value.target, aliases)?;
            for field in &mut value.fields {
                expand_type(&mut field.ty, aliases)?;
                if let Some(initializer) = &mut field.initializer {
                    rewrite_expression(initializer, aliases)?;
                }
            }
            for method in &mut value.methods {
                rewrite_function(&mut method.function, aliases)?;
            }
            Ok(())
        }
        Declaration::TypeAlias(value) => expand_type(&mut value.target, aliases),
    }
}

fn rewrite_function(
    function: &mut FunctionDeclaration,
    aliases: &HashMap<String, TypeRef>,
) -> Result<(), AliasError> {
    expand_type(&mut function.return_type, aliases)?;
    for parameter in &mut function.parameters {
        expand_type(&mut parameter.ty, aliases)?;
        if let Some(default) = &mut parameter.default_value {
            rewrite_expression(default, aliases)?;
        }
    }
    rewrite_block(&mut function.body, aliases)
}

fn rewrite_block(block: &mut Block, aliases: &HashMap<String, TypeRef>) -> Result<(), AliasError> {
    for statement in &mut block.statements {
        rewrite_statement(statement, aliases)?;
    }
    Ok(())
}

fn rewrite_statement(
    statement: &mut Statement,
    aliases: &HashMap<String, TypeRef>,
) -> Result<(), AliasError> {
    match statement {
        Statement::Block(value) => rewrite_block(value, aliases)?,
        Statement::Variable(value) => {
            if let Some(ty) = &mut value.ty {
                expand_type(ty, aliases)?;
            }
            if let Some(initializer) = &mut value.initializer {
                rewrite_expression(initializer, aliases)?;
            }
        }
        Statement::Expression(value) => rewrite_expression(&mut value.expression, aliases)?,
        Statement::If(value) => {
            rewrite_expression(&mut value.condition, aliases)?;
            rewrite_block(&mut value.then_branch, aliases)?;
            if let Some(branch) = &mut value.else_branch {
                rewrite_statement(branch, aliases)?;
            }
        }
        Statement::When(value) => {
            rewrite_expression(&mut value.condition, aliases)?;
            rewrite_block(&mut value.body, aliases)?;
        }
        Statement::For(value) | Statement::ParallelFor(value) => {
            if let Some(initializer) = &mut value.initializer {
                rewrite_statement(initializer, aliases)?;
            }
            if let Some(condition) = &mut value.condition {
                rewrite_expression(condition, aliases)?;
            }
            if let Some(increment) = &mut value.increment {
                rewrite_expression(increment, aliases)?;
            }
            rewrite_block(&mut value.body, aliases)?;
        }
        Statement::ForEach(value) => {
            expand_type(&mut value.variable_type, aliases)?;
            rewrite_expression(&mut value.iterable, aliases)?;
            rewrite_block(&mut value.body, aliases)?;
        }
        Statement::Yield(value) => rewrite_expression(&mut value.value, aliases)?,
        Statement::Return(value) => {
            if let Some(expression) = &mut value.value {
                rewrite_expression(expression, aliases)?;
            }
        }
        Statement::Throw(value) => rewrite_expression(&mut value.value, aliases)?,
        Statement::Try(value) => {
            rewrite_block(&mut value.body, aliases)?;
            for clause in &mut value.catches {
                if let Some(ty) = &mut clause.exception_type {
                    expand_type(ty, aliases)?;
                }
                rewrite_block(&mut clause.body, aliases)?;
            }
            if let Some(finalizer) = &mut value.finalizer {
                rewrite_block(finalizer, aliases)?;
            }
        }
        Statement::Parallel(value) => {
            for section in &mut value.sections {
                rewrite_block(&mut section.body, aliases)?;
            }
        }
        Statement::Signal(value) => rewrite_block(&mut value.body, aliases)?,
        Statement::Break(_) | Statement::Continue(_) | Statement::Ellipsis(_) => {}
    }
    Ok(())
}

fn rewrite_expression(
    expression: &mut Expression,
    aliases: &HashMap<String, TypeRef>,
) -> Result<(), AliasError> {
    match expression {
        Expression::FormattedString { parts, .. } => {
            for part in parts {
                if let FormattedStringPart::Expression(value) = part {
                    rewrite_expression(value, aliases)?;
                }
            }
        }
        Expression::Closure {
            captures,
            capture_types,
            ..
        } => {
            for capture in captures {
                rewrite_expression(capture, aliases)?;
            }
            for ty in capture_types {
                expand_type(ty, aliases)?;
            }
        }
        Expression::CellNew {
            value, value_type, ..
        }
        | Expression::CellGet {
            cell: value,
            value_type,
            ..
        } => {
            rewrite_expression(value, aliases)?;
            expand_type(value_type, aliases)?;
        }
        Expression::CellSet {
            cell,
            value,
            value_type,
            ..
        } => {
            rewrite_expression(cell, aliases)?;
            rewrite_expression(value, aliases)?;
            expand_type(value_type, aliases)?;
        }
        Expression::ClosureSelf { ty, .. } | Expression::ClosureCapture { ty, .. } => {
            expand_type(ty, aliases)?;
        }
        Expression::Lambda {
            parameters, body, ..
        } => {
            for parameter in parameters {
                expand_type(&mut parameter.ty, aliases)?;
                if let Some(default) = &mut parameter.default_value {
                    rewrite_expression(default, aliases)?;
                }
            }
            rewrite_block(body, aliases)?;
        }
        Expression::NamedArgument { value, .. } => rewrite_expression(value, aliases)?,
        Expression::TypeApply {
            callee, arguments, ..
        } => {
            rewrite_expression(callee, aliases)?;
            for argument in arguments {
                expand_type(argument, aliases)?;
            }
        }
        Expression::Member { object, .. } | Expression::SafeMember { object, .. } => {
            rewrite_expression(object, aliases)?
        }
        Expression::Index { object, index, .. } | Expression::SafeIndex { object, index, .. } => {
            rewrite_expression(object, aliases)?;
            rewrite_expression(index, aliases)?;
        }
        Expression::TypeAssert {
            expression, target, ..
        } => {
            rewrite_expression(expression, aliases)?;
            expand_type(target, aliases)?;
        }
        Expression::Group { expression, .. }
        | Expression::Const { expression, .. }
        | Expression::Await { expression, .. }
        | Expression::Unary {
            operand: expression,
            ..
        }
        | Expression::Postfix {
            operand: expression,
            ..
        } => rewrite_expression(expression, aliases)?,
        Expression::Binary { left, right, .. } | Expression::NullCoalesce { left, right, .. } => {
            rewrite_expression(left, aliases)?;
            rewrite_expression(right, aliases)?;
        }
        Expression::Conditional {
            condition,
            then_expression,
            else_expression,
            ..
        } => {
            rewrite_expression(condition, aliases)?;
            rewrite_expression(then_expression, aliases)?;
            rewrite_expression(else_expression, aliases)?;
        }
        Expression::Assignment { target, value, .. } => {
            rewrite_expression(target, aliases)?;
            rewrite_expression(value, aliases)?;
        }
        Expression::Call {
            callee, arguments, ..
        } => {
            rewrite_expression(callee, aliases)?;
            for argument in arguments {
                rewrite_expression(argument, aliases)?;
            }
        }
        Expression::MapLiteral { entries, .. } => {
            for (key, value) in entries {
                rewrite_expression(key, aliases)?;
                rewrite_expression(value, aliases)?;
            }
        }
        Expression::ListLiteral { elements, .. } => {
            for element in elements {
                rewrite_expression(element, aliases)?;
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

#[cfg(test)]
mod tests {
    use super::*;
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
    fn ty(text: &str) -> TypeRef {
        TypeRef {
            name: name(text),
            arguments: vec![],
            nullable: false,
            span: span(),
        }
    }

    #[test]
    fn expands_nested_aliases_and_preserves_nullable_use() {
        let aliases = HashMap::from([
            ("Number".into(), ty("int")),
            (
                "MaybeNumber".into(),
                TypeRef {
                    name: name("Number"),
                    arguments: vec![],
                    nullable: true,
                    span: span(),
                },
            ),
        ]);
        let mut value = TypeRef {
            name: name("MaybeNumber"),
            arguments: vec![],
            nullable: true,
            span: span(),
        };
        expand_type(&mut value, &aliases).unwrap();
        assert_eq!(value.name.text, "int");
        assert!(value.nullable);
    }

    #[test]
    fn rejects_alias_cycles() {
        let aliases = HashMap::from([("A".into(), ty("B")), ("B".into(), ty("A"))]);
        let error = validate_aliases(&aliases).unwrap_err();
        assert!(error.message.contains("cyclic"));
    }
}
