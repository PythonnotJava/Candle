use candle_ast::*;
use candle_source::Span;

pub fn format(unit: &CompilationUnit, source: &str) -> Result<String, String> {
    let mut dumper = Dumper {
        source,
        output: String::new(),
    };
    dumper.node(0, 0, unit.span, "")?;
    for import in &unit.imports {
        dumper.import(import, 1)?;
    }
    for declaration in &unit.declarations {
        dumper.declaration(declaration, 1)?;
    }
    if let Some(export) = &unit.exports {
        dumper.export(export, 1)?;
    }
    Ok(dumper.output)
}

struct Dumper<'a> {
    source: &'a str,
    output: String,
}

impl Dumper<'_> {
    fn node(&mut self, depth: usize, kind: u8, span: Span, text: &str) -> Result<(), String> {
        use std::fmt::Write;
        writeln!(
            self.output,
            "A|{depth}|{kind}|{}|{}|{}",
            span.start,
            span.end,
            escape(text)
        )
        .map_err(|error| error.to_string())
    }

    fn source_text(&self, span: Span) -> Result<&str, String> {
        self.source
            .get(span.start as usize..span.end as usize)
            .ok_or_else(|| format!("invalid AST span {}..{}", span.start, span.end))
    }

    fn import(&mut self, import: &ImportDeclaration, depth: usize) -> Result<(), String> {
        let path = import
            .path
            .iter()
            .map(|part| part.text.as_str())
            .collect::<Vec<_>>()
            .join(".");
        let selection = match &import.selection {
            ImportSelection::All => "all",
            ImportSelection::Only(_) => "only",
            ImportSelection::Except(_) => "except",
        };
        self.node(depth, 55, import.span, &format!("{path}:{selection}"))?;
        if let Some(alias) = &import.alias {
            self.node(depth + 1, 8, alias.span, &alias.text)?;
        }
        let names = match &import.selection {
            ImportSelection::All => return Ok(()),
            ImportSelection::Only(names) | ImportSelection::Except(names) => names,
        };
        for name in names {
            self.node(depth + 1, 8, name.span, &name.text)?;
        }
        Ok(())
    }

    fn export(&mut self, export: &ExportDeclaration, depth: usize) -> Result<(), String> {
        let (selection, names) = match &export.selection {
            ExportSelection::All => ("all", None),
            ExportSelection::Only(names) => ("only", Some(names)),
            ExportSelection::Except(names) => ("except", Some(names)),
        };
        self.node(depth, 56, export.span, selection)?;
        if let Some(names) = names {
            for name in names {
                self.node(depth + 1, 8, name.span, &name.text)?;
            }
        }
        Ok(())
    }

    fn declaration(&mut self, declaration: &Declaration, depth: usize) -> Result<(), String> {
        match declaration {
            Declaration::Function(function) => self.function(function, depth),
            Declaration::Class(class) => self.class(class, depth),
            Declaration::TypeAlias(alias) => {
                self.node(depth, 57, alias.span, &alias.name.text)?;
                self.type_ref(&alias.target, depth + 1)
            }
            Declaration::Extension(extension) => {
                self.node(depth, 58, extension.span, "reflect")?;
                self.type_ref(&extension.target, depth + 1)?;
                for field in &extension.fields {
                    self.field(field, depth + 1)?;
                }
                for method in &extension.methods {
                    self.method(method, depth + 1)?;
                }
                Ok(())
            }
        }
    }

    fn function(&mut self, function: &FunctionDeclaration, depth: usize) -> Result<(), String> {
        let function_text = match function.mode {
            FunctionMode::Sync => function.name.text.clone(),
            FunctionMode::Async => format!("{}:async", function.name.text),
            FunctionMode::SyncGenerator => format!("{}:sync*", function.name.text),
            FunctionMode::AsyncGenerator => format!("{}:async*", function.name.text),
        };
        self.node(depth, 1, function.span, &function_text)?;
        self.type_ref(&function.return_type, depth + 1)?;
        for type_parameter in &function.type_parameters {
            self.node(depth + 1, 38, type_parameter.span, &type_parameter.text)?;
        }
        for parameter in &function.parameters {
            self.parameter(parameter, depth + 1)?;
        }
        self.block(&function.body, depth + 1)
    }

    fn class(&mut self, class: &ClassDeclaration, depth: usize) -> Result<(), String> {
        let before = &self.source[..class.span.start as usize];
        let is_interface = before.trim_end().ends_with("ellipsis");
        let text = if is_interface {
            format!("ellipsis:{}", class.name.text)
        } else if class.is_final {
            format!("final:{}", class.name.text)
        } else {
            class.name.text.clone()
        };
        self.node(depth, 40, class.span, &text)?;
        for parameter in &class.type_parameters {
            self.node(depth + 1, 38, parameter.span, &parameter.text)?;
        }
        if let Some(superclass) = &class.superclass {
            self.type_ref(superclass, depth + 1)?;
        }
        for interface in &class.interfaces {
            self.type_ref(interface, depth + 1)?;
        }
        for field in &class.fields {
            self.field(field, depth + 1)?;
        }
        for constructor in &class.constructors {
            self.constructor(constructor, depth + 1)?;
        }
        for method in &class.methods {
            self.method(method, depth + 1)?;
        }
        Ok(())
    }

    fn annotation(&mut self, annotation: &Annotation, depth: usize) -> Result<(), String> {
        self.node(depth, 39, annotation.span, &annotation.name.text)?;
        for argument in &annotation.arguments {
            self.expression(argument, depth + 1)?;
        }
        Ok(())
    }

    fn field(&mut self, field: &FieldDeclaration, depth: usize) -> Result<(), String> {
        let visibility = if field.visibility == Visibility::Private {
            "private"
        } else {
            "public"
        };
        let binding = match field.binding {
            BindingKind::Mutable => "mutable",
            BindingKind::Inferred => "alias",
            BindingKind::Final => "final",
            BindingKind::Const => "const",
        };
        let text = format!(
            "{}:{}:{}:{}:{}",
            visibility,
            if field.is_static {
                "static"
            } else {
                "instance"
            },
            binding,
            if field.is_getter { "getter" } else { "field" },
            field.name.text
        );
        self.node(depth, 41, field.span, &text)?;
        for annotation in &field.annotations {
            self.annotation(annotation, depth + 1)?;
        }
        self.type_ref(&field.ty, depth + 1)?;
        if let Some(initializer) = &field.initializer {
            self.expression(initializer, depth + 1)?;
        }
        Ok(())
    }

    fn constructor(
        &mut self,
        constructor: &ConstructorDeclaration,
        depth: usize,
    ) -> Result<(), String> {
        let visibility = if constructor.visibility == Visibility::Private {
            "private"
        } else {
            "public"
        };
        let name = constructor
            .name
            .as_ref()
            .map(|v| v.text.as_str())
            .unwrap_or("");
        self.node(depth, 42, constructor.span, &format!("{visibility}:{name}"))?;
        for parameter in &constructor.parameters {
            match parameter {
                ConstructorParameter::Value(value) => self.parameter(value, depth + 1)?,
                ConstructorParameter::Field { name, span } => {
                    self.node(depth + 1, 43, *span, &name.text)?
                }
            }
        }
        if let Some(arguments) = &constructor.super_arguments {
            for argument in arguments {
                self.expression(argument, depth + 1)?;
            }
        }
        self.block(&constructor.body, depth + 1)
    }

    fn method(&mut self, method: &MethodDeclaration, depth: usize) -> Result<(), String> {
        let visibility = if method.visibility == Visibility::Private {
            "private"
        } else {
            "public"
        };
        let text = format!(
            "{}:{}",
            visibility,
            if method.is_static {
                "static"
            } else {
                "instance"
            }
        );
        self.node(depth, 44, method.function.span, &text)?;
        for annotation in &method.annotations {
            self.annotation(annotation, depth + 1)?;
        }
        self.function(&method.function, depth + 1)
    }

    fn type_ref(&mut self, ty: &TypeRef, depth: usize) -> Result<(), String> {
        let text = if ty.nullable {
            format!("{}?", ty.name.text)
        } else {
            ty.name.text.clone()
        };
        self.node(depth, 3, ty.span, &text)?;
        for argument in &ty.arguments {
            self.type_ref(argument, depth + 1)?;
        }
        Ok(())
    }

    fn parameter(&mut self, parameter: &Parameter, depth: usize) -> Result<(), String> {
        let text = if parameter.required {
            format!("required:{}", parameter.name.text)
        } else if parameter.named {
            format!("named:{}", parameter.name.text)
        } else {
            parameter.name.text.clone()
        };
        self.node(depth, 2, parameter.span, &text)?;
        self.type_ref(&parameter.ty, depth + 1)?;
        if let Some(default_value) = &parameter.default_value {
            self.expression(default_value, depth + 1)?;
        }
        Ok(())
    }

    fn block(&mut self, block: &Block, depth: usize) -> Result<(), String> {
        self.node(depth, 4, block.span, "")?;
        for statement in &block.statements {
            self.statement(statement, depth + 1)?;
        }
        Ok(())
    }

    fn statement(&mut self, statement: &Statement, depth: usize) -> Result<(), String> {
        match statement {
            Statement::Block(block) => self.block(block, depth),
            Statement::Variable(variable) => {
                let binding = match variable.binding {
                    BindingKind::Mutable => "mutable",
                    BindingKind::Inferred => "alias",
                    BindingKind::Final => "final",
                    BindingKind::Const => "const",
                };
                self.node(depth, 5, variable.span, binding)?;
                if let Some(ty) = &variable.ty {
                    self.type_ref(ty, depth + 1)?;
                }
                self.node(depth + 1, 8, variable.name.span, &variable.name.text)?;
                if let Some(initializer) = &variable.initializer {
                    self.expression(initializer, depth + 1)?;
                }
                Ok(())
            }
            Statement::Expression(statement) => {
                self.node(depth, 6, statement.span, "")?;
                self.expression(&statement.expression, depth + 1)
            }
            Statement::Return(statement) => {
                self.node(depth, 7, statement.span, "")?;
                if let Some(value) = &statement.value {
                    self.expression(value, depth + 1)?;
                }
                Ok(())
            }
            Statement::If(statement) => {
                self.node(depth, 19, statement.span, "")?;
                self.expression(&statement.condition, depth + 1)?;
                self.block(&statement.then_branch, depth + 1)?;
                if let Some(else_branch) = &statement.else_branch {
                    self.statement(else_branch, depth + 1)?;
                }
                Ok(())
            }
            Statement::Break(span) => self.node(depth, 24, *span, ""),
            Statement::Continue(span) => self.node(depth, 61, *span, ""),
            Statement::For(statement) => {
                self.node(depth, 25, statement.span, "")?;
                if let Some(initializer) = &statement.initializer {
                    self.statement(initializer, depth + 1)?;
                }
                if let Some(condition) = &statement.condition {
                    self.expression(condition, depth + 1)?;
                }
                if let Some(increment) = &statement.increment {
                    self.expression(increment, depth + 1)?;
                }
                self.block(&statement.body, depth + 1)
            }
            Statement::ParallelFor(statement) => {
                self.node(depth, 54, statement.span, "")?;
                if let Some(initializer) = &statement.initializer {
                    self.statement(initializer, depth + 1)?;
                }
                if let Some(condition) = &statement.condition {
                    self.expression(condition, depth + 1)?;
                }
                if let Some(increment) = &statement.increment {
                    self.expression(increment, depth + 1)?;
                }
                self.block(&statement.body, depth + 1)
            }
            Statement::Parallel(statement) => {
                self.node(depth, 51, statement.span, "")?;
                for section in &statement.sections {
                    self.node(
                        depth + 1,
                        52,
                        section.span,
                        if section.implicit {
                            "implicit"
                        } else {
                            "section"
                        },
                    )?;
                    for delay in &section.delays {
                        self.node(depth + 2, 8, delay.span, &delay.text)?;
                    }
                    self.block(&section.body, depth + 2)?;
                }
                Ok(())
            }
            Statement::Signal(statement) => {
                self.node(depth, 53, statement.span, &statement.name.text)?;
                self.block(&statement.body, depth + 1)
            }
            Statement::When(statement) => {
                self.node(depth, 33, statement.span, "")?;
                self.expression(&statement.condition, depth + 1)?;
                self.block(&statement.body, depth + 1)
            }
            Statement::ForEach(statement) => {
                self.node(
                    depth,
                    34,
                    statement.span,
                    if statement.is_async { "async" } else { "" },
                )?;
                self.type_ref(&statement.variable_type, depth + 1)?;
                self.node(
                    depth + 1,
                    8,
                    statement.variable.span,
                    &statement.variable.text,
                )?;
                self.expression(&statement.iterable, depth + 1)?;
                self.block(&statement.body, depth + 1)
            }
            Statement::Throw(statement) => {
                self.node(depth, 46, statement.span, "")?;
                self.expression(&statement.value, depth + 1)
            }
            Statement::Yield(statement) => {
                self.node(depth, 49, statement.span, "")?;
                self.expression(&statement.value, depth + 1)
            }
            Statement::Try(statement) => {
                self.node(depth, 47, statement.span, "")?;
                self.block(&statement.body, depth + 1)?;
                for clause in &statement.catches {
                    self.node(depth + 1, 48, clause.span, &clause.name.text)?;
                    if let Some(exception_type) = &clause.exception_type {
                        self.type_ref(exception_type, depth + 2)?;
                    }
                    self.block(&clause.body, depth + 2)?;
                }
                if let Some(finalizer) = &statement.finalizer {
                    self.block(finalizer, depth + 1)?;
                }
                Ok(())
            }
        }
    }

    fn expression(&mut self, expression: &Expression, depth: usize) -> Result<(), String> {
        let span = expression.span();
        match expression {
            Expression::Integer { .. } => {
                let text = self.source_text(span)?.to_owned();
                self.node(depth, 9, span, &text)
            }
            Expression::Float { .. } => {
                let text = self.source_text(span)?.to_owned();
                self.node(depth, 10, span, &text)
            }
            Expression::Bool { value, .. } => {
                self.node(depth, 11, span, if *value { "true" } else { "false" })
            }
            Expression::String { .. } => {
                let text = self.source_text(span)?.to_owned();
                self.node(depth, 12, span, &text)
            }
            Expression::FormattedString { parts, .. } => {
                let text = self.source_text(span)?.to_owned();
                self.node(depth, 35, span, &text)?;
                for part in parts {
                    if let FormattedStringPart::Expression(expression) = part {
                        self.expression(expression, depth + 1)?;
                    }
                }
                Ok(())
            }
            Expression::Character { .. } => {
                let text = self.source_text(span)?.to_owned();
                self.node(depth, 13, span, &text)
            }
            Expression::Null { .. } => self.node(depth, 14, span, "null"),
            Expression::ListLiteral { elements, .. } => {
                self.node(depth, 26, span, "")?;
                for element in elements {
                    self.expression(element, depth + 1)?;
                }
                Ok(())
            }
            Expression::MapLiteral { entries, .. } => {
                self.node(depth, 27, span, "")?;
                for (key, value) in entries {
                    self.expression(key, depth + 1)?;
                    self.expression(value, depth + 1)?;
                }
                Ok(())
            }
            Expression::Name(name) => self.node(depth, 8, name.span, &name.text),
            Expression::Group { expression, .. } => {
                self.node(depth, 15, span, "")?;
                self.expression(expression, depth + 1)
            }
            Expression::Unary {
                operator, operand, ..
            } => {
                self.node(depth, 16, span, unary_text(*operator))?;
                self.expression(operand, depth + 1)
            }
            Expression::Binary {
                left,
                operator,
                right,
                ..
            } => {
                self.node(depth, 17, span, binary_text(*operator))?;
                self.expression(left, depth + 1)?;
                self.expression(right, depth + 1)
            }
            Expression::Call {
                callee, arguments, ..
            } => {
                self.node(depth, 18, span, "")?;
                self.expression(callee, depth + 1)?;
                for argument in arguments {
                    self.expression(argument, depth + 1)?;
                }
                Ok(())
            }
            Expression::NamedArgument { name, value, .. } => {
                self.node(depth, 36, span, &name.text)?;
                self.expression(value, depth + 1)
            }
            Expression::TypeApply {
                callee, arguments, ..
            } => {
                self.node(depth, 45, span, "")?;
                self.expression(callee, depth + 1)?;
                for argument in arguments {
                    self.type_ref(argument, depth + 1)?;
                }
                Ok(())
            }
            Expression::Lambda {
                mode,
                parameters,
                body,
                expression_body,
                ..
            } => {
                let mode = match mode {
                    FunctionMode::Sync => "sync",
                    FunctionMode::Async => "async",
                    FunctionMode::SyncGenerator => "sync*",
                    FunctionMode::AsyncGenerator => "async*",
                };
                let text = if *expression_body {
                    format!("{mode}:expr")
                } else {
                    mode.to_owned()
                };
                self.node(depth, 37, span, &text)?;
                for parameter in parameters {
                    self.parameter(parameter, depth + 1)?;
                }
                self.block(body, depth + 1)
            }
            Expression::Member { object, member, .. } => {
                self.node(depth, 20, span, &member.text)?;
                self.expression(object, depth + 1)
            }
            Expression::SafeMember { object, member, .. } => {
                self.node(depth, 28, span, &member.text)?;
                self.expression(object, depth + 1)
            }
            Expression::Index { object, index, .. } => {
                self.node(depth, 21, span, "")?;
                self.expression(object, depth + 1)?;
                self.expression(index, depth + 1)
            }
            Expression::SafeIndex { object, index, .. } => {
                self.node(depth, 29, span, "")?;
                self.expression(object, depth + 1)?;
                self.expression(index, depth + 1)
            }
            Expression::TypeAssert {
                expression, target, ..
            } => {
                self.node(depth, 30, span, "")?;
                self.expression(expression, depth + 1)?;
                self.type_ref(target, depth + 1)
            }
            Expression::Await { expression, .. } => {
                self.node(depth, 50, span, "")?;
                self.expression(expression, depth + 1)
            }
            Expression::Const { expression, .. } => {
                self.node(depth, 60, span, "")?;
                self.expression(expression, depth + 1)
            }
            Expression::NullCoalesce { left, right, .. } => {
                self.node(depth, 31, span, "")?;
                self.expression(left, depth + 1)?;
                self.expression(right, depth + 1)
            }
            Expression::Conditional {
                condition,
                then_expression,
                else_expression,
                ..
            } => {
                self.node(depth, 32, span, "")?;
                self.expression(condition, depth + 1)?;
                self.expression(then_expression, depth + 1)?;
                self.expression(else_expression, depth + 1)
            }
            Expression::Postfix {
                operand, operator, ..
            } => {
                self.node(depth, 22, span, postfix_text(*operator))?;
                self.expression(operand, depth + 1)
            }
            Expression::Assignment {
                target,
                operator,
                value,
                ..
            } => {
                self.node(depth, 23, span, assignment_text(*operator))?;
                self.expression(target, depth + 1)?;
                self.expression(value, depth + 1)
            }
            _ => Err("stable Bootstrap AST dump encountered an unsupported expression".into()),
        }
    }
}

