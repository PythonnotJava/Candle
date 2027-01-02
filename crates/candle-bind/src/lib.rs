//! Normalizes Candle calls to positional argument order.
//!
//! This pass runs after generic monomorphization and before semantic checking.
//! It validates named/default/required arguments and materializes omitted
//! default expressions at each call site, so the interpreter and CIR only see
//! ordinary positional calls.

use std::collections::HashMap;

use candle_ast::*;

mod documentation;
pub use documentation::{DocScope, resolve_documentation};
pub use documentation::{Part as DocPart, section as doc_section};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindError {
    pub message: String,
    pub span: Option<candle_source::Span>,
}

impl BindError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            span: None,
        }
    }
}

pub fn bind_calls(unit: &CompilationUnit) -> Result<CompilationUnit, BindError> {
    let mut unit = unit.clone();
    let mut signatures = collect_signatures(&unit, None);
    for declaration in &mut unit.declarations {
        rewrite_declaration(declaration, &mut signatures)?;
    }
    Ok(unit)
}

// Share the immutable signatures across classes. Keep lexical shadowing
// separate from owner lookup, so fn-typed parameters do not accidentally
// receive the default/named arguments of a same-named global function.
struct Signatures {
    table: HashMap<String, Vec<Parameter>>,
    methods: HashMap<String, Vec<String>>,
    owner: Option<String>,
    locals: Vec<(Name, Option<String>)>,
    docs: Option<Box<documentation::DocIndex>>,
    returns: HashMap<String, String>,
    field_types: HashMap<String, String>,
    callables: HashMap<String, String>,
}

impl Signatures {
    fn method(&self, name: &str) -> Option<&Vec<Parameter>> {
        self.table.get(&format!("{}::{name}", self.owner.as_ref()?))
    }

    // A package method such as player.seek(seconds) must be bound using
    // its declaration, without the built-in File defaults.
    fn file_member(&self, callee: &Expression, name: &str) -> bool {
        let Expression::Member { object, member, .. } = callee else { return false };
        member.text == name && self.receiver(object).is_none_or(|owner| {
            owner == "File" || !self.table.contains_key(&format!("{owner}::{name}"))
        })
    }

    fn direct(&self, name: &str) -> Option<&Vec<Parameter>> {
        if self.locals.iter().rev().any(|(local, _)| local.text == name) {
            return None;
        }
        self.method(name).or_else(|| self.table.get(name))
    }

    fn shadow(&mut self, name: &Name, ty: Option<&TypeRef>) {
        self.locals
            .push((name.clone(), ty.map(|ty| ty.name.text.clone())));
    }

    fn bind_local(&mut self, var: &VariableDeclaration) {
        // Constructors and typed calls identify the receiver of subsequent
        // named/default arguments even in a unit with no __call__ methods.
        let ty = match &var.ty {
            Some(ty) => Some(ty.name.text.clone()),
            None => var.initializer.as_ref().and_then(|e| self.receiver(e)),
        };
        self.locals.push((var.name.clone(), ty));
    }

    fn callable(&self, value: &Expression) -> Option<&Vec<Parameter>> {
        if self.callables.is_empty() {
            return None;
        }
        // A class name by itself is a constructor, never a callable instance.
        match value {
            Expression::Name(n)
                if n.text != "this" && !self.locals.iter().any(|(name, _)| name.text == n.text) =>
            {
                return None;
            }
            Expression::Group { expression, .. } => return self.callable(expression),
            _ => {}
        }
        self.table.get(self.callables.get(&self.receiver(value)?)?)
    }

