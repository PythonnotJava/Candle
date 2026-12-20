//! Generic specialization (monomorphization) for Candle.
//!
//! This pass runs after parsing/module linking and before semantic analysis. It turns
//! concrete applications such as `Box<int>` and `identity<String>` into ordinary,
//! uniquely named declarations understood by the existing object/CIR pipeline.

use std::collections::{HashMap, HashSet, VecDeque};

use candle_ast::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonomorphizeError {
    pub message: String,
}

pub fn monomorphize(unit: &CompilationUnit) -> Result<CompilationUnit, MonomorphizeError> {
    Monomorphizer::new(unit).run()
}

struct Monomorphizer<'a> {
    source: &'a CompilationUnit,
    generic_classes: HashMap<String, &'a ClassDeclaration>,
    generic_functions: HashMap<String, &'a FunctionDeclaration>,
    concrete_names: HashMap<String, String>,
    pending: VecDeque<(String, Vec<TypeRef>, bool)>,
    queued: HashSet<String>,
    generated: Vec<Declaration>,
}

impl<'a> Monomorphizer<'a> {
    fn new(source: &'a CompilationUnit) -> Self {
        let mut generic_classes = HashMap::new();
        let mut generic_functions = HashMap::new();
        for declaration in &source.declarations {
            match declaration {
                Declaration::Class(value) if !value.type_parameters.is_empty() => {
                    generic_classes.insert(value.name.text.clone(), value);
                }
                Declaration::Function(value) if !value.type_parameters.is_empty() => {
                    generic_functions.insert(value.name.text.clone(), value);
                }
                Declaration::TypeAlias(_) => {}
                _ => {}
            }
        }
        Self {
            source,
            generic_classes,
            generic_functions,
            concrete_names: HashMap::new(),
            pending: VecDeque::new(),
            queued: HashSet::new(),
            generated: Vec::new(),
        }
    }

    fn run(mut self) -> Result<CompilationUnit, MonomorphizeError> {
        let mut declarations: Vec<_> = self
            .source
            .declarations
            .iter()
            .filter(|value| match value {
                Declaration::Class(c) => c.type_parameters.is_empty(),
                Declaration::Function(f) => f.type_parameters.is_empty(),
                Declaration::TypeAlias(_) | Declaration::Extension(_) => true,
            })
            .cloned()
            .collect();

        for declaration in &mut declarations {
            self.rewrite_declaration(declaration, &HashMap::new())?;
        }
        let mut emitted_names: HashSet<String> = declarations
            .iter()
            .map(|declaration| match declaration {
                Declaration::Class(value) => value.name.text.clone(),
                Declaration::Function(value) => value.name.text.clone(),
                Declaration::TypeAlias(value) => value.name.text.clone(),
                Declaration::Extension(_) => String::new(),
            })
            .filter(|name| !name.is_empty())
            .collect();
        while let Some((name, arguments, is_class)) = self.pending.pop_front() {
            let key = specialization_key(&name, &arguments);
            let concrete = self.concrete_names[&key].clone();
            if emitted_names.contains(&concrete) {
                continue;
            }
            emitted_names.insert(concrete.clone());
            if is_class {
                if is_prelude_generic(&name) && !self.generic_classes.contains_key(&name) {
                    self.generated
                        .push(Declaration::Class(synthetic_prelude_class(
                            &name,
                            &concrete,
                            &arguments,
                            self.source.span,
                        )?));
                    if name == "List" {
                        self.enqueue("Iterator", &arguments, true);
                    } else if name == "Stream" {
                        let bool_type = TypeRef {
                            name: Name {
                                text: "bool".into(),
                                span: self.source.span,
                            },
                            arguments: vec![],
                            nullable: false,
                            span: self.source.span,
                        };
                        self.enqueue("Future", &[bool_type], true);
                    }
                    continue;
                }
                let template = self
                    .generic_classes
                    .get(&name)
                    .ok_or_else(|| err(format!("unknown generic class `{name}`")))?;
                check_arity(&name, &template.type_parameters, &arguments)?;
                let substitutions = substitutions(&template.type_parameters, &arguments);
                let mut value = (*template).clone();
                value.name.text = concrete;
                value.type_parameters.clear();
                self.rewrite_class(&mut value, &substitutions)?;
                self.generated.push(Declaration::Class(value));
            } else {
                let template = self
                    .generic_functions
                    .get(&name)
                    .ok_or_else(|| err(format!("unknown generic function `{name}`")))?;
                check_arity(&name, &template.type_parameters, &arguments)?;
                let substitutions = substitutions(&template.type_parameters, &arguments);
                let mut value = (*template).clone();
                value.name.text = concrete;
                value.type_parameters.clear();
                self.rewrite_function(&mut value, &substitutions)?;
                self.generated.push(Declaration::Function(value));
            }
        }
        declarations.extend(self.generated);
        Ok(CompilationUnit {
            imports: self.source.imports.clone(),
            exports: self.source.exports.clone(),
            declarations,
            span: self.source.span,
        })
    }