fn postfix_text(operator: PostfixOperator) -> &'static str {
    match operator {
        PostfixOperator::Increment => "++",
        PostfixOperator::Decrement => "--",
        PostfixOperator::NullAssert => "!",
    }
}

fn assignment_text(operator: AssignmentOperator) -> &'static str {
    match operator {
        AssignmentOperator::Power => "**=",
        AssignmentOperator::FloorDivide => "~/=",
        AssignmentOperator::Assign => "=",
        AssignmentOperator::Add => "+=",
        AssignmentOperator::Subtract => "-=",
        AssignmentOperator::Multiply => "*=",
        AssignmentOperator::Divide => "/=",
        AssignmentOperator::Remainder => "%=",
        AssignmentOperator::BitwiseAnd => "&=",
        AssignmentOperator::BitwiseOr => "|=",
        AssignmentOperator::BitwiseXor => "^=",
        AssignmentOperator::ShiftLeft => "<<=",
        AssignmentOperator::ShiftRight => ">>=",
        AssignmentOperator::UnsignedShiftRight => ">>>=",
        AssignmentOperator::NullCoalesce => "??=",
    }
}

fn unary_text(operator: UnaryOperator) -> &'static str {
    match operator {
        UnaryOperator::Not => "!",
        UnaryOperator::Negate => "-",
        UnaryOperator::Positive => "+",
        UnaryOperator::BitwiseNot => "~",
        UnaryOperator::PreIncrement => "++",
        UnaryOperator::PreDecrement => "--",
    }
}