    // Resolve explicit local/parameter types and the return type of a known
    // call before considering unrelated methods with the same spelling.
    fn receiver(&self, value: &Expression) -> Option<String> {
        match value {
            Expression::Name(name) if name.text == "this" => self.owner.clone(),
            Expression::Name(name) => {
                if let Some((_, ty)) = self.locals.iter().rev().find(|(n, _)| n.text == name.text) {
                    return ty.clone();
                }
                Some(name.text.clone())
            }
            Expression::Group { expression, .. } => self.receiver(expression),
            Expression::Member { object, member, .. } => self
                .field_types
                .get(&format!("{}::{}", self.receiver(object)?, member.text))
                .cloned(),
            Expression::CellGet { value_type, .. } => Some(value_type.name.text.clone()),
            Expression::ClosureCapture { ty, .. } | Expression::ClosureSelf { ty, .. } => {
                Some(ty.name.text.clone())
            }
            Expression::Call { callee, .. } => {
                let callee = match callee.as_ref() {
                    Expression::TypeApply { callee, .. } => callee.as_ref(),
                    other => other,
                };
                let key = match callee {
                    Expression::Name(name) => name.text.clone(),
                    Expression::Member { object, member, .. } => {
                        format!("{}::{}", self.receiver(object)?, member.text)
                    }
                    _ => return None,
                };
                self.returns.get(&key).cloned()
            }
            _ => None,
        }
    }
}