    fn rewrite_declaration(
        &mut self,
        declaration: &mut Declaration,
        substitutions: &HashMap<String, TypeRef>,
    ) -> Result<(), MonomorphizeError> {
        match declaration {
            Declaration::Class(value) => self.rewrite_class(value, substitutions),
            Declaration::Function(value) => self.rewrite_function(value, substitutions),
            Declaration::TypeAlias(value) => self.rewrite_type(&mut value.target, substitutions),
            Declaration::Extension(value) => {
                self.rewrite_type(&mut value.target, substitutions)?;
                for method in &mut value.methods {
                    self.rewrite_function(&mut method.function, substitutions)?;
                }
                for field in &mut value.fields {
                    self.rewrite_type(&mut field.ty, substitutions)?;
                    if let Some(expression) = &mut field.initializer {
                        self.rewrite_expression(expression, substitutions)?;
                    }
                }
                Ok(())
            }
        }
    }

    fn rewrite_class(
        &mut self,
        value: &mut ClassDeclaration,
        substitutions: &HashMap<String, TypeRef>,
    ) -> Result<(), MonomorphizeError> {
        if let Some(ty) = &mut value.superclass {
            self.rewrite_type(ty, substitutions)?;
        }
        for ty in &mut value.interfaces {
            self.rewrite_type(ty, substitutions)?;
        }
        for field in &mut value.fields {
            self.rewrite_type(&mut field.ty, substitutions)?;
            if let Some(expression) = &mut field.initializer {
                self.rewrite_expression(expression, substitutions)?;
            }
        }
        for constructor in &mut value.constructors {
            for parameter in &mut constructor.parameters {
                if let ConstructorParameter::Value(parameter) = parameter {
                    self.rewrite_type(&mut parameter.ty, substitutions)?;
                }
            }
            self.rewrite_block(&mut constructor.body, substitutions)?;
        }
        for method in &mut value.methods {
            self.rewrite_function(&mut method.function, substitutions)?;
        }
        Ok(())
    }

    fn rewrite_function(
        &mut self,
        value: &mut FunctionDeclaration,
        substitutions: &HashMap<String, TypeRef>,
    ) -> Result<(), MonomorphizeError> {
        self.rewrite_type(&mut value.return_type, substitutions)?;
        for parameter in &mut value.parameters {
            self.rewrite_type(&mut parameter.ty, substitutions)?;
        }
        self.rewrite_block(&mut value.body, substitutions)
    }

    fn rewrite_type(
        &mut self,
        ty: &mut TypeRef,
        substitutions: &HashMap<String, TypeRef>,
    ) -> Result<(), MonomorphizeError> {
        if let Some(replacement) = substitutions.get(&ty.name.text) {
            let nullable = ty.nullable;
            let span = ty.span;
            *ty = replacement.clone();
            ty.nullable |= nullable;
            ty.span = span;
            return Ok(());
        }
        for argument in &mut ty.arguments {
            self.rewrite_type(argument, substitutions)?;
        }
        if !ty.arguments.is_empty() && ty.name.text != "Function" {
            if self.generic_classes.contains_key(&ty.name.text) || is_prelude_generic(&ty.name.text)
            {
                let concrete = self.enqueue(&ty.name.text, &ty.arguments, true);
                ty.name.text = concrete;
                ty.arguments.clear();
            } else {
                return Err(err(format!("type `{}` is not generic", ty.name.text)));
            }
        }
        Ok(())
    }