fn binary_text(operator: BinaryOperator) -> &'static str {
    match operator {
        BinaryOperator::Add => "+",
        BinaryOperator::Subtract => "-",
        BinaryOperator::Multiply => "*",
        BinaryOperator::Divide => "/",
        BinaryOperator::Remainder => "%",
        BinaryOperator::Equal => "==",
        BinaryOperator::NotEqual => "!=",
        BinaryOperator::Less => "<",
        BinaryOperator::LessEqual => "<=",
        BinaryOperator::Greater => ">",
        BinaryOperator::GreaterEqual => ">=",
        BinaryOperator::LogicalAnd => "&&",
        BinaryOperator::LogicalOr => "||",
        BinaryOperator::BitwiseAnd => "&",
        BinaryOperator::BitwiseOr => "|",
        BinaryOperator::BitwiseXor => "^",
        BinaryOperator::ShiftLeft => "<<",
        BinaryOperator::ShiftRight => ">>",
        BinaryOperator::UnsignedShiftRight => ">>>",
        BinaryOperator::Power => "**",
        BinaryOperator::FloorDivide => "~/",
    }
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('|', "\\|")
}

#[cfg(test)]
mod tests {
    use super::escape;

    #[test]
    fn escapes_protocol_separators_and_lines() {
        assert_eq!(escape("a|b\\c\n"), "a\\|b\\\\c\\n");
    }
}
