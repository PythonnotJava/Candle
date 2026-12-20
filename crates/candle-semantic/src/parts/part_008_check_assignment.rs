impl Checker {fn check_assignment(
        &mut self,
        target: &Expression,
        operator: AssignmentOperator,
        value: &Expression,
        span: Span,
    ) -> Type {
        if let Expression::Index { object, index, .. } = target {
            let receiver = self.check_expression(object);
            let index_type = self.check_expression(index);
            let element = match receiver {
                Type::Class(ref name, ref arguments)
                    if !name.starts_with("List__")
                        && !name.starts_with("Map__")
                        && self.lookup_operator_method(name, "__set__").is_some() =>
                {
                    let method = self.lookup_operator_method(name, "__set__").unwrap();
                    if let Some(expected) = method.parameters.first() {
                        let expected = substitute_type(
                            expected,
                            &self.classes[name].type_parameters,
                            arguments,
                        );
                        self.require_assignable(&expected, &index_type, index.span());
                    }
                    method
                        .parameters
                        .get(1)
                        .map(|expected| {
                            substitute_type(
                                expected,
                                &self.classes[name].type_parameters,
                                arguments,
                            )
                        })
                        .unwrap_or(Type::Error)
                }
                Type::Class(name, _) if name.starts_with("List__") => {
                    if index_type != Type::Int && index_type != Type::Error {
                        self.type_error(index.span(), "index must have type `int`", &index_type);
                    }
                    prelude_mangled_type(name.strip_prefix("List__").unwrap_or(name.as_str()))
                }
                Type::Class(name, _) if name.starts_with("Map__") => {
                    let suffix = name.strip_prefix("Map__").unwrap_or(name.as_str());
                    let mut parts = suffix.splitn(2, "__");
                    let key = prelude_mangled_type(parts.next().unwrap_or("Object"));
                    let mapped = prelude_mangled_type(parts.next().unwrap_or("Object"));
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
                    mapped
                }
                other => {
                    self.diagnostics.push(Diagnostic::error(
                        "S0062",
                        target.span(),
                        format!(
                            "type `{}` does not support indexed assignment",
                            other.display()
                        ),
                    ));
                    Type::Error
                }
            };
            let actual = self.check_expression(value);
            if operator != AssignmentOperator::Assign {
                self.diagnostics.push(Diagnostic::error(
                    "S0063",
                    span,
                    "compound indexed assignment is not implemented",
                ));
            }
            self.require_assignable(&element, &actual, value.span());
            return element;
        }
        if let Expression::Member { object, member, .. } = target {
            // `Class.staticField = value`
            if let Expression::Name(class_name) = object.as_ref() {
                if let Some(class) = self.classes.get(&class_name.text).cloned() {
                    if let Some(field) = class.fields.get(&member.text).cloned() {
                        if field.is_static {
                            if !self.can_access(field.visibility, field.owner.as_deref()) {
                                self.report_private("field", &class_name.text, member);
                                return Type::Error;
                            }
                            if !field.mutable {
                                self.diagnostics.push(Diagnostic::error(
                                    "S0026",
                                    member.span,
                                    format!("cannot assign to immutable field `{}`", member.text),
                                ));
                            }
                            let actual = self.check_expression(value);
                            match operator {
                                AssignmentOperator::Assign => {
                                    self.require_assignable(&field.ty, &actual, value.span());
                                }
                                AssignmentOperator::NullCoalesce => {
                                    let expected = match &field.ty {
                                        Type::Nullable(inner) => inner.as_ref(),
                                        Type::Null => &actual,
                                        other => other,
                                    };
                                    self.require_assignable(expected, &actual, value.span());
                                }
                                AssignmentOperator::BitwiseAnd
                                | AssignmentOperator::BitwiseOr
                                | AssignmentOperator::BitwiseXor
                                | AssignmentOperator::ShiftLeft
                                | AssignmentOperator::ShiftRight
                                | AssignmentOperator::UnsignedShiftRight => {
                                    if field.ty != Type::Int || actual != Type::Int {
                                        self.diagnostics.push(Diagnostic::error(
                                            "S0096",
                                            span,
                                            "bitwise compound assignment requires `int` operands",
                                        ));
                                    }
                                }
                                _ => {
                                    if !field.ty.is_numeric() || !actual.is_numeric() {
                                        self.diagnostics.push(Diagnostic::error(
                                            "S0027",
                                            span,
                                            "compound arithmetic assignment requires numeric operands",
                                        ));
                                    }
                                }
                            }
                            return field.ty;
                        }
                    }
                }
            }
            let receiver = self.check_expression(object);
            let field = match receiver {
                Type::Class(name, _) => self
                    .classes
                    .get(&name)
                    .and_then(|class| class.fields.get(&member.text))
                    .cloned(),
                _ => None,
            };
            let Some(field) = field else {
                self.check_expression(value);
                self.diagnostics.push(Diagnostic::error(
                    "S0056",
                    member.span,
                    format!("unknown assignable field `{}`", member.text),
                ));
                return Type::Error;
            };
            if !field.mutable {
                self.diagnostics.push(Diagnostic::error(
                    "S0026",
                    member.span,
                    format!("cannot assign to immutable field `{}`", member.text),
                ));
            }
            let actual = self.check_expression(value);
            if operator != AssignmentOperator::Assign {
                self.diagnostics.push(Diagnostic::error(
                    "S0027",
                    span,
                    "compound field assignment is not implemented",
                ));
            }
            self.require_assignable(&field.ty, &actual, value.span());
            return field.ty;
        }
        let target_name = match target {
            Expression::Name(name) => name,
            _ => {
                self.check_expression(target);
                self.check_expression(value);
                self.diagnostics.push(Diagnostic::error(
                    "S0024",
                    target.span(),
                    "assignment target must be a variable",
                ));
                return Type::Error;
            }
        };
        // Static field of the enclosing class, written bare inside a static method.
        if let Some(class_name) = self.current_class.clone() {
            if let Some(field) = self
                .classes
                .get(&class_name)
                .and_then(|info| info.fields.get(&target_name.text))
                .filter(|field| field.is_static)
                .cloned()
            {
                if !field.mutable {
                    self.diagnostics.push(Diagnostic::error(
                        "S0026",
                        target_name.span,
                        format!("cannot assign to immutable field `{}`", target_name.text),
                    ));
                }
                let value_ty = self.check_expression(value);
                if operator == AssignmentOperator::NullCoalesce {
                    let expected = match &field.ty {
                        Type::Nullable(inner) => inner.as_ref(),
                        Type::Null => &value_ty,
                        other => other,
                    };
                    self.require_assignable(expected, &value_ty, value.span());
                } else if operator == AssignmentOperator::Assign {
                    self.require_assignable(&field.ty, &value_ty, value.span());
                } else if !field.ty.is_numeric() || !value_ty.is_numeric() {
                    self.diagnostics.push(Diagnostic::error(
                        "S0027",
                        span,
                        "compound arithmetic assignment requires numeric operands",
                    ));
                }
                return field.ty;
            }
        }
        let Some(variable) = self.find_variable(target_name).cloned().or_else(|| {
            // Bootstrap: in constructor body, bare field name resolves to this.field
            self.current_class.as_ref().and_then(|class_name| {
                self.classes.get(class_name).and_then(|info| {
                    info.fields.get(&target_name.text).map(|field| VariableInfo {
                        ty: field.ty.clone(),
                        mutable: true, // in constructor body, final field init is allowed
                        constant: None,
                        span: target_name.span,
                    })
                })
            })
        }) else {
            self.diagnostics.push(Diagnostic::error(
                "S0025",
                target_name.span,
                format!("undefined variable `{}`", target_name.text),
            ));
            self.check_expression(value);
            return Type::Error;
        };
        if !variable.mutable {
            self.diagnostics.push(
                Diagnostic::error(
                    "S0026",
                    target_name.span,
                    format!("cannot assign to immutable variable `{}`", target_name.text),
                )
                .with_secondary(variable.span, "variable declared here"),
            );
        }
        let value_ty = self.check_expression(value);
        if operator == AssignmentOperator::NullCoalesce {
            let expected = match &variable.ty {
                Type::Nullable(inner) => inner.as_ref(),
                Type::Null => &value_ty,
                other => other,
            };
            self.require_assignable(expected, &value_ty, value.span());
        } else if operator == AssignmentOperator::Assign {
            self.require_assignable(&variable.ty, &value_ty, value.span());
        } else if matches!(
            operator,
            AssignmentOperator::BitwiseAnd
                | AssignmentOperator::BitwiseOr
                | AssignmentOperator::BitwiseXor
                | AssignmentOperator::ShiftLeft
                | AssignmentOperator::ShiftRight
                | AssignmentOperator::UnsignedShiftRight
        ) {
            if variable.ty != Type::Int || value_ty != Type::Int {
                self.diagnostics.push(Diagnostic::error(
                    "S0096",
                    span,
                    "bitwise compound assignment requires `int` operands",
                ));
            }
        } else if !variable.ty.is_numeric() || !value_ty.is_numeric() {
            self.diagnostics.push(Diagnostic::error(
                "S0027",
                span,
                "compound arithmetic assignment requires numeric operands",
            ));
        }
        variable.ty
    }

    fn check_mutating_operand(&mut self, operand: &Expression, span: Span) -> Type {
        let Expression::Name(name) = operand else {
            self.check_expression(operand);
            self.diagnostics.push(Diagnostic::error(
                "S0028",
                span,
                "increment or decrement target must be a variable",
            ));
            return Type::Error;
        };
        let Some(variable) = self.find_variable(name).cloned() else {
            self.diagnostics.push(Diagnostic::error(
                "S0025",
                name.span,
                format!("undefined variable `{}`", name.text),
            ));
            return Type::Error;
        };
        if !variable.mutable {
            self.diagnostics.push(
                Diagnostic::error(
                    "S0026",
                    name.span,
                    format!("cannot modify immutable variable `{}`", name.text),
                )
                .with_secondary(variable.span, "variable declared here"),
            );
        }
        if !variable.ty.is_numeric() && variable.ty != Type::Error {
            self.type_error(
                span,
                "increment or decrement requires a numeric variable",
                &variable.ty,
            );
        }
        variable.ty
    }

    fn check_call(&mut self, callee: &Expression, arguments: &[Expression], span: Span) -> Type {
        if let Expression::SafeMember { object, member, .. } = callee {
            let receiver = self.check_expression(object);
            let (class_name, class_arguments) = match receiver {
                Type::Nullable(inner) => match *inner {
                    Type::Class(name, arguments) => (name, arguments),
                    Type::String => ("String".into(), Vec::new()),
                    other => {
                        for argument in arguments {
                            self.check_expression(argument);
                        }
                        self.diagnostics.push(Diagnostic::error(
                            "S0101",
                            object.span(),
                            format!(
                                "safe method call requires nullable class receiver, found `{}`",
                                other.display()
                            ),
                        ));
                        return Type::Error;
                    }
                },
                Type::Null => {
                    for argument in arguments {
                        self.check_expression(argument);
                    }
                    return Type::Null;
                }
                other => {
                    for argument in arguments {
                        self.check_expression(argument);
                    }
                    self.diagnostics.push(Diagnostic::error(
                        "S0101",
                        object.span(),
                        format!(
                            "safe method call requires nullable receiver, found `{}`",
                            other.display()
                        ),
                    ));
                    return Type::Error;
                }
            };
            let Some(method) = self.lookup_method_in_hierarchy(&class_name, &member.text) else {
                for argument in arguments {
                    self.check_expression(argument);
                }
                self.diagnostics.push(Diagnostic::error(
                    "S0102",
                    member.span,
                    format!("class `{class_name}` has no method `{}`", member.text),
                ));
                return Type::Error;
            };
            self.check_arguments(
                &format!("{class_name}.{}", member.text),
                &method,
                arguments,
                span,
            );
            let result = substitute_type(
                &method.return_type,
                &self.classes[&class_name].type_parameters,
                &class_arguments,
            );
            return if result == Type::Void {
                Type::Void
            } else {
                Type::Nullable(Box::new(result))
            };
        } else if let Expression::Member { object, member, .. } = callee {
            if let Expression::Name(class_name) = object.as_ref() {
                if let Some(class) = self.classes.get(&class_name.text) {
                    if let Some(method) = class.methods.get(&member.text).cloned() {
                        if !self.can_access(method.visibility, method.owner.as_deref()) {
                            self.report_private("method", &class_name.text, member);
                            return Type::Error;
                        }
                        if !method.is_static {
                            self.diagnostics.push(Diagnostic::error(
                                "S0083",
                                member.span,
                                format!(
                                    "instance method `{}` cannot be called through class `{}`",
                                    member.text, class_name.text
                                ),
                            ));
                            return Type::Error;
                        }
                        if let Some(info) = self
                            .deprecated_methods
                            .get(&(class_name.text.clone(), member.text.clone()))
                            .cloned()
                        {
                            self.report_deprecated("method", &class_name.text, member, info);
                        }
                        self.check_arguments(
                            &format!("{}.{}", class_name.text, member.text),
                            &method,
                            arguments,
                            span,
                        );
                        return method.return_type;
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
                        .is_some_and(|extension| extension.methods.contains_key(&member.text)) =>
                {
                    let method = self.extensions[&other].methods[&member.text].clone();
                    if let Some(info) = self
                        .deprecated_extension_methods
                        .get(&(other.clone(), member.text.clone()))
                        .cloned()
                    {
                        self.report_deprecated("reflect method", &other.display(), member, info);
                    }
                    self.check_arguments(
                        &format!("{}.{}", other.display(), member.text),
                        &method,
                        arguments,
                        span,
                    );
                    return method.return_type;
                }
                _ => {
                    for argument in arguments {
                        self.check_expression(argument);
                    }
                    self.diagnostics.push(Diagnostic::error(
                        "S0057",
                        span,
                        "method call requires a class instance",
                    ));
                    return Type::Error;
                }
            };
            let mut lookup = Some(class_name.clone());
            let mut found_method = None;
            while let Some(name) = lookup {
                let Some(class) = self.classes.get(&name) else {
                    break;
                };
                if let Some(method) = class.methods.get(&member.text) {
                    found_method = Some((name.clone(), method.clone()));
                    break;
                }
                lookup = class.superclass.clone();
            }
            let (method_owner, method, is_extension) = if let Some((owner, method)) = found_method {
                (owner, method, false)
            } else {
                let receiver_type = if class_name == "String" {
                    Type::String
                } else {
                    Type::Class(class_name.clone(), class_arguments.clone())
                };
                if let Some(method) = self
                    .extensions
                    .get(&receiver_type)
                    .and_then(|e| e.methods.get(&member.text))
                    .cloned()
                {
                    (class_name.clone(), method, true)
                } else {
                    for argument in arguments {
                        self.check_expression(argument);
                    }
                    self.diagnostics.push(Diagnostic::error(
                        "S0058",
                        member.span,
                        format!(
                            "class `{class_name}` has no method or reflect method `{}`",
                            member.text
                        ),
                    ));
                    return Type::Error;
                }
            };
            if is_extension {
                let receiver_type = if class_name == "String" {
                    Type::String
                } else {
                    Type::Class(class_name.clone(), class_arguments.clone())
                };
                if let Some(info) = self
                    .deprecated_extension_methods
                    .get(&(receiver_type.clone(), member.text.clone()))
                    .cloned()
                {
                    self.report_deprecated(
                        "reflect method",
                        &receiver_type.display(),
                        member,
                        info,
                    );
                }
            } else if let Some(info) = self
                .deprecated_methods
                .get(&(method_owner.clone(), member.text.clone()))
                .cloned()
            {
                self.report_deprecated("method", &method_owner, member, info);
            }
            if !is_extension && !self.can_access(method.visibility, method.owner.as_deref()) {
                self.report_private("method", &method_owner, member);
                return Type::Error;
            }
            if !is_extension && method.is_static {
                self.diagnostics.push(Diagnostic::error(
                    "S0084",
                    member.span,
                    format!(
                        "static method `{}` must be called through class `{class_name}`",
                        member.text
                    ),
                ));
                return Type::Error;
            }
            self.check_arguments(
                &format!("{class_name}.{}", member.text),
                &method,
                arguments,
                span,
            );
            return substitute_type(
                &method.return_type,
                &self.classes[&class_name].type_parameters,
                &class_arguments,
            );
        }
        let Expression::Name(name) = callee else {
            let callee_type = self.check_expression(callee);
            if let Type::Function {
                return_type,
                parameters,
            } = callee_type
            {
                let info = FunctionInfo {
                    return_type: (*return_type).clone(),
                    parameters,
                    span,
                    builtin: false,
                    is_static: false,
                    visibility: Visibility::Public,
                    owner: None,
                    is_operator: false,
                };
                self.check_arguments("function value", &info, arguments, span);
                return *return_type;
            }
            if let Type::Class(class_name, class_arguments) = callee_type {
                if let Some(method) = self.lookup_method_in_hierarchy(&class_name, "call") {
                    if method.is_static {
                        self.diagnostics.push(Diagnostic::error(
                            "S0093",
                            span,
                            "callable instance method `call` cannot be static",
                        ));
                        return Type::Error;
                    }
                    if !self.can_access(method.visibility, method.owner.as_deref()) {
                        self.diagnostics.push(Diagnostic::error(
                            "S0094",
                            span,
                            format!("call method on `{class_name}` is not accessible"),
                        ));
                        return Type::Error;
                    }
                    self.check_arguments(&format!("{class_name}.call"), &method, arguments, span);
                    return substitute_type(
                        &method.return_type,
                        &self.classes[&class_name].type_parameters,
                        &class_arguments,
                    );
                }
                for argument in arguments {
                    self.check_expression(argument);
                }
                self.diagnostics.push(Diagnostic::error(
                    "S0030", span, format!("object of type `{class_name}` is not callable; define an instance method named `call`")));
                return Type::Error;
            }
            for argument in arguments {
                self.check_expression(argument);
            }
            self.diagnostics.push(Diagnostic::error(
                "S0030",
                span,
                "call target must be a function, constructor, method, or function value",
            ));
            return Type::Error;
        };
        if let Some(Type::Function {
            return_type,
            parameters,
        }) = self.lookup_variable_optional(name)
        {
            let info = FunctionInfo {
                return_type: (*return_type).clone(),
                parameters,
                span,
                builtin: false,
                is_static: false,
                visibility: Visibility::Public,
                owner: None,
                is_operator: false,
            };
            self.check_arguments(&name.text, &info, arguments, span);
            return *return_type;
        }
        if let Some(Type::Class(class_name, class_arguments)) = self.lookup_variable_optional(name)
        {
            if let Some(method) = self.lookup_method_in_hierarchy(&class_name, "call") {
                self.check_arguments(&format!("{class_name}.call"), &method, arguments, span);
                return substitute_type(
                    &method.return_type,
                    &self.classes[&class_name].type_parameters,
                    &class_arguments,
                );
            }
            for argument in arguments {
                self.check_expression(argument);
            }
            self.diagnostics.push(Diagnostic::error(
                "S0030", span, format!("object of type `{class_name}` is not callable; define an instance method named `call`")));
            return Type::Error;
        }
        if let Some(class) = self.classes.get(&name.text).cloned() {
            if class.constructor_visibilities.first().copied() == Some(Visibility::Private)
                && self.current_class.as_deref() != Some(name.text.as_str())
            {
                self.diagnostics.push(Diagnostic::error(
                    "S0086",
                    name.span,
                    format!(
                        "private constructor `{}` is only accessible within class `{}`",
                        name.text, name.text
                    ),
                ));
                for argument in arguments {
                    self.check_expression(argument);
                }
                return Type::Error;
            }
            let signature = class.constructors.first().cloned().unwrap_or_default();
            let info = FunctionInfo {
                return_type: Type::Class(name.text.clone(), Vec::new()),
                parameters: signature,
                span: class.span,
                builtin: false,
                is_static: false,
                visibility: Visibility::Public,
                owner: None,
                is_operator: false,
            };
            self.check_arguments(&name.text, &info, arguments, span);
            return Type::Class(name.text.clone(), Vec::new());
        }
        let Some(function) = self.functions.get(&name.text).cloned() else {
            for argument in arguments {
                self.check_expression(argument);
            }
            self.diagnostics.push(Diagnostic::error(
                "S0031",
                name.span,
                format!("undefined function `{}`", name.text),
            ));
            return Type::Error;
        };
        self.check_arguments(&name.text, &function, arguments, span);
        function.return_type
    }

    fn check_arguments(
        &mut self,
        name: &str,
        function: &FunctionInfo,
        arguments: &[Expression],
        span: Span,
    ) {
        if arguments.len() != function.parameters.len() {
            self.diagnostics.push(Diagnostic::error(
                "S0032",
                span,
                format!(
                    "function `{name}` expects {} argument(s), but {} were provided",
                    function.parameters.len(),
                    arguments.len()
                ),
            ));
        }
        for (index, argument) in arguments.iter().enumerate() {
            let actual = self.check_expression(argument);
            if let Some(expected) = function.parameters.get(index) {
                self.require_assignable(expected, &actual, argument.span());
            }
        }
    }

    fn require_bool(&mut self, expression: &Expression, context: &str) {
        let ty = self.check_expression(expression);
        if ty != Type::Bool && ty != Type::Error {
            self.diagnostics.push(Diagnostic::error(
                "S0040",
                expression.span(),
                format!("{context} must have type `bool`, found `{}`", ty.display()),
            ));
        }
    }

    fn lookup_variable_optional(&self, name: &Name) -> Option<Type> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(&name.text))
            .map(|v| v.ty.clone())
    }

    fn resolve_type(&mut self, ty: &TypeRef) -> Type {
        let base = match ty.name.text.as_str() {
            "int" => Type::Int,
            "double" => Type::Double,
            "bool" => Type::Bool,
            "char" => Type::Char,
            "String" => Type::String,
            "void" => Type::Void,
            "__Cell" => Type::Class("Object".into(), vec![]),
            "Function" if !ty.arguments.is_empty() => Type::Function {
                return_type: Box::new(self.resolve_type(&ty.arguments[0])),
                parameters: ty.arguments[1..]
                    .iter()
                    .map(|argument| self.resolve_type(argument))
                    .collect(),
            },
            name if self.classes.contains_key(name) => {
                let info = self.classes.get(name).cloned().expect("class exists");
                if ty.arguments.len() != info.type_parameters.len() {
                    self.diagnostics.push(Diagnostic::error(
                        "S0060",
                        ty.span,
                        format!(
                            "type `{name}` expects {} type argument(s), but {} were provided",
                            info.type_parameters.len(),
                            ty.arguments.len()
                        ),
                    ));
                }
                Type::Class(
                    name.to_owned(),
                    ty.arguments
                        .iter()
                        .map(|argument| self.resolve_type(argument))
                        .collect(),
                )
            }
            name if self
                .type_parameters
                .iter()
                .rev()
                .any(|scope| scope.contains_key(name)) =>
            {
                Type::TypeParameter(name.to_owned())
            }
            name => {
                self.diagnostics.push(Diagnostic::error(
                    "S0041",
                    ty.name.span,
                    format!("unknown type `{name}`"),
                ));
                Type::Error
            }
        };
        if ty.nullable && base != Type::Error && base != Type::Void {
            Type::Nullable(Box::new(base))
        } else {
            base
        }
    }

    fn declare_const_variable(&mut self, name: &Name, ty: Type, value: ConstValue) {
        let scope = self.scopes.last_mut().expect("variable scope exists");
        if let Some(previous) = scope.get(&name.text) {
            self.diagnostics.push(
                Diagnostic::error(
                    "S0042",
                    name.span,
                    format!("variable `{}` is already declared in this scope", name.text),
                )
                .with_secondary(previous.span, "first declaration is here"),
            );
            return;
        }
        scope.insert(
            name.text.clone(),
            VariableInfo {
                ty,
                mutable: false,
                constant: Some(value),
                span: name.span,
            },
        );
    }

    fn evaluate_constant(&self, expression: &Expression) -> Result<ConstValue, &'static str> {
        match expression {
            Expression::Integer { value, .. } => Ok(ConstValue::Int(*value)),
            Expression::Float { value, .. } => Ok(ConstValue::Double(*value)),
            Expression::Bool { value, .. } => Ok(ConstValue::Bool(*value)),
            Expression::Character { value, .. } => Ok(ConstValue::Char(*value)),
            Expression::String { value, .. } => Ok(ConstValue::String(value.clone())),
            Expression::Null { .. } => Ok(ConstValue::Null),
            Expression::Name(name) => self
                .find_variable(name)
                .and_then(|info| info.constant.clone())
                .ok_or("name does not refer to an earlier const variable"),
            Expression::Const { expression, .. } | Expression::Group { expression, .. } => {
                self.evaluate_constant(expression)
            }
            Expression::Call {
                callee, arguments, ..
            } => {
                let class_name = match callee.as_ref() {
                    Expression::Name(name) if self.classes.contains_key(&name.text) => &name.text,
                    _ => return Err("const call target is not a class constructor"),
                };
                let class = &self.classes[class_name];
                if class
                    .fields
                    .values()
                    .any(|field| !field.is_static && field.mutable)
                {
                    return Err("const constructor class has mutable instance fields");
                }
                for argument in arguments {
                    match argument {
                        Expression::NamedArgument { value, .. } => {
                            self.evaluate_constant(value)?;
                        }
                        value => {
                            self.evaluate_constant(value)?;
                        }
                    }
                }
                Ok(ConstValue::Object)
            }
            Expression::Unary {
                operator, operand, ..
            } => {
                let value = self.evaluate_constant(operand)?;
                match (operator, value) {
                    (UnaryOperator::Not, ConstValue::Bool(value)) => Ok(ConstValue::Bool(!value)),
                    (UnaryOperator::Negate, ConstValue::Int(value)) => value
                        .checked_neg()
                        .map(ConstValue::Int)
                        .ok_or("integer constant overflow"),
                    (UnaryOperator::Negate, ConstValue::Double(value)) => {
                        Ok(ConstValue::Double(-value))
                    }
                    (UnaryOperator::Positive, ConstValue::Int(value)) => Ok(ConstValue::Int(value)),
                    (UnaryOperator::Positive, ConstValue::Double(value)) => {
                        Ok(ConstValue::Double(value))
                    }
                    _ => Err("unsupported unary constant expression"),
                }
            }
            Expression::Binary {
                left,
                operator,
                right,
                ..
            } => {
                let left = self.evaluate_constant(left)?;
                if *operator == BinaryOperator::LogicalAnd {
                    return match left {
                        ConstValue::Bool(false) => Ok(ConstValue::Bool(false)),
                        ConstValue::Bool(true) => match self.evaluate_constant(right)? {
                            ConstValue::Bool(v) => Ok(ConstValue::Bool(v)),
                            _ => Err("logical constant operands must be bool"),
                        },
                        _ => Err("logical constant operands must be bool"),
                    };
                }
                if *operator == BinaryOperator::LogicalOr {
                    return match left {
                        ConstValue::Bool(true) => Ok(ConstValue::Bool(true)),
                        ConstValue::Bool(false) => match self.evaluate_constant(right)? {
                            ConstValue::Bool(v) => Ok(ConstValue::Bool(v)),
                            _ => Err("logical constant operands must be bool"),
                        },
                        _ => Err("logical constant operands must be bool"),
                    };
                }
                let right = self.evaluate_constant(right)?;
                eval_const_binary(left, *operator, right)
            }
            _ => Err("expression requires runtime evaluation"),
        }
    }

    fn declare_variable(&mut self, name: &Name, ty: Type, mutable: bool) {
        let scope = self.scopes.last_mut().expect("variable scope exists");
        if let Some(previous) = scope.get(&name.text) {
            self.diagnostics.push(
                Diagnostic::error(
                    "S0042",
                    name.span,
                    format!("variable `{}` is already declared in this scope", name.text),
                )
                .with_secondary(previous.span, "first declaration is here"),
            );
            return;
        }
        scope.insert(
            name.text.clone(),
            VariableInfo {
                ty,
                mutable,
                constant: None,
                span: name.span,
            },
        );
    }

    fn lookup_variable(&mut self, name: &Name) -> Type {
        match self.find_variable(name) {
            Some(variable) => variable.ty.clone(),
            None => {
                self.diagnostics.push(Diagnostic::error(
                    "S0025",
                    name.span,
                    format!("undefined variable `{}`", name.text),
                ));
                Type::Error
            }
        }
    }

    fn find_variable(&self, name: &Name) -> Option<&VariableInfo> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(&name.text))
    }

    fn is_assignable(&self, expected: &Type, actual: &Type) -> bool {
        if expected == &Type::Error || actual == &Type::Error || expected == actual {
            return true;
        }
        match (expected, actual) {
            (Type::Double, Type::Int) => true,
            (Type::Nullable(_), Type::Null) => true,
            (Type::Nullable(inner), value) => self.is_assignable(inner, value),
            // Bootstrap: allow any class type to accept null (implicit nullable)
            (Type::Class(_, _), Type::Null) => true,
            // Bootstrap: char and int are interchangeable for comparison/assignment
            (Type::Int, Type::Char) | (Type::Char, Type::Int) => true,
            (Type::Class(name, _), Type::String) if name == "Object" => true,
            (Type::Class(name, _), Type::Int | Type::Double | Type::Bool | Type::Char)
                if name == "Object" =>
            {
                true
            }
            (Type::Class(expected_name, _), Type::Class(actual_name, _)) => {
                if expected_name == "Object" {
                    return true;
                }
                // Bootstrap: List__Object (empty list []) is assignable to any List__X
                if actual_name == "List__Object" && expected_name.starts_with("List__") {
                    return true;
                }
                let mut stack = vec![actual_name.clone()];
                let mut visited = std::collections::HashSet::new();
                while let Some(name) = stack.pop() {
                    if !visited.insert(name.clone()) {
                        continue;
                    }
                    if &name == expected_name {
                        return true;
                    }
                    if let Some(info) = self.classes.get(&name) {
                        if let Some(parent) = &info.superclass {
                            stack.push(parent.clone());
                        }
                        stack.extend(info.interfaces.iter().cloned());
                    }
                }
                false
            }
            _ => false,
        }
    }

    fn require_assignable(&mut self, expected: &Type, actual: &Type, span: Span) {
        if !self.is_assignable(expected, actual) {
            self.diagnostics.push(Diagnostic::error(
                "S0043",
                span,
                format!(
                    "expected `{}`, found `{}`",
                    expected.display(),
                    actual.display()
                ),
            ));
        }
    }

    fn type_error(&mut self, span: Span, message: &str, actual: &Type) {
        self.diagnostics.push(Diagnostic::error(
            "S0044",
            span,
            format!("{message}; found `{}`", actual.display()),
        ));
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }
    fn pop_scope(&mut self) {
        self.scopes.pop();
    }
}