    fn rewrite_block(
        &mut self,
        block: &mut Block,
        substitutions: &HashMap<String, TypeRef>,
    ) -> Result<(), MonomorphizeError> {
        for statement in &mut block.statements {
            self.rewrite_statement(statement, substitutions)?;
        }
        Ok(())
    }

    fn rewrite_statement(
        &mut self,
        statement: &mut Statement,
        substitutions: &HashMap<String, TypeRef>,
    ) -> Result<(), MonomorphizeError> {
        match statement {
            Statement::Block(value) => self.rewrite_block(value, substitutions)?,
            Statement::Variable(value) => {
                if let (
                    Some(TypeRef {
                        name, arguments, ..
                    }),
                    Some(Expression::MapLiteral {
                        entries,
                        key_type,
                        value_type,
                        ..
                    }),
                ) = (&value.ty, &mut value.initializer)
                {
                    if entries.is_empty() && name.text == "Map" && arguments.len() == 2 {
                        *key_type = Some(arguments[0].clone());
                        *value_type = Some(arguments[1].clone());
                    }
                }
                if let Some(ty) = &mut value.ty {
                    self.rewrite_type(ty, substitutions)?;
                }
                if let Some(value) = &mut value.initializer {
                    self.rewrite_expression(value, substitutions)?;
                }
            }
            Statement::Expression(value) => {
                self.rewrite_expression(&mut value.expression, substitutions)?
            }
            Statement::If(value) => {
                self.rewrite_expression(&mut value.condition, substitutions)?;
                self.rewrite_block(&mut value.then_branch, substitutions)?;
                if let Some(other) = &mut value.else_branch {
                    self.rewrite_statement(other, substitutions)?;
                }
            }
            Statement::When(value) => {
                self.rewrite_expression(&mut value.condition, substitutions)?;
                self.rewrite_block(&mut value.body, substitutions)?;
            }
            Statement::For(value) => {
                if let Some(init) = &mut value.initializer {
                    self.rewrite_statement(init, substitutions)?;
                }
                if let Some(condition) = &mut value.condition {
                    self.rewrite_expression(condition, substitutions)?;
                }
                if let Some(increment) = &mut value.increment {
                    self.rewrite_expression(increment, substitutions)?;
                }
                self.rewrite_block(&mut value.body, substitutions)?;
            }
            Statement::ForEach(value) => {
                self.rewrite_type(&mut value.variable_type, substitutions)?;
                self.rewrite_expression(&mut value.iterable, substitutions)?;
                self.rewrite_block(&mut value.body, substitutions)?;
            }
            Statement::Yield(value) => self.rewrite_expression(&mut value.value, substitutions)?,
            Statement::Return(value) => {
                if let Some(expression) = &mut value.value {
                    self.rewrite_expression(expression, substitutions)?;
                }
            }
            Statement::Break(_) | Statement::Continue(_) => {}
            Statement::Throw(value) => self.rewrite_expression(&mut value.value, substitutions)?,
            Statement::Parallel(value) => {
                for section in &mut value.sections {
                    self.rewrite_block(&mut section.body, substitutions)?;
                }
            }
            Statement::ParallelFor(value) => {
                if let Some(init) = &mut value.initializer {
                    self.rewrite_statement(init, substitutions)?;
                }
                if let Some(condition) = &mut value.condition {
                    self.rewrite_expression(condition, substitutions)?;
                }
                if let Some(increment) = &mut value.increment {
                    self.rewrite_expression(increment, substitutions)?;
                }
                self.rewrite_block(&mut value.body, substitutions)?;
            }
            Statement::Signal(value) => self.rewrite_block(&mut value.body, substitutions)?,
            Statement::Try(value) => {
                self.rewrite_block(&mut value.body, substitutions)?;
                for clause in &mut value.catches {
                    if let Some(ty) = &mut clause.exception_type {
                        self.rewrite_type(ty, substitutions)?;
                    }
                    self.rewrite_block(&mut clause.body, substitutions)?;
                }
                if let Some(block) = &mut value.finalizer {
                    self.rewrite_block(block, substitutions)?;
                }
            }
        }
        Ok(())
    }