fn collect_signatures(
    unit: &CompilationUnit,
    docs: Option<Box<documentation::DocIndex>>,
) -> Signatures {
    let mut result = HashMap::new();
    let mut returns = HashMap::new();
    let mut field_types = HashMap::new();
    let mut callables = HashMap::new();
    let mut parents = HashMap::new();
    for declaration in &unit.declarations {
        match declaration {
            Declaration::Function(function) => {
                returns.insert(
                    function.name.text.clone(),
                    function.return_type.name.text.clone(),
                );
                if docs.is_none() {
                    result.insert(function.name.text.clone(), function.parameters.clone());
                }
            }
            Declaration::Class(class) => {
                returns.insert(class.name.text.clone(), class.name.text.clone());
                if let Some(parent) = &class.superclass {
                    parents.insert(&class.name.text, &parent.name.text);
                }
                for field in &class.fields {
                    field_types.insert(
                        format!("{}::{}", class.name.text, field.name.text),
                        field.ty.name.text.clone(),
                    );
                }
                for method in &class.methods {
                    let key = format!("{}::{}", class.name.text, method.function.name.text);
                    // Documentation lookup needs receiver types but never
                    // clones default expressions or binds call arguments.
                    if docs.is_some() {
                        returns.insert(key, method.function.return_type.name.text.clone());
                        continue;
                    }
                    if method.function.name.text == "__call__"
                        && method.annotations.iter().any(|a| a.name.text == "operator")
                    {
                        callables.insert(class.name.text.clone(), key.clone());
                    }
                    returns.insert(key.clone(), method.function.return_type.name.text.clone());
                    result.insert(key, method.function.parameters.clone());
                }
                // Constructor calls are ordinary `Name(...)` calls, so the class
                // name has to resolve to a parameter list for named arguments and
                // default values to be bound (`C(1, b: 5)`).
                if docs.is_none() && class.constructors.len() == 1 {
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
    let mut methods: HashMap<String, Vec<String>> = HashMap::new();
    for key in result.keys() {
        if let Some((_, method)) = key.rsplit_once("::") {
            methods.entry(method.into()).or_default().push(key.clone());
        }
    }
    // A reflect target is already specialized (e.g. List__Item). Register
    // extensions only for this exact receiver, after building the fallback
    // index. Otherwise an unrelated object's method can acquire defaults from
    // a reflect declaration with the same name. Real members take precedence.
    for declaration in &unit.declarations {
        let Declaration::Extension(extension) = declaration else { continue };
        let owner = &extension.target.name.text;
        for field in &extension.fields {
            field_types
                .entry(format!("{owner}::{}", field.name.text))
                .or_insert_with(|| field.ty.name.text.clone());
        }
        for method in &extension.methods {
            let func = &method.function;
            let key = format!("{owner}::{}", func.name.text);
            returns.entry(key.clone()).or_insert_with(|| func.return_type.name.text.clone());
            if docs.is_none() {
                result.entry(key).or_insert_with(|| func.parameters.clone());
            }
        }
    }
    if !callables.is_empty() {
        // Stop at the first declaration, including an unannotated override.
        for &class in parents.keys() {
            let mut owner = class;
            for _ in 0..=parents.len() {
                if let Some(key) = callables.get(owner) {
                    callables.insert(class.clone(), key.clone());
                    break;
                }
                if result.contains_key(&format!("{owner}::__call__")) {
                    break;
                }
                let Some(parent) = parents.get(owner) else {
                    break;
                };
                owner = parent;
            }
        }
    }
    Signatures {
        table: result,
        methods,
        returns,
        field_types,
        callables,
        owner: None,
        locals: Vec::new(),
        docs,
    }
}

fn rewrite_declaration(
    declaration: &mut Declaration,
    signatures: &mut Signatures,
) -> Result<(), BindError> {
    match declaration {
        Declaration::Function(function) => rewrite_function(function, signatures),
        Declaration::Class(class) => {
            signatures.owner = Some(class.name.text.clone());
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
                let mark = signatures.locals.len();
                for param in &constructor.parameters {
                    let name = match param {
                        ConstructorParameter::Value(value) => &value.name,
                        ConstructorParameter::Field { name, .. } => name,
                    };
                    let ty = match param {
                        ConstructorParameter::Value(value) => Some(&value.ty),
                        ConstructorParameter::Field { name, .. } => class
                            .fields
                            .iter()
                            .find(|field| field.name.text == name.text)
                            .map(|field| &field.ty),
                    };
                    signatures.shadow(name, ty);
                }
                if let Some(args) = &mut constructor.super_arguments {
                    for arg in args {
                        rewrite_expression(arg, signatures)?;
                    }
                }
                rewrite_block(&mut constructor.body, signatures)?;
                signatures.locals.truncate(mark);
            }
            for method in &mut class.methods {
                rewrite_function(&mut method.function, signatures)?;
            }
            signatures.owner = None;
            Ok(())
        }
        Declaration::Extension(extension) => {
            signatures.owner = Some(extension.target.name.text.clone());
            for field in &mut extension.fields {
                if let Some(value) = &mut field.initializer {
                    rewrite_expression(value, signatures)?;
                }
            }
            for method in &mut extension.methods {
                rewrite_function(&mut method.function, signatures)?;
            }
            signatures.owner = None;
            Ok(())
        }
        Declaration::TypeAlias(_) => Ok(()),
    }
}

fn rewrite_function(
    function: &mut FunctionDeclaration,
    signatures: &mut Signatures,
) -> Result<(), BindError> {
    for parameter in &mut function.parameters {
        if let Some(value) = &mut parameter.default_value {
            rewrite_expression(value, signatures)?;
        }
    }
    let mark = signatures.locals.len();
    for param in &function.parameters {
        signatures.shadow(&param.name, Some(&param.ty));
    }
    rewrite_block(&mut function.body, signatures)?;
    signatures.locals.truncate(mark);
    Ok(())
}

fn rewrite_block(block: &mut Block, signatures: &mut Signatures) -> Result<(), BindError> {
    let mark = signatures.locals.len();
    for statement in &mut block.statements {
        rewrite_statement(statement, signatures)?;
        if let Statement::Variable(var) = statement {
            signatures.bind_local(var);
        }
    }
    signatures.locals.truncate(mark);
    Ok(())
}

fn rewrite_statement(
    statement: &mut Statement,
    signatures: &mut Signatures,
) -> Result<(), BindError> {
    match statement {
        Statement::Block(value) => rewrite_block(value, signatures)?,
        Statement::Variable(value) => {
            if let (Some(docs), Some(Expression::Lambda { parameters, .. })) =
                (&mut signatures.docs, &value.initializer)
            {
                docs.record_parameters(value.name.span, parameters.iter().map(|p| &p.name));
            }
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
            let mark = signatures.locals.len();
            if let Some(initializer) = &mut value.initializer {
                rewrite_statement(initializer, signatures)?;
                if let Statement::Variable(var) = initializer.as_ref() {
                    signatures.bind_local(var);
                }
            }
            if let Some(condition) = &mut value.condition {
                rewrite_expression(condition, signatures)?;
            }
            if let Some(increment) = &mut value.increment {
                rewrite_expression(increment, signatures)?;
            }
            rewrite_block(&mut value.body, signatures)?;
            signatures.locals.truncate(mark);
        }
        Statement::ForEach(value) => {
            rewrite_expression(&mut value.iterable, signatures)?;
            let mark = signatures.locals.len();
            signatures.shadow(&value.variable, Some(&value.variable_type));
            rewrite_block(&mut value.body, signatures)?;
            signatures.locals.truncate(mark);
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
                let mark = signatures.locals.len();
                signatures.shadow(&clause.name, clause.exception_type.as_ref());
                rewrite_block(&mut clause.body, signatures)?;
                signatures.locals.truncate(mark);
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
    signatures: &mut Signatures,
) -> Result<(), BindError> {
    if let Some(docs) = &signatures.docs {
        let value = docs.query(expression, signatures).map_err(|mut error| {
            error.span = Some(expression.span());
            error
        })?;
        if let Some(value) = value {
            *expression = Expression::String { value, span: expression.span() };
            return Ok(());
        }
    }
    match expression {
        Expression::Call {
            callee, arguments, ..
        } => {
            rewrite_expression(callee, signatures)?;
            for argument in arguments.iter_mut() {
                rewrite_expression(argument, signatures)?;
            }
            // Defaults and argument reordering only happen in the later pass,
            // after generic specialization and lambda lifting.
            if signatures.docs.is_some() {
                return Ok(());
            }
            let key = match callee.as_ref() {
                Expression::Name(name) => Some(name.text.clone()),
                Expression::Member { .. } => None,
                _ => None,
            };
            if key.as_deref() == Some("File") {
                *arguments = bind_file_arguments(arguments, callee.span())?;
            } else if signatures.file_member(callee, "seek")
                && arguments.len() == 1
            {
                arguments.push(builtin_member("SeekOrigin", "start", callee.span()));
            } else if signatures.file_member(callee, "readBytes")
                && arguments.is_empty()
            {
                arguments.push(Expression::Integer {
                    value: -1,
                    span: callee.span(),
                });
            } else if let Some(parameters) = key.as_ref().and_then(|key| signatures.direct(key)) {
                *arguments = bind_arguments(key.as_ref().unwrap(), parameters, arguments)?;
            } else if let Some(parameters) = signatures.callable(callee) {
                *arguments = bind_arguments("__call__", parameters, arguments)?;
            } else if key.as_deref() == Some("Duration") {
                // The built-in constructor has no source declaration in the prelude.
                // Its native and interpreter implementations take six positional ints.
                let span = callee.span();
                let parameters = ["days", "hours", "minutes", "seconds", "milliseconds", "microseconds"]
                    .map(|name| Parameter {
                        ty: TypeRef {
                            name: Name { text: "int".into(), span },
                            arguments: vec![],
                            nullable: false,
                            span,
                        },
                        name: Name { text: name.into(), span },
                        named: false,
                        required: false,
                        default_value: Some(Expression::Integer { value: 0, span }),
                        span,
                    });
                *arguments = bind_arguments("Duration", &parameters, arguments)?;
            } else if let Expression::Member { object, member, .. } = callee.as_ref() {
                // The standard streams have intrinsic signatures. A method
                // with the same name on an unrelated user class must never
                // introduce extra arguments (e.g. a prompt for stdin.readLine).
                let owner = signatures.receiver(object);
                let resolved = match owner.as_deref() {
                    Some("stdin" | "stdout" | "stderr") => None,
                    _ => owner
                        .and_then(|owner| {
                            signatures.table.get(&format!("{}::{}", owner, member.text))
                        })
                        .or_else(|| method_signature(signatures, &member.text, arguments)),
                };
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
            parameters, body, local_name, local_type, ..
        } => {
            let mark = signatures.locals.len();
            if signatures.docs.is_some() {
                if let Some(name) = local_name {
                    signatures.shadow(name, local_type.as_ref());
                }
            }
            for parameter in parameters {
                if let Some(value) = &mut parameter.default_value {
                    rewrite_expression(value, signatures)?;
                }
                signatures.shadow(&parameter.name, Some(&parameter.ty));
            }
            rewrite_block(body, signatures)?;
            signatures.locals.truncate(mark);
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
    signatures: &'a Signatures,
    name: &str,
    arguments: &[Expression],
) -> Option<&'a Vec<Parameter>> {
    let candidates = signatures.methods.get(name)?;
    let named: Vec<&str> = arguments
        .iter()
        .filter_map(|argument| match argument {
            Expression::NamedArgument { name, .. } => Some(name.text.as_str()),
            _ => None,
        })
        .collect();
    let positional = arguments.len() - named.len();
    let mut found: Option<&Vec<Parameter>> = None;
    for key in candidates {
        let parameters = &signatures.table[key];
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
    fn callback_shadows_global_signature_only_in_its_scope() {
        let mut signatures = Signatures {
            table: HashMap::from([("combine".to_owned(), vec![])]),
            methods: HashMap::new(),
            returns: HashMap::new(),
            field_types: HashMap::new(),
            callables: HashMap::new(),
            owner: None,
            locals: Vec::new(),
            docs: None,
        };
        assert!(signatures.direct("combine").is_some());
        let outer = signatures.locals.len();
        signatures.shadow(&name("combine"), None);
        assert!(signatures.direct("combine").is_none());
        signatures.locals.truncate(outer);
        assert!(signatures.direct("combine").is_some());
    }

    #[test]
    fn captured_user_methods_keep_their_own_arity() {
        for (method, arity) in [("seek", 1), ("readBytes", 0)] {
            let key = format!("Player::{method}");
            let mut signatures = Signatures {
                table: HashMap::from([(key.clone(), vec![parameter("time", false, false, None); arity])]),
                methods: HashMap::from([(method.to_owned(), vec![key])]),
                returns: HashMap::new(),
                field_types: HashMap::new(),
                callables: HashMap::new(),
                owner: None,
                locals: Vec::new(),
                docs: None,
            };
            for owner in ["Player", "File"] {
                let mut call = Expression::Call {
                    callee: Box::new(Expression::Member {
                        object: Box::new(Expression::ClosureCapture {
                            index: 0,
                            ty: TypeRef { name: name(owner), arguments: vec![], nullable: false, span: span() },
                            span: span(),
                        }),
                        member: name(method),
                        span: span(),
                    }),
                    arguments: vec![int(0); arity],
                    span: span(),
                };
                rewrite_expression(&mut call, &mut signatures).unwrap();
                let expected = arity + usize::from(owner == "File");
                assert!(matches!(call, Expression::Call { arguments, .. } if arguments.len() == expected));
            }
        }
    }

    #[test]
    fn stream_methods_do_not_inherit_user_defaults() {
        let key = "Reader::readLine".to_owned();
        let mut signatures = Signatures {
            table: HashMap::from([(key.clone(), vec![parameter("prompt", true, false, Some(int(1)))])]),
            methods: HashMap::from([("readLine".to_owned(), vec![key])]),
            returns: HashMap::new(),
            field_types: HashMap::new(),
            callables: HashMap::new(),
            owner: None,
            locals: Vec::new(),
            docs: None,
        };
        let mut call = Expression::Call {
            callee: Box::new(Expression::Member {
                object: Box::new(Expression::Name(name("stdin"))),
                member: name("readLine"),
                span: span(),
            }),
            arguments: vec![],
            span: span(),
        };
        rewrite_expression(&mut call, &mut signatures).unwrap();
        assert!(matches!(call, Expression::Call { arguments, .. } if arguments.is_empty()));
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
