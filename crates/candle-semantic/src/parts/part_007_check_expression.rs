impl Checker {fn check_expression(&mut self, expression: &Expression) -> Type {
        if let Expression::Member {
            object,
            member,
            span,
        } = expression
        {
            if let Expression::Name(class_name) = object.as_ref() {
                if matches!(
                    class_name.text.as_str(),
                    "FileMode" | "FileContentType" | "Encoding" | "SeekOrigin"
                ) {
                    let valid = match class_name.text.as_str() {
                        "FileMode" => matches!(
                            member.text.as_str(),
                            "ReadOnly"
                                | "WriteOnly"
                                | "AppendOnly"
                                | "CreateNew"
                                | "ReadWrite"
                                | "WriteRead"
                                | "AppendRead"
                                | "read"
                                | "write"
                                | "append"
                        ),
                        "FileContentType" => matches!(member.text.as_str(), "text" | "binary"),
                        "Encoding" => matches!(
                            member.text.as_str(),
                            "utf8" | "utf16Le" | "utf16Be" | "latin1" | "ascii"
                        ),
                        _ => matches!(member.text.as_str(), "start" | "current" | "end"),
                    };
                    if valid {
                        return Type::Class(class_name.text.clone(), vec![]);
                    }
                }
                if let Some(class) = self.classes.get(&class_name.text) {
                    if let Some(field) = class.fields.get(&member.text) {
                        if field.is_static {
                            if !self.can_access(field.visibility, field.owner.as_deref()) {
                                self.report_private("field", &class_name.text, member);
                                return Type::Error;
                            }
                            let field_type = field.ty.clone();
                            if let Some(info) = self
                                .deprecated_fields
                                .get(&(class_name.text.clone(), member.text.clone()))
                                .cloned()
                            {
                                self.report_deprecated("field", &class_name.text, member, info);
                            }
                            return field_type;
                        }
                        self.diagnostics.push(Diagnostic::error(
                            "S0081",
                            member.span,
                            format!(
                                "instance field `{}` cannot be accessed through class `{}`",
                                member.text, class_name.text
                            ),
                        ));
                        return Type::Error;
                    }
                }
            }
            let object_type = self.check_expression(object);
            let (class_name, class_arguments) = match object_type {
                Type::Class(name, arguments) => (name, arguments),
                Type::String => ("String".to_owned(), Vec::new()),
                other
                    if self
                        .extensions
                        .get(&other)
                        .is_some_and(|extension| extension.fields.contains_key(&member.text)) =>
                {
                    if let Some(info) = self
                        .deprecated_extension_fields
                        .get(&(other.clone(), member.text.clone()))
                        .cloned()
                    {
                        self.report_deprecated("reflect getter", &other.display(), member, info);
                    }
                    return self.extensions[&other].fields[&member.text].ty.clone();
                }
                other => {
                    if other != Type::Error {
                        self.diagnostics.push(Diagnostic::error(
                            "S0055",
                            *span,
                            "member access requires a class instance",
                        ));
                    }
                    return Type::Error;
                }
            };
            let mut field_owner = Some(class_name.clone());
            while let Some(owner) = field_owner {
                if owner == "Object" && member.text == "hashCode" {
                    let ty = Type::Class(class_name.clone(), class_arguments.clone());
                    if let Some(out) = self.protocol_property(expression, &ty, "hashCode") {
                        return out;
                    }
                }
                if let Some(class) = self.classes.get(&owner) {
                    if let Some(field) = class.fields.get(&member.text) {
                        if !self.can_access(field.visibility, field.owner.as_deref()) {
                            self.report_private("field", &owner, member);
                            return Type::Error;
                        }
                        if field.is_static {
                            self.diagnostics.push(Diagnostic::error(
                                "S0082",
                                member.span,
                                format!(
                                    "static field `{}` must be accessed through class `{owner}`",
                                    member.text
                                ),
                            ));
                            return Type::Error;
                        }
                        let field_type =
                            substitute_type(&field.ty, &class.type_parameters, &class_arguments);
                        if let Some(info) = self
                            .deprecated_fields
                            .get(&(owner.clone(), member.text.clone()))
                            .cloned()
                        {
                            self.report_deprecated("field", &owner, member, info);
                        }
                        return field_type;
                    }
                    field_owner = class.superclass.clone();
                } else {
                    break;
                }
            }
            let receiver_type = if class_name == "String" {
                Type::String
            } else {
                Type::Class(class_name.clone(), class_arguments.clone())
            };
            if let Some(field_type) = self
                .extensions
                .get(&receiver_type)
                .and_then(|e| e.fields.get(&member.text))
                .map(|field| field.ty.clone())
            {
                if let Some(info) = self
                    .deprecated_extension_fields
                    .get(&(receiver_type.clone(), member.text.clone()))
                    .cloned()
                {
                    self.report_deprecated(
                        "reflect getter",
                        &receiver_type.display(),
                        member,
                        info,
                    );
                }
                return field_type;
            }
            if let Some(ty) = self.protocol_property(expression, &receiver_type, &member.text) {
                return ty;
            }
            self.diagnostics.push(Diagnostic::error(
                "S0056",
                member.span,
                format!(
                    "class `{class_name}` has no field or reflect getter `{}`",
                    member.text
                ),
            ));
            return Type::Error;
        }
        match expression {
            Expression::Const { expression, span } => {
                let ty = self.check_expression(expression);
                if let Err(reason) = self.evaluate_constant(expression) {
                    self.diagnostics.push(Diagnostic::error(
                        "S0087",
                        *span,
                        format!("const expression is not a compile-time constant: {reason}"),
                    ));
                }
                ty
            }
            Expression::Await { expression, span } => {
                if !matches!(
                    self.current_function_mode,
                    FunctionMode::Async | FunctionMode::AsyncGenerator
                ) {
                    self.diagnostics.push(Diagnostic::error(
                        "S0105",
                        *span,
                        "`await` can only be used inside an async or async* function",
                    ));
                }
                let awaited = self.check_expression(expression);
                match awaited {
                    Type::Class(name, mut arguments)
                        if name == "Future" && arguments.len() == 1 =>
                    {
                        arguments.remove(0)
                    }
                    Type::Class(name, _) if name.starts_with("Future__") => {
                        prelude_mangled_type(name.trim_start_matches("Future__"))
                    }
                    Type::Error => Type::Error,
                    other => {
                        self.diagnostics.push(Diagnostic::error(
                            "S0110",
                            expression.span(),
                            format!("`await` requires `Future<T>`, found `{}`", other.display()),
                        ));
                        Type::Error
                    }
                }
            }
            Expression::Integer { .. } => Type::Int,
            Expression::Float { .. } => Type::Double,
            Expression::Bool { .. } => Type::Bool,
            Expression::String { .. } => Type::String,
            Expression::FormattedString { parts, .. } => {
                for part in parts {
                    if let FormattedStringPart::Expression(value) = part {
                        let ty = self.check_expression(value);
                        self.protocol_text(value, &ty, true);
                    }
                }
                Type::String
            }
            Expression::Character { .. } => Type::Char,
            Expression::Null { .. } => Type::Null,
            Expression::ListLiteral { elements, .. } => {
                let mut element_type: Option<Type> = None;
                for element in elements {
                    let current = self.check_expression(element);
                    element_type = Some(match element_type {
                        None => current,
                        Some(previous) if previous == current => previous,
                        Some(Type::Int) if current == Type::Double => Type::Double,
                        Some(Type::Double) if current == Type::Int => Type::Double,
                        Some(_) => Type::Class("Object".into(), vec![]),
                    });
                }
                let element = element_type.unwrap_or(Type::Class("Object".into(), vec![]));
                Type::Class(format!("List__{}", type_mangle_name(&element)), vec![])
            }
            Expression::MapLiteral {
                entries,
                key_type: contextual_key,
                value_type: contextual_value,
                ..
            } => {
                let mut key_type: Option<Type> = None;
                let mut value_type: Option<Type> = None;
                for (key, value) in entries {
                    let key = self.check_expression(key);
                    let value = self.check_expression(value);
                    key_type = Some(common_literal_type(key_type, key));
                    value_type = Some(common_literal_type(value_type, value));
                }
                let key = match (key_type, contextual_key) {
                    (Some(value), _) => value,
                    (None, Some(value)) => self.resolve_type(value),
                    (None, None) => Type::Class("Object".into(), vec![]),
                };
                let value = match (value_type, contextual_value) {
                    (Some(value), _) => value,
                    (None, Some(value)) => self.resolve_type(value),
                    (None, None) => Type::Class("Object".into(), vec![]),
                };
                Type::Class(
                    format!(
                        "Map__{}__{}",
                        type_mangle_name(&key),
                        type_mangle_name(&value)
                    ),
                    vec![],
                )
            }
            Expression::Name(name) => {
                if name.text == "super" {
                    if let Some(current) = self
                        .current_class
                        .as_ref()
                        .and_then(|name| self.classes.get(name))
                        .and_then(|info| info.superclass.clone())
                    {
                        return Type::Class(current, vec![]);
                    }
                    self.diagnostics.push(Diagnostic::error(
                        "S0077",
                        name.span,
                        "`super` is only available in a subclass instance member",
                    ));
                    return Type::Error;
                }
                if let Some(variable) = self.lookup_variable_optional(name) {
                    variable
                } else if matches!(name.text.as_str(), "stdout" | "stderr" | "stdin") {
                    Type::Class(
                        match name.text.as_str() {
                            "stdout" => "Stdout",
                            "stderr" => "Stderr",
                            _ => "Stdin",
                        }
                        .into(),
                        vec![],
                    )
                } else if let Some(function) = self.functions.get(&name.text) {
                    Type::Function {
                        return_type: Box::new(function.return_type.clone()),
                        parameters: function.parameters.clone(),
                    }
                } else if let Some(field) = self
                    .current_class
                    .as_ref()
                    .and_then(|class| self.classes.get(class))
                    .and_then(|class| class.fields.get(&name.text))
                    .filter(|field| field.is_static)
                {
                    field.ty.clone()
                } else {
                    self.lookup_variable(name)
                }
            }
            Expression::Member { .. } => unreachable!("member handled before match"),
            Expression::SafeIndex {
                object,
                index,
                span,
            } => {
                let receiver = self.check_expression(object);
                let index_type = self.check_expression(index);
                let inner = match receiver {
                    Type::Nullable(inner) => *inner,
                    Type::Null => return Type::Null,
                    other => {
                        self.diagnostics.push(Diagnostic::error(
                            "S0103",
                            *span,
                            format!(
                                "safe index requires nullable receiver, found `{}`",
                                other.display()
                            ),
                        ));
                        return Type::Error;
                    }
                };
                let value = match inner {
                    Type::Class(ref name, ref arguments) => {
                        if name.starts_with("List__") {
                            if index_type != Type::Int && index_type != Type::Error {
                                self.type_error(
                                    index.span(),
                                    "index must have type `int`",
                                    &index_type,
                                );
                            }
                            prelude_mangled_type(name.strip_prefix("List__").unwrap_or(name.as_str()))
                        } else if name.starts_with("Map__") {
                            let suffix = name.strip_prefix("Map__").unwrap_or(name.as_str());
                            let mut parts = suffix.splitn(2, "__");
                            let key = prelude_mangled_type(parts.next().unwrap_or("Object"));
                            let value = prelude_mangled_type(parts.next().unwrap_or("Object"));
                            self.require_assignable(&key, &index_type, index.span());
                            value
                        } else if let Some(method) = self.lookup_operator_method(name, "__get__") {
                            if let Some(expected) = method.parameters.first() {
                                let expected = substitute_type(
                                    expected,
                                    &self.classes[name].type_parameters,
                                    arguments,
                                );
                                self.require_assignable(&expected, &index_type, index.span());
                            }
                            substitute_type(
                                &method.return_type,
                                &self.classes[name].type_parameters,
                                arguments,
                            )
                        } else {
                            self.diagnostics.push(Diagnostic::error(
                                "S0104",
                                *span,
                                format!(
                                    "type `{}` is not indexable",
                                    Type::Class(name.clone(), arguments.clone()).display()
                                ),
                            ));
                            Type::Error
                        }
                    }
                    Type::String => {
                        if index_type != Type::Int && index_type != Type::Error {
                            self.type_error(
                                index.span(),
                                "index must have type `int`",
                                &index_type,
                            );
                        }
                        Type::Char
                    }
                    other => {
                        self.diagnostics.push(Diagnostic::error(
                            "S0104",
                            *span,
                            format!("type `{}` is not indexable", other.display()),
                        ));
                        Type::Error
                    }
                };
                if value == Type::Error {
                    Type::Error
                } else {
                    Type::Nullable(Box::new(value))
                }
            }
            Expression::Index {
                object,
                index,
                span,
            } => {
                let receiver = self.check_expression(object);
                let index_type = self.check_expression(index);
                match receiver {
                    Type::Class(ref name, ref arguments)
                        if !name.starts_with("List__")
                            && !name.starts_with("Map__")
                            && self.lookup_operator_method(name, "__get__").is_some() =>
                    {
                        let method = self.lookup_operator_method(name, "__get__").unwrap();
                        if let Some(expected) = method.parameters.first() {
                            let expected = substitute_type(
                                expected,
                                &self.classes[name].type_parameters,
                                arguments,
                            );
                            self.require_assignable(&expected, &index_type, index.span());
                        }
                        substitute_type(
                            &method.return_type,
                            &self.classes[name].type_parameters,
                            arguments,
                        )
                    }
                    Type::String => {
                        if index_type != Type::Int && index_type != Type::Error {
                            self.type_error(
                                index.span(),
                                "index must have type `int`",
                                &index_type,
                            );
                        }
                        Type::Char
                    }
                    Type::Class(name, _) if name.starts_with("List__") => {
                        if index_type != Type::Int && index_type != Type::Error {
                            self.type_error(
                                index.span(),
                                "index must have type `int`",
                                &index_type,
                            );
                        }
                        prelude_mangled_type(name.strip_prefix("List__").unwrap_or(name.as_str()))
                    }
                    Type::Class(name, _) if name.starts_with("Map__") => {
                        let suffix = name.strip_prefix("Map__").unwrap_or(name.as_str());
                        let mut parts = suffix.splitn(2, "__");
                        let key = prelude_mangled_type(parts.next().unwrap_or("Object"));
                        let value = prelude_mangled_type(parts.next().unwrap_or("Object"));
                        if index_type != key && index_type != Type::Error {
                            self.diagnostics.push(Diagnostic::error(
                                "S0065",
                                index.span(),
                                format!(
                                    "Map key expects `{}`, found `{}`",
                                    key.display(),
                                    index_type.display()
                                ),
                            ));
                        }
                        value
                    }
                    Type::Error => Type::Error,
                    other => {
                        self.diagnostics.push(Diagnostic::error(
                            "S0061",
                            *span,
                            format!("type `{}` is not indexable", other.display()),
                        ));
                        Type::Error
                    }
                }
            }
            Expression::Closure {
                function, captures, ..
            } => {
                for capture in captures {
                    self.check_expression(capture);
                }
                self.functions
                    .get(&function.text)
                    .map(|info| Type::Function {
                        return_type: Box::new(info.return_type.clone()),
                        parameters: info.parameters.clone(),
                    })
                    .unwrap_or(Type::Error)
            }
            Expression::CellNew { value, .. } => {
                self.check_expression(value);
                Type::Class("Object".into(), vec![])
            }
            Expression::CellGet {
                cell, value_type, ..
            } => {
                self.check_expression(cell);
                self.resolve_type(value_type)
            }
            Expression::CellSet {
                cell,
                value,
                value_type,
                ..
            } => {
                self.check_expression(cell);
                self.check_expression(value);
                self.resolve_type(value_type)
            }
            Expression::ClosureSelf { ty, .. } | Expression::ClosureCapture { ty, .. } => {
                self.resolve_type(ty)
            }
            Expression::Lambda {
                mode,
                parameters,
                body,
                ..
            } => {
                self.push_scope();
                for parameter in parameters {
                    let ty = self.resolve_type(&parameter.ty);
                    self.declare_variable(&parameter.name, ty, true);
                }
                let saved_return = self.current_return_type.clone();
                let saved_mode = self.current_function_mode;
                let saved_yield = self.current_yield_type.clone();
                self.current_function_mode = *mode;
                self.current_return_type = Type::Error;
                self.current_yield_type = matches!(
                    mode,
                    FunctionMode::SyncGenerator | FunctionMode::AsyncGenerator
                )
                .then_some(Type::Error);
                self.check_block_contents(body);
                self.current_return_type = saved_return;
                self.current_function_mode = saved_mode;
                self.current_yield_type = saved_yield;
                self.pop_scope();
                Type::Function {
                    return_type: Box::new(Type::Error),
                    parameters: parameters
                        .iter()
                        .map(|p| self.resolve_type(&p.ty))
                        .collect(),
                }
            }
            Expression::NamedArgument { value, .. } => self.check_expression(value),
            Expression::TypeApply { callee, .. } => self.check_expression(callee),
            Expression::TypeAssert {
                expression,
                target,
                span,
            } => {
                let source = self.check_expression(expression);
                let target = self.resolve_type(target);
                let object_source = matches!(source, Type::Class(ref name, _) if name == "Object");
                // `x assert T` is a **checked cast**: allow it when the two
                // types are related in either direction — up-cast (subtype →
                // supertype) AND down-cast (supertype → subtype). Down-casts are
                // the whole point of the operator in a language without
                // generics for containers: you keep a `List<Widget>` and pull a
                // concrete child back out with `child assert Button`.
                // Unrelated types are still rejected; a lying down-cast is
                // caught at runtime (candle_rt_assert_ref walks the superclass
                // chain, raises TypeAssertionError).
                let related_downcast = matches!(source, Type::Class(_, _))
                    && matches!(target, Type::Class(_, _))
                    && self.is_assignable(&source, &target);
                if !object_source
                    && source != Type::Error
                    && !self.is_assignable(&target, &source)
                    && !related_downcast
                {
                    self.diagnostics.push(Diagnostic::error(
                        "S0064",
                        *span,
                        format!(
                            "cannot assert `{}` as `{}`",
                            source.display(),
                            target.display()
                        ),
                    ));
                }
                target
            }
            Expression::SafeMember { object, member, .. } => {
                let object_type = self.check_expression(object);
                let inner = match object_type {
                    Type::Nullable(inner) => *inner,
                    Type::Null => return Type::Null,
                    other => {
                        self.diagnostics.push(Diagnostic::error(
                            "S0097",
                            object.span(),
                            format!(
                                "safe member access requires nullable receiver, found `{}`",
                                other.display()
                            ),
                        ));
                        return Type::Error;
                    }
                };
                let class_name = match inner {
                    Type::Class(name, _) => name,
                    Type::String => "String".into(),
                    other => {
                        self.diagnostics.push(Diagnostic::error(
                            "S0098",
                            member.span,
                            format!("type `{}` has no members", other.display()),
                        ));
                        return Type::Error;
                    }
                };
                let Some(field) = self
                    .classes
                    .get(&class_name)
                    .and_then(|class| class.fields.get(&member.text))
                else {
                    self.diagnostics.push(Diagnostic::error(
                        "S0099",
                        member.span,
                        format!("class `{class_name}` has no field `{}`", member.text),
                    ));
                    return Type::Error;
                };
                Type::Nullable(Box::new(field.ty.clone()))
            }
            Expression::NullCoalesce { left, right, .. } => {
                let left_type = self.check_expression(left);
                let right_type = self.check_expression(right);
                match left_type {
                    Type::Nullable(inner) => {
                        self.require_assignable(&inner, &right_type, right.span());
                        *inner
                    }
                    Type::Null => right_type,
                    Type::Error => Type::Error,
                    other => other,
                }
            }
            Expression::Conditional {
                condition,
                then_expression,
                else_expression,
                span,
            } => {
                let condition_type = self.check_expression(condition);
                if condition_type != Type::Bool && condition_type != Type::Error {
                    self.type_error(
                        condition.span(),
                        "conditional expression requires `bool`",
                        &condition_type,
                    );
                }
                let then_type = self.check_expression(then_expression);
                let else_type = self.check_expression(else_expression);
                if self.is_assignable(&then_type, &else_type) {
                    then_type
                } else if self.is_assignable(&else_type, &then_type) {
                    else_type
                } else {
                    self.diagnostics.push(Diagnostic::error(
                        "S0100",
                        *span,
                        "conditional branches must have compatible types",
                    ));
                    Type::Error
                }
            }
            Expression::Group { expression, .. } => self.check_expression(expression),
            Expression::Unary {
                operator,
                operand,
                span,
            } => self.check_unary(*operator, operand, *span),
            Expression::Binary {
                left,
                operator,
                right,
                span,
            } => self.check_binary(left, *operator, right, *span),
            Expression::Assignment {
                target,
                operator,
                value,
                span,
            } => self.check_assignment(target, *operator, value, *span),
            Expression::Call {
                callee,
                arguments,
                span,
            } => self.check_call(callee, arguments, *span),
            Expression::Postfix {
                operand,
                operator: PostfixOperator::NullAssert,
                ..
            } => {
                let ty = self.check_expression(operand);
                match ty {
                    Type::Nullable(inner) => *inner,
                    Type::Null => Type::Error,
                    other => other,
                }
            }
            Expression::Postfix {
                operand,
                span,
                operator,
            } => {
                let op = match operator {
                    PostfixOperator::Increment => UnaryOperator::PreIncrement,
                    PostfixOperator::Decrement => UnaryOperator::PreDecrement,
                    PostfixOperator::NullAssert => unreachable!(),
                };
                self.check_mutating_operand(operand, op, *span)
            }
        }
    }

    fn check_unary(&mut self, operator: UnaryOperator, operand: &Expression, span: Span) -> Type {
        if matches!(
            operator,
            UnaryOperator::PreIncrement | UnaryOperator::PreDecrement
        ) {
            return self.check_mutating_operand(operand, operator, span);
        }
        let ty = self.check_expression(operand);
        if let Some(method) = self.magic_method(&ty, magic::unary(operator)) {
            return method.return_type;
        }
        match operator {
            UnaryOperator::Not => {
                if ty != Type::Bool && ty != Type::Error {
                    self.type_error(span, "operator `!` requires `bool`", &ty);
                }
                Type::Bool
            }
            UnaryOperator::BitwiseNot => {
                if ty != Type::Int && ty != Type::Error {
                    self.type_error(span, "operator `~` requires `int`", &ty);
                }
                Type::Int
            }
            UnaryOperator::Negate | UnaryOperator::Positive => {
                if !ty.is_numeric() && ty != Type::Error {
                    self.type_error(
                        span,
                        "numeric unary operator requires `int` or `double`",
                        &ty,
                    );
                }
                ty
            }
            UnaryOperator::PreIncrement | UnaryOperator::PreDecrement => unreachable!(),
        }
    }

    /// One side is `String`, the other is a scalar that formats to text.
    fn is_string_concat_operand(left: &Type, right: &Type) -> bool {
        let scalar = |ty: &Type| matches!(ty, Type::Int | Type::Double | Type::Bool | Type::Char);
        (left == &Type::String && scalar(right)) || (right == &Type::String && scalar(left))
    }

    fn check_binary(
        &mut self,
        left: &Expression,
        operator: BinaryOperator,
        right: &Expression,
        span: Span,
    ) -> Type {
        let left_ty = self.check_expression(left);
        let right_ty = self.check_expression(right);
        if let Some(ty) = self.binary_overload(&left_ty, operator, &right_ty, span) {
            return ty;
        }
        use BinaryOperator::*;
        if operator == Add
            && ((left_ty == Type::String && self.protocol_text(right, &right_ty, false))
                || (right_ty == Type::String && self.protocol_text(left, &left_ty, false)))
        {
            return Type::String;
        }
        match operator {
            Add | Subtract | Multiply | Divide | Remainder | Power | FloorDivide => {
                if operator == Add && left_ty == Type::String && right_ty == Type::String {
                    return Type::String;
                }
                // Bootstrap: String + char => String concatenation
                if operator == Add && left_ty == Type::String && right_ty == Type::Char {
                    return Type::String;
                }
                if operator == Add && left_ty == Type::Char && right_ty == Type::String {
                    return Type::String;
                }
                // String + int/double/bool (and int/double/bool + String) is
                // concatenation: agent/status strings get built by gluing numbers
                // onto text (`"count=" + n`), which used to be S0020.
                if operator == Add && Self::is_string_concat_operand(&left_ty, &right_ty) {
                    return Type::String;
                }
                // Bootstrap: treat char as numeric for arithmetic
                let left_numeric = left_ty.is_numeric() || left_ty == Type::Char;
                let right_numeric = right_ty.is_numeric() || right_ty == Type::Char;
                if !left_numeric || !right_numeric {
                    if left_ty != Type::Error && right_ty != Type::Error {
                        self.diagnostics.push(Diagnostic::error(
                            "S0020",
                            span,
                            "arithmetic operands must be numeric",
                        ));
                    }
                    return Type::Error;
                }
                if left_ty == Type::Double || right_ty == Type::Double {
                    Type::Double
                } else {
                    Type::Int
                }
            }
            BitwiseAnd | BitwiseOr | BitwiseXor | ShiftLeft | ShiftRight | UnsignedShiftRight => {
                if left_ty != Type::Int || right_ty != Type::Int {
                    if left_ty != Type::Error && right_ty != Type::Error {
                        self.diagnostics.push(Diagnostic::error(
                            "S0095",
                            span,
                            "bitwise and shift operands must be `int`",
                        ));
                    }
                    return Type::Error;
                }
                Type::Int
            }
            Less | LessEqual | Greater | GreaterEqual => {
                let comparable = (left_ty.is_numeric() && right_ty.is_numeric())
                    || (left_ty == Type::Char && right_ty == Type::Char)
                    || (left_ty == Type::Char && right_ty == Type::Int)
                    || (left_ty == Type::Int && right_ty == Type::Char);
                if !comparable && left_ty != Type::Error && right_ty != Type::Error {
                    self.diagnostics.push(Diagnostic::error(
                        "S0021",
                        span,
                        "comparison operands must both be numeric or both be `char`",
                    ));
                }
                Type::Bool
            }
            Equal | NotEqual => {
                if !self.is_assignable(&left_ty, &right_ty)
                    && !self.is_assignable(&right_ty, &left_ty)
                {
                    self.diagnostics.push(Diagnostic::error(
                        "S0022",
                        span,
                        format!(
                            "cannot compare `{}` with `{}`",
                            left_ty.display(),
                            right_ty.display()
                        ),
                    ));
                }
                Type::Bool
            }
            LogicalAnd | LogicalOr => {
                if left_ty != Type::Bool || right_ty != Type::Bool {
                    if left_ty != Type::Error && right_ty != Type::Error {
                        self.diagnostics.push(Diagnostic::error(
                            "S0023",
                            span,
                            "logical operands must be `bool`",
                        ));
                    }
                }
                Type::Bool
            }
        }
    }

    }