    fn rewrite_expression(
        &mut self,
        expression: &mut Expression,
        substitutions: &HashMap<String, TypeRef>,
    ) -> Result<(), MonomorphizeError> {
        match expression {
            Expression::TypeApply {
                callee,
                arguments,
                span,
            } => {
                for argument in arguments.iter_mut() {
                    self.rewrite_type(argument, substitutions)?;
                }
                let Expression::Name(name) = callee.as_ref() else {
                    return Err(err("generic call target must be a name"));
                };
                // `Name<T>` may be a generic class that is declared in this
                // compilation unit or a prelude generic. `Array` in particular is
                // only declared when the panum bootstrap file is loaded, so a
                // `Array<float>._allocate(...)` reference also specializes it
                // through the prelude path (the runtime owns its layout).
                let is_class =
                    self.generic_classes.contains_key(&name.text) || is_prelude_generic(&name.text);
                if !is_class && !self.generic_functions.contains_key(&name.text) {
                    // Unknown but *looks* like a generic class: `Array<float>._x()`.
                    // Monomorphization cannot invent the class, but the reference
                    // must still resolve to the specialized name so downstream
                    // passes see `Array__float`.
                    if is_prelude_generic(&name.text) {
                        let concrete = self.enqueue(&name.text, arguments, true);
                        *expression = Expression::Name(Name {
                            text: concrete,
                            span: *span,
                        });
                        return Ok(());
                    }
                    return Err(err(format!("`{}` is not generic", name.text)));
                }
                let concrete = self.enqueue(&name.text, arguments, is_class);
                *expression = Expression::Name(Name {
                    text: concrete,
                    span: *span,
                });
            }
            Expression::FormattedString { parts, .. } => {
                for part in parts {
                    if let FormattedStringPart::Expression(value) = part {
                        self.rewrite_expression(value, substitutions)?;
                    }
                }
            }
            Expression::Closure {
                captures,
                capture_types,
                ..
            } => {
                for capture in captures {
                    self.rewrite_expression(capture, substitutions)?;
                }
                for ty in capture_types {
                    self.rewrite_type(ty, substitutions)?;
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
                self.rewrite_expression(value, substitutions)?;
                self.rewrite_type(value_type, substitutions)?;
            }
            Expression::CellSet {
                cell,
                value,
                value_type,
                ..
            } => {
                self.rewrite_expression(cell, substitutions)?;
                self.rewrite_expression(value, substitutions)?;
                self.rewrite_type(value_type, substitutions)?;
            }
            Expression::ClosureSelf { ty, .. } | Expression::ClosureCapture { ty, .. } => {
                self.rewrite_type(ty, substitutions)?
            }
            Expression::Lambda {
                parameters, body, ..
            } => {
                for parameter in parameters {
                    self.rewrite_type(&mut parameter.ty, substitutions)?;
                    if let Some(value) = &mut parameter.default_value {
                        self.rewrite_expression(value, substitutions)?;
                    }
                }
                self.rewrite_block(body, substitutions)?;
            }
            Expression::NamedArgument { value, .. } => {
                self.rewrite_expression(value, substitutions)?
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
            } => self.rewrite_expression(expression, substitutions)?,
            Expression::Member { object, .. } | Expression::SafeMember { object, .. } => {
                self.rewrite_expression(object, substitutions)?
            }
            Expression::Index { object, index, .. }
            | Expression::SafeIndex { object, index, .. } => {
                self.rewrite_expression(object, substitutions)?;
                self.rewrite_expression(index, substitutions)?;
            }
            Expression::TypeAssert {
                expression, target, ..
            } => {
                self.rewrite_expression(expression, substitutions)?;
                self.rewrite_type(target, substitutions)?;
            }
            Expression::Binary { left, right, .. }
            | Expression::NullCoalesce { left, right, .. } => {
                self.rewrite_expression(left, substitutions)?;
                self.rewrite_expression(right, substitutions)?;
            }
            Expression::Conditional {
                condition,
                then_expression,
                else_expression,
                ..
            } => {
                self.rewrite_expression(condition, substitutions)?;
                self.rewrite_expression(then_expression, substitutions)?;
                self.rewrite_expression(else_expression, substitutions)?;
            }
            Expression::Assignment { target, value, .. } => {
                self.rewrite_expression(target, substitutions)?;
                self.rewrite_expression(value, substitutions)?;
            }
            Expression::Call {
                callee, arguments, ..
            } => {
                self.rewrite_expression(callee, substitutions)?;
                for value in arguments {
                    self.rewrite_expression(value, substitutions)?;
                }
            }
            Expression::ListLiteral { elements, span } => {
                for element in elements.iter_mut() {
                    self.rewrite_expression(element, substitutions)?;
                }
                let element_type = infer_literal_element_type(elements, *span);
                self.enqueue("List", &[element_type], true);
            }
            Expression::MapLiteral {
                entries,
                key_type,
                value_type,
                span,
            } => {
                for (key, value) in entries.iter_mut() {
                    self.rewrite_expression(key, substitutions)?;
                    self.rewrite_expression(value, substitutions)?;
                }
                if let Some(key_type) = key_type {
                    self.rewrite_type(key_type, substitutions)?;
                }
                if let Some(value_type) = value_type {
                    self.rewrite_type(value_type, substitutions)?;
                }
                let keys = entries
                    .iter()
                    .map(|(key, _)| key.clone())
                    .collect::<Vec<_>>();
                let values = entries
                    .iter()
                    .map(|(_, value)| value.clone())
                    .collect::<Vec<_>>();
                let inferred_key = key_type
                    .clone()
                    .unwrap_or_else(|| infer_literal_element_type(&keys, *span));
                let inferred_value = value_type
                    .clone()
                    .unwrap_or_else(|| infer_literal_element_type(&values, *span));
                self.enqueue("Map", &[inferred_key, inferred_value], true);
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

    fn enqueue(&mut self, name: &str, arguments: &[TypeRef], is_class: bool) -> String {
        let key = specialization_key(name, arguments);
        let concrete = self
            .concrete_names
            .entry(key.clone())
            .or_insert_with(|| mangle(name, arguments))
            .clone();
        if self.queued.insert(key) {
            self.pending
                .push_back((name.to_owned(), arguments.to_vec(), is_class));
        }
        concrete
    }
}

fn is_prelude_generic(name: &str) -> bool {
    matches!(
        name,
        "List" | "Set" | "Map" | "Iterable" | "Iterator" | "Collection" | "Future" | "Stream"
    )
}

fn synthetic_prelude_class(
    name: &str,
    concrete: &str,
    arguments: &[TypeRef],
    span: candle_source::Span,
) -> Result<ClassDeclaration, MonomorphizeError> {
    let expected = if name == "Map" { 2 } else { 1 };
    if arguments.len() != expected {
        return Err(err(format!(
            "generic `{name}` expects {expected} type argument(s), but {} were provided",
            arguments.len()
        )));
    }
    Ok(ClassDeclaration {
        name: Name {
            text: concrete.to_owned(),
            span,
        },
        type_parameters: vec![],
        is_final: true,
        superclass: None,
        interfaces: vec![],
        fields: vec![],
        constructors: vec![ConstructorDeclaration {
            visibility: Visibility::Public,
            name: None,
            parameters: vec![],
            super_arguments: None,
            body: Block {
                statements: vec![],
                span,
            },
            span,
        }],
        methods: vec![],
        span,
    })
}

fn infer_literal_element_type(elements: &[Expression], span: candle_source::Span) -> TypeRef {
    let name = if elements.is_empty() {
        "Object"
    } else {
        let mut current: Option<&str> = None;
        let mut mixed = false;
        for element in elements {
            let next = match element {
                Expression::Integer { .. } => "int",
                Expression::Float { .. } => "double",
                Expression::Bool { .. } => "bool",
                Expression::Character { .. } => "char",
                Expression::String { .. } => "String",
                _ => "Object",
            };
            current = match current {
                None => Some(next),
                Some(previous) if previous == next => Some(previous),
                Some("int") if next == "double" => Some("double"),
                Some("double") if next == "int" => Some("double"),
                Some(_) => {
                    mixed = true;
                    Some("Object")
                }
            };
        }
        if mixed {
            "Object"
        } else {
            current.unwrap_or("Object")
        }
    };
    TypeRef {
        name: Name {
            text: name.into(),
            span,
        },
        arguments: vec![],
        nullable: false,
        span,
    }
}

fn substitutions(parameters: &[Name], arguments: &[TypeRef]) -> HashMap<String, TypeRef> {
    parameters
        .iter()
        .zip(arguments)
        .map(|(p, a)| (p.text.clone(), a.clone()))
        .collect()
}
fn check_arity(
    name: &str,
    parameters: &[Name],
    arguments: &[TypeRef],
) -> Result<(), MonomorphizeError> {
    if parameters.len() == arguments.len() {
        Ok(())
    } else {
        Err(err(format!(
            "generic `{name}` expects {} type argument(s), but {} were provided",
            parameters.len(),
            arguments.len()
        )))
    }
}
fn specialization_key(name: &str, arguments: &[TypeRef]) -> String {
    format!(
        "{name}<{}>",
        arguments.iter().map(type_key).collect::<Vec<_>>().join(",")
    )
}
fn type_key(ty: &TypeRef) -> String {
    format!(
        "{}{}{}",
        ty.name.text,
        if ty.arguments.is_empty() {
            String::new()
        } else {
            format!(
                "<{}>",
                ty.arguments
                    .iter()
                    .map(type_key)
                    .collect::<Vec<_>>()
                    .join(",")
            )
        },
        if ty.nullable { "?" } else { "" }
    )
}
fn mangle(name: &str, arguments: &[TypeRef]) -> String {
    format!(
        "{}__{}",
        name,
        arguments
            .iter()
            .map(|v| type_key(v).replace('<', "__").replace(['>', ',', '?'], "_"))
            .collect::<Vec<_>>()
            .join("__")
    )
}
fn err(message: impl Into<String>) -> MonomorphizeError {
    MonomorphizeError {
        message: message.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use candle_lexer::lex;
    use candle_parser::parse;
    use candle_source::FileId;

    fn parse_unit(source: &str) -> CompilationUnit {
        let lexed = lex(FileId(0), source);
        assert!(lexed.diagnostics.is_empty(), "{:?}", lexed.diagnostics);
        let parsed = parse(source, &lexed.tokens);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        parsed.unit.unwrap()
    }

    #[test]
    fn specializes_generic_class_and_function() {
        let source = r#"
class Box<T> { T value; Box(this.value); T get() { return this.value; } }
T identity<T>(T value) { return value; }
int main() {
    Box<int> box = Box<int>(42);
    print(box.get());
    return identity<int>(0);
}
"#;
        let unit = monomorphize(&parse_unit(source)).unwrap();
        let names: Vec<_> = unit
            .declarations
            .iter()
            .map(|value| match value {
                Declaration::Class(value) => value.name.text.as_str(),
                Declaration::Function(value) => value.name.text.as_str(),
                Declaration::TypeAlias(value) => value.name.text.as_str(),
                Declaration::Extension(_) => "<extension>",
            })
            .collect();
        assert!(names.contains(&"Box__int"));
        assert!(names.contains(&"identity__int"));
        assert!(!names.contains(&"Box"));
        assert!(!names.contains(&"identity"));
    }

    #[test]
    fn monomorphization_is_idempotent_for_prelude_list_literals() {
        let source = r#"
int main() {
    List<Object> values = [1, true, "hello"];
    alias numbers = [1, 2, 3];
    return 0;
}
"#;
        let first = monomorphize(&parse_unit(source)).unwrap();
        let second = monomorphize(&first).unwrap();
        let mut names = HashSet::new();
        for declaration in &second.declarations {
            let name = match declaration {
                Declaration::Class(value) => Some(value.name.text.as_str()),
                Declaration::Function(value) => Some(value.name.text.as_str()),
                _ => None,
            };
            if let Some(name) = name {
                assert!(names.insert(name), "duplicate declaration `{name}`");
            }
        }
        assert!(names.contains("List__Object"));
        assert!(names.contains("List__int"));
        assert!(names.contains("Iterator__Object"));
        assert!(names.contains("Iterator__int"));
    }

    #[test]
    fn specializes_nested_type_arguments() {
        let source = r#"
class Box<T> { T value; Box(this.value); }
int main() {
    Box<int> inner = Box<int>(1);
    Box<Box<int>> outer = Box<Box<int>>(inner);
    return 0;
}
"#;
        let unit = monomorphize(&parse_unit(source)).unwrap();
        let class_names: Vec<_> = unit
            .declarations
            .iter()
            .filter_map(|value| match value {
                Declaration::Class(value) => Some(value.name.text.as_str()),
                _ => None,
            })
            .collect();
        assert!(class_names.contains(&"Box__int"));
        eprintln!("class_names={class_names:?}");
        assert!(
            class_names
                .iter()
                .any(|name| name.starts_with("Box__Box__int"))
        );
    }
}
