impl Checker {fn collect_classes(&mut self, unit: &CompilationUnit) {
        // Reserve all class names first so fields can refer to later classes.
        for declaration in &unit.declarations {
            if let Declaration::Class(class) = declaration {
                if self.classes.contains_key(&class.name.text) {
                    self.diagnostics.push(Diagnostic::error(
                        "S0050",
                        class.name.span,
                        format!("class `{}` is already declared", class.name.text),
                    ));
                } else {
                    self.classes.insert(
                        class.name.text.clone(),
                        ClassInfo {
                            is_final: class.is_final,
                            superclass: class
                                .superclass
                                .as_ref()
                                .map(|ty| ty.name.text.clone())
                                .or_else(|| {
                                    (class.name.text != "Object").then(|| "Object".to_owned())
                                }),
                            interfaces: class
                                .interfaces
                                .iter()
                                .map(|ty| ty.name.text.clone())
                                .collect(),
                            type_parameters: class
                                .type_parameters
                                .iter()
                                .map(|value| value.text.clone())
                                .collect(),
                            fields: HashMap::new(),
                            methods: HashMap::new(),
                            constructors: Vec::new(),
                            constructor_visibilities: Vec::new(),
                            span: class.name.span,
                        },
                    );
                }
            }
        }
        for declaration in &unit.declarations {
            let Declaration::Class(class) = declaration else {
                continue;
            };
            self.type_parameters.push(
                class
                    .type_parameters
                    .iter()
                    .map(|p| (p.text.clone(), Type::TypeParameter(p.text.clone())))
                    .collect(),
            );
            let mut fields = HashMap::new();
            if class.name.text.starts_with("List__") {
                let element = prelude_mangled_type(class.name.text.strip_prefix("List__").unwrap_or(class.name.text.as_str()));
                let builtin_span = class.name.span;
                let mut methods = HashMap::new();
                methods.insert(
                    "add".into(),
                    FunctionInfo {
                        return_type: Type::Void,
                        parameters: vec![element.clone()],
                        span: builtin_span,
                        builtin: true,
                        is_static: false,
                        visibility: Visibility::Public,
                        owner: None,
                        is_operator: false,
                    },
                );
                methods.insert(
                    "contains".into(),
                    FunctionInfo {
                        return_type: Type::Bool,
                        parameters: vec![element],
                        span: builtin_span,
                        builtin: true,
                        is_static: false,
                        visibility: Visibility::Public,
                        owner: None,
                        is_operator: false,
                    },
                );
                if let Some(info) = self.classes.get_mut(&class.name.text) {
                    info.fields.insert(
                        "length".into(),
                        FieldInfo {
                            ty: Type::Int,
                            mutable: false,
                            is_static: false,
                            visibility: Visibility::Public,
                            owner: None,
                            is_getter: false,
                            span: builtin_span,
                        },
                    );
                    info.fields.insert(
                        "isEmpty".into(),
                        FieldInfo {
                            ty: Type::Bool,
                            mutable: false,
                            is_static: false,
                            visibility: Visibility::Public,
                            owner: None,
                            is_getter: false,
                            span: builtin_span,
                        },
                    );
                    info.methods = methods;
                    info.constructors = vec![vec![]];
                    info.constructor_visibilities = vec![Visibility::Public];
                }
            }
            for field in &class.fields {
                if let Some(info) = deprecation_info(&field.annotations) {
                    self.deprecated_fields
                        .insert((class.name.text.clone(), field.name.text.clone()), info);
                }
                let ty = self.resolve_type(&field.ty);
                if let Some(previous) = fields.insert(
                    field.name.text.clone(),
                    FieldInfo {
                        ty,
                        mutable: field.binding == BindingKind::Mutable,
                        is_static: field.is_static,
                        is_getter: field.is_getter,
                        visibility: field.visibility,
                        owner: Some(class.name.text.clone()),
                        span: field.name.span,
                    },
                ) {
                    self.diagnostics.push(
                        Diagnostic::error(
                            "S0051",
                            field.name.span,
                            format!("field `{}` is already declared", field.name.text),
                        )
                        .with_secondary(previous.span, "first field is here"),
                    );
                }
            }
            let mut methods = HashMap::new();
            for method in &class.methods {
                if let Some(info) = deprecation_info(&method.annotations) {
                    self.deprecated_methods.insert(
                        (class.name.text.clone(), method.function.name.text.clone()),
                        info,
                    );
                }
                let info = FunctionInfo {
                    return_type: self.resolve_type(&method.function.return_type),
                    parameters: method
                        .function
                        .parameters
                        .iter()
                        .map(|parameter| self.resolve_type(&parameter.ty))
                        .collect(),
                    span: method.function.name.span,
                    builtin: false,
                    is_static: method.is_static,
                    visibility: method.visibility,
                    owner: Some(class.name.text.clone()),
                    is_operator: method
                        .annotations
                        .iter()
                        .any(|annotation| annotation.name.text == "operator"),
                };
                if let Some(previous) = methods.insert(method.function.name.text.clone(), info) {
                    self.diagnostics.push(
                        Diagnostic::error(
                            "S0052",
                            method.function.name.span,
                            format!("method `{}` is already declared", method.function.name.text),
                        )
                        .with_secondary(previous.span, "first method is here"),
                    );
                }
            }
            let constructors = class
                .constructors
                .iter()
                .map(|constructor| {
                    constructor
                        .parameters
                        .iter()
                        .map(|parameter| match parameter {
                            ConstructorParameter::Value(parameter) => {
                                self.resolve_type(&parameter.ty)
                            }
                            ConstructorParameter::Field { name, .. } => fields
                                .get(&name.text)
                                .map(|field| field.ty.clone())
                                .unwrap_or_else(|| {
                                    self.diagnostics.push(Diagnostic::error(
                                        "S0053",
                                        name.span,
                                        format!(
                                            "unknown field `{}` in constructor parameter",
                                            name.text
                                        ),
                                    ));
                                    Type::Error
                                }),
                        })
                        .collect()
                })
                .collect();
            self.type_parameters.pop();
            if let Some(info) = self.classes.get_mut(&class.name.text) {
                info.fields = fields;
                info.methods = methods;
                info.constructors = constructors;
                info.constructor_visibilities = class
                    .constructors
                    .iter()
                    .map(|constructor| constructor.visibility)
                    .collect();
                if class.name.text.starts_with("List__") {
                    let element =
                        prelude_mangled_type(class.name.text.strip_prefix("List__").unwrap_or(class.name.text.as_str()));
                    let builtin_span = class.name.span;
                    info.fields.insert(
                        "length".into(),
                        FieldInfo {
                            ty: Type::Int,
                            mutable: false,
                            is_static: false,
                            visibility: Visibility::Public,
                            owner: None,
                            is_getter: false,
                            span: builtin_span,
                        },
                    );
                    info.fields.insert(
                        "isEmpty".into(),
                        FieldInfo {
                            ty: Type::Bool,
                            mutable: false,
                            is_static: false,
                            visibility: Visibility::Public,
                            owner: None,
                            is_getter: false,
                            span: builtin_span,
                        },
                    );
                    info.methods.insert(
                        "add".into(),
                        FunctionInfo {
                            return_type: Type::Void,
                            parameters: vec![element.clone()],
                            span: builtin_span,
                            builtin: true,
                            is_static: false,
                            visibility: Visibility::Public,
                            owner: None,
                            is_operator: false,
                        },
                    );
                    info.methods.insert(
                        "remove".into(),
                        FunctionInfo {
                            return_type: Type::Bool,
                            parameters: vec![element.clone()],
                            span: builtin_span,
                            builtin: true,
                            is_static: false,
                            visibility: Visibility::Public,
                            owner: None,
                            is_operator: false,
                        },
                    );
                    info.methods.insert(
                        "contains".into(),
                        FunctionInfo {
                            return_type: Type::Bool,
                            parameters: vec![element],
                            span: builtin_span,
                            builtin: true,
                            is_static: false,
                            visibility: Visibility::Public,
                            owner: None,
                            is_operator: false,
                        },
                    );
                    let suffix = class.name.text.strip_prefix("List__").unwrap_or(class.name.text.as_str());
                    info.methods.insert(
                        "iterator".into(),
                        FunctionInfo {
                            return_type: Type::Class(format!("Iterator__{suffix}"), vec![]),
                            parameters: vec![],
                            span: builtin_span,
                            builtin: true,
                            is_static: false,
                            visibility: Visibility::Public,
                            owner: None,
                            is_operator: false,
                        },
                    );
                    info.constructors = vec![vec![]];
                    info.constructor_visibilities = vec![Visibility::Public];
                } else if class.name.text.starts_with("Map__") {
                    let suffix = class.name.text.strip_prefix("Map__").unwrap_or(class.name.text.as_str());
                    let mut parts = suffix.splitn(2, "__");
                    let key = prelude_mangled_type(parts.next().unwrap_or("Object"));
                    let value = prelude_mangled_type(parts.next().unwrap_or("Object"));
                    let builtin_span = class.name.span;
                    info.fields.insert(
                        "length".into(),
                        FieldInfo {
                            ty: Type::Int,
                            mutable: false,
                            is_static: false,
                            visibility: Visibility::Public,
                            owner: None,
                            is_getter: false,
                            span: builtin_span,
                        },
                    );
                    info.fields.insert(
                        "isEmpty".into(),
                        FieldInfo {
                            ty: Type::Bool,
                            mutable: false,
                            is_static: false,
                            visibility: Visibility::Public,
                            owner: None,
                            is_getter: false,
                            span: builtin_span,
                        },
                    );
                    info.methods.insert(
                        "containsKey".into(),
                        FunctionInfo {
                            return_type: Type::Bool,
                            parameters: vec![key.clone()],
                            span: builtin_span,
                            builtin: true,
                            is_static: false,
                            visibility: Visibility::Public,
                            owner: None,
                            is_operator: false,
                        },
                    );
                    info.methods.insert(
                        "remove".into(),
                        FunctionInfo {
                            return_type: Type::Bool,
                            parameters: vec![key.clone()],
                            span: builtin_span,
                            builtin: true,
                            is_static: false,
                            visibility: Visibility::Public,
                            owner: None,
                            is_operator: false,
                        },
                    );
                    let key_name = type_mangle_name(&key);
                    let value_name = type_mangle_name(&value);
                    for (name, ty) in [
                        ("keys", Type::Class(format!("List__{key_name}"), vec![])),
                        ("values", Type::Class(format!("List__{value_name}"), vec![])),
                    ] {
                        info.fields.insert(
                            name.into(),
                            FieldInfo {
                                ty,
                                mutable: false,
                                is_static: false,
                                visibility: Visibility::Public,
                                owner: None,
                                is_getter: true,
                                span: builtin_span,
                            },
                        );
                    }
                    info.constructors = vec![vec![]];
                    info.constructor_visibilities = vec![Visibility::Public];
                } else if class.name.text.starts_with("Set__") {
                    let element = prelude_mangled_type(class.name.text.trim_start_matches("Set__"));
                    let builtin_span = class.name.span;
                    info.fields.insert(
                        "length".into(),
                        FieldInfo {
                            ty: Type::Int,
                            mutable: false,
                            is_static: false,
                            visibility: Visibility::Public,
                            owner: None,
                            is_getter: false,
                            span: builtin_span,
                        },
                    );
                    info.fields.insert(
                        "isEmpty".into(),
                        FieldInfo {
                            ty: Type::Bool,
                            mutable: false,
                            is_static: false,
                            visibility: Visibility::Public,
                            owner: None,
                            is_getter: false,
                            span: builtin_span,
                        },
                    );
                    for method in ["add", "contains", "remove"] {
                        info.methods.insert(
                            method.into(),
                            FunctionInfo {
                                return_type: Type::Bool,
                                parameters: vec![element.clone()],
                                span: builtin_span,
                                builtin: true,
                                is_static: false,
                                visibility: Visibility::Public,
                                owner: None,
                                is_operator: false,
                            },
                        );
                    }
                    let suffix = class.name.text.trim_start_matches("Set__");
                    info.methods.insert(
                        "iterator".into(),
                        FunctionInfo {
                            return_type: Type::Class(format!("Iterator__{suffix}"), vec![]),
                            parameters: vec![],
                            span: builtin_span,
                            builtin: true,
                            is_static: false,
                            visibility: Visibility::Public,
                            owner: None,
                            is_operator: false,
                        },
                    );
                    info.constructors = vec![vec![]];
                    info.constructor_visibilities = vec![Visibility::Public];
                } else if class.name.text.starts_with("Iterable__") {
                    let suffix = class.name.text.trim_start_matches("Iterable__");
                    let builtin_span = class.name.span;
                    info.methods.insert(
                        "iterator".into(),
                        FunctionInfo {
                            return_type: Type::Class(format!("Iterator__{suffix}"), vec![]),
                            parameters: vec![],
                            span: builtin_span,
                            builtin: true,
                            is_static: false,
                            visibility: Visibility::Public,
                            owner: None,
                            is_operator: false,
                        },
                    );
                } else if class.name.text.starts_with("Iterator__") {
                    let element =
                        prelude_mangled_type(class.name.text.trim_start_matches("Iterator__"));
                    let builtin_span = class.name.span;
                    info.fields.insert(
                        "current".into(),
                        FieldInfo {
                            ty: element,
                            mutable: false,
                            is_static: false,
                            visibility: Visibility::Public,
                            owner: None,
                            is_getter: false,
                            span: builtin_span,
                        },
                    );
                    info.methods.insert(
                        "moveNext".into(),
                        FunctionInfo {
                            return_type: Type::Bool,
                            parameters: vec![],
                            span: builtin_span,
                            builtin: true,
                            is_static: false,
                            visibility: Visibility::Public,
                            owner: None,
                            is_operator: false,
                        },
                    );
                    info.methods.insert(
                        "close".into(),
                        FunctionInfo {
                            return_type: Type::Void,
                            parameters: vec![],
                            span: builtin_span,
                            builtin: true,
                            is_static: false,
                            visibility: Visibility::Public,
                            owner: None,
                            is_operator: false,
                        },
                    );
                }
            }
        }
    }

    fn collect_extensions(&mut self, unit: &CompilationUnit) {
        for declaration in &unit.declarations {
            let Declaration::Extension(extension) = declaration else {
                continue;
            };
            let target = self.resolve_type(&extension.target);
            for field in &extension.fields {
                if let Some(info) = deprecation_info(&field.annotations) {
                    self.deprecated_extension_fields
                        .insert((target.clone(), field.name.text.clone()), info);
                }
                if !field.is_getter {
                    self.diagnostics.push(Diagnostic::error(
                        "S0088",
                        field.span,
                        "reflect declarations may only declare computed getters, not stored fields",
                    ));
                    continue;
                }
                let info = FieldInfo {
                    ty: self.resolve_type(&field.ty),
                    mutable: false,
                    is_static: false,
                    is_getter: true,
                    visibility: Visibility::Public,
                    owner: None,
                    span: field.name.span,
                };
                if let Some(previous) = self
                    .extensions
                    .entry(target.clone())
                    .or_default()
                    .fields
                    .insert(field.name.text.clone(), info)
                {
                    self.diagnostics.push(
                        Diagnostic::error(
                            "S0089",
                            field.name.span,
                            format!(
                                "ambiguous reflect getter `{}` for `{}`",
                                field.name.text,
                                target.display()
                            ),
                        )
                        .with_secondary(previous.span, "first reflect getter is here"),
                    );
                }
            }
            for method in &extension.methods {
                if let Some(info) = deprecation_info(&method.annotations) {
                    self.deprecated_extension_methods
                        .insert((target.clone(), method.function.name.text.clone()), info);
                }
                let info = FunctionInfo {
                    return_type: self.resolve_type(&method.function.return_type),
                    parameters: method
                        .function
                        .parameters
                        .iter()
                        .map(|p| self.resolve_type(&p.ty))
                        .collect(),
                    span: method.function.name.span,
                    builtin: false,
                    is_static: false,
                    visibility: Visibility::Public,
                    owner: None,
                    is_operator: false,
                };
                if let Some(previous) = self
                    .extensions
                    .entry(target.clone())
                    .or_default()
                    .methods
                    .insert(method.function.name.text.clone(), info)
                {
                    self.diagnostics.push(
                        Diagnostic::error(
                            "S0089",
                            method.function.name.span,
                            format!(
                                "ambiguous reflect method `{}` for `{}`",
                                method.function.name.text,
                                target.display()
                            ),
                        )
                        .with_secondary(previous.span, "first reflect method is here"),
                    );
                }
            }
        }
    }

    fn check_extension(&mut self, extension: &ExtensionDeclaration) {
        let target = self.resolve_type(&extension.target);
        self.current_class = None;
        for field in &extension.fields {
            if field
                .annotations
                .iter()
                .any(|annotation| annotation.name.text == "operator")
            {
                self.diagnostics.push(Diagnostic::error(
                    "S0093",
                    field.name.span,
                    "@operator is not allowed on reflect members",
                ));
            }
            if !field.is_getter {
                continue;
            }
            self.current_return_type = self.resolve_type(&field.ty);
            self.scopes.clear();
            self.push_scope();
            self.declare_variable(
                &Name {
                    text: "this".into(),
                    span: field.span,
                },
                target.clone(),
                false,
            );
            if let Some(initializer) = &field.initializer {
                let actual = self.check_expression(initializer);
                let expected = self.resolve_type(&field.ty);
                self.require_assignable(&expected, &actual, initializer.span());
            }
            self.pop_scope();
        }
        for method in &extension.methods {
            if method
                .annotations
                .iter()
                .any(|annotation| annotation.name.text == "operator")
            {
                self.diagnostics.push(Diagnostic::error(
                    "S0093",
                    method.function.name.span,
                    "@operator is not allowed on reflect members",
                ));
            }
            let declared_return = self.resolve_type(&method.function.return_type);
            self.configure_function_mode(
                method.function.mode,
                &declared_return,
                method.function.return_type.span,
            );
            self.scopes.clear();
            self.push_scope();
            self.declare_variable(
                &Name {
                    text: "this".into(),
                    span: method.function.span,
                },
                target.clone(),
                false,
            );
            for parameter in &method.function.parameters {
                let ty = self.resolve_type(&parameter.ty);
                self.declare_variable(&parameter.name, ty, true);
            }
            self.check_block_contents(&method.function.body);
            if matches!(
                method.function.mode,
                FunctionMode::Sync | FunctionMode::Async
            ) && self.current_return_type != Type::Void
                && !block_definitely_returns(&method.function.body)
            {
                self.diagnostics.push(Diagnostic::error(
                    "S0054",
                    method.function.name.span,
                    format!(
                        "reflect method `{}` may finish without returning `{}`",
                        method.function.name.text,
                        self.current_return_type.display()
                    ),
                ));
            }
            self.pop_scope();
        }
    }

    fn check_class(&mut self, class: &ClassDeclaration) {
        self.current_class = Some(class.name.text.clone());
        self.type_parameters.push(
            class
                .type_parameters
                .iter()
                .map(|p| (p.text.clone(), Type::TypeParameter(p.text.clone())))
                .collect(),
        );
        for field in &class.fields {
            if let Some(initializer) = &field.initializer {
                let actual = self.check_expression(initializer);
                let expected = self.resolve_type(&field.ty);
                self.require_assignable(&expected, &actual, initializer.span());
            }
        }
        for constructor in &class.constructors {
            self.current_return_type = Type::Void;
            self.current_function_mode = FunctionMode::Sync;
            self.current_yield_type = None;
            self.scopes.clear();
            self.push_scope();
            self.declare_variable(
                &Name {
                    text: "this".into(),
                    span: constructor.span,
                },
                Type::Class(
                    class.name.text.clone(),
                    class
                        .type_parameters
                        .iter()
                        .map(|p| Type::TypeParameter(p.text.clone()))
                        .collect(),
                ),
                false,
            );
            for parameter in &constructor.parameters {
                match parameter {
                    ConstructorParameter::Value(parameter) => {
                        let ty = self.resolve_type(&parameter.ty);
                        self.declare_variable(&parameter.name, ty, true);
                    }
                    ConstructorParameter::Field { name, .. } => {
                        let ty = self
                            .classes
                            .get(&class.name.text)
                            .and_then(|info| info.fields.get(&name.text))
                            .map(|field| field.ty.clone())
                            .unwrap_or(Type::Error);
                        self.declare_variable(name, ty, true);
                    }
                }
            }
            if let Some(parent_name) = class.superclass.as_ref().map(|ty| ty.name.text.clone()) {
                let parent_ctors = self
                    .classes
                    .get(&parent_name)
                    .map(|info| info.constructors.clone())
                    .unwrap_or_default();
                let supplied = constructor
                    .super_arguments
                    .as_ref()
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let actual = supplied
                    .iter()
                    .map(|value| self.check_expression(value))
                    .collect::<Vec<_>>();
                let matches = parent_ctors.iter().any(|expected| {
                    expected.len() == actual.len()
                        && expected
                            .iter()
                            .zip(&actual)
                            .all(|(e, a)| self.is_assignable(e, a))
                });
                if !matches {
                    self.diagnostics.push(Diagnostic::error(
                        "S0079",
                        constructor.span,
                        format!(
                            "super constructor of `{parent_name}` does not accept {} argument(s)",
                            actual.len()
                        ),
                    ));
                }
            } else if constructor.super_arguments.is_some() {
                self.diagnostics.push(Diagnostic::error(
                    "S0080",
                    constructor.span,
                    "class without a superclass cannot call `super(...)`",
                ));
            }
            self.check_block_contents(&constructor.body);
            self.pop_scope();
        }
        for method in &class.methods {
            let declared_return = self.resolve_type(&method.function.return_type);
            self.configure_function_mode(
                method.function.mode,
                &declared_return,
                method.function.return_type.span,
            );
            self.scopes.clear();
            self.push_scope();
            if !method.is_static {
                self.declare_variable(
                    &Name {
                        text: "this".into(),
                        span: method.function.span,
                    },
                    Type::Class(
                        class.name.text.clone(),
                        class
                            .type_parameters
                            .iter()
                            .map(|p| Type::TypeParameter(p.text.clone()))
                            .collect(),
                    ),
                    false,
                );
            }
            for parameter in &method.function.parameters {
                let ty = self.resolve_type(&parameter.ty);
                self.declare_variable(&parameter.name, ty, true);
            }
            self.check_block_contents(&method.function.body);
            if matches!(
                method.function.mode,
                FunctionMode::Sync | FunctionMode::Async
            ) && self.current_return_type != Type::Void
                && !method.function.body.statements.is_empty()
                && !block_definitely_returns(&method.function.body)
            {
                self.diagnostics.push(Diagnostic::error(
                    "S0054",
                    method.function.name.span,
                    format!(
                        "method `{}` may finish without returning `{}`",
                        method.function.name.text,
                        self.current_return_type.display()
                    ),
                ));
            }
            self.pop_scope();
        }
        self.type_parameters.pop();
        self.current_class = None;
    }

    fn validate_class_contracts(&mut self, unit: &CompilationUnit) {
        for name in self.classes.keys().cloned().collect::<Vec<_>>() {
            let mut seen = Vec::new();
            let mut current = Some(name.clone());
            while let Some(value) = current {
                if let Some(position) = seen.iter().position(|item| item == &value) {
                    let mut cycle = seen[position..].to_vec();
                    cycle.push(value.clone());
                    self.diagnostics.push(Diagnostic::error(
                        "S0078",
                        self.classes[&name].span,
                        format!("inheritance cycle: {}", cycle.join(" -> ")),
                    ));
                    break;
                }
                seen.push(value.clone());
                current = self
                    .classes
                    .get(&value)
                    .and_then(|info| info.superclass.clone());
            }
        }
        for declaration in &unit.declarations {
            let Declaration::Class(class) = declaration else {
                continue;
            };
            if let Some(parent) = &class.superclass {
                match self.classes.get(&parent.name.text) {
                    None => self.diagnostics.push(Diagnostic::error(
                        "S0070",
                        parent.span,
                        format!("unknown superclass `{}`", parent.name.text),
                    )),
                    Some(info) if info.is_final => self.diagnostics.push(Diagnostic::error(
                        "S0071",
                        parent.span,
                        format!("final class `{}` cannot be inherited", parent.name.text),
                    )),
                    _ => {}
                }
            }
            let own = self.classes.get(&class.name.text).cloned();
            for method in &class.methods {
                let marked_override = method
                    .annotations
                    .iter()
                    .any(|value| value.name.text == "override");
                let marked_operator = method
                    .annotations
                    .iter()
                    .any(|value| value.name.text == "operator");
                if marked_operator {
                    let name = method.function.name.text.as_str();
                    if operator_kind(name).is_none() {
                        self.diagnostics.push(Diagnostic::error(
                            "S0090",
                            method.function.name.span,
                            format!("unsupported @operator method `{name}`"),
                        ));
                    }
                    let expected_parameters = if name == "__set__" { 2 } else { 1 };
                    if method.is_static || method.function.parameters.len() != expected_parameters {
                        self.diagnostics.push(Diagnostic::error(
                            "S0091",
                            method.function.name.span,
                            format!(
                                "@operator method `{name}` must be an instance method with exactly {expected_parameters} parameter(s)"
                            ),
                        ));
                    }
                    if name == "__set__"
                        && self.resolve_type(&method.function.return_type) != Type::Void
                    {
                        self.diagnostics.push(Diagnostic::error(
                            "S0093",
                            method.function.return_type.span,
                            "@operator method `__set__` must return `void`",
                        ));
                    }
                    if is_comparison_operator_name(name)
                        && self.resolve_type(&method.function.return_type) != Type::Bool
                    {
                        self.diagnostics.push(Diagnostic::error(
                            "S0092",
                            method.function.return_type.span,
                            "comparison @operator methods must return `bool`",
                        ));
                    }
                }
                let inherited = self
                    .classes
                    .get(&class.name.text)
                    .and_then(|info| info.superclass.as_ref())
                    .and_then(|parent| {
                        self.lookup_method_in_hierarchy(parent, &method.function.name.text)
                    });
                if marked_override && inherited.is_none() {
                    self.diagnostics.push(Diagnostic::error(
                        "S0072",
                        method.function.name.span,
                        format!(
                            "method `{}` is marked @override but no superclass method exists",
                            method.function.name.text
                        ),
                    ));
                }
                if let Some(parent_method) = inherited {
                    if parent_method.parameters
                        != method
                            .function
                            .parameters
                            .iter()
                            .map(|p| self.resolve_type(&p.ty))
                            .collect::<Vec<_>>()
                        || parent_method.return_type
                            != self.resolve_type(&method.function.return_type)
                    {
                        self.diagnostics.push(Diagnostic::error(
                            "S0073",
                            method.function.name.span,
                            format!(
                                "override of `{}` has an incompatible signature",
                                method.function.name.text
                            ),
                        ));
                    }
                }
            }
            if let Some(own) = own {
                for interface in &class.interfaces {
                    let Some(contract) = self.classes.get(&interface.name.text).cloned() else {
                        self.diagnostics.push(Diagnostic::error(
                            "S0074",
                            interface.span,
                            format!("unknown interface `{}`", interface.name.text),
                        ));
                        continue;
                    };
                    for (name, required) in contract.methods {
                        let implementation = own.methods.get(&name).cloned().or_else(|| {
                            class
                                .superclass
                                .as_ref()
                                .and_then(|p| self.lookup_method_in_hierarchy(&p.name.text, &name))
                        });
                        match implementation {
                            None => self.diagnostics.push(Diagnostic::error("S0075", class.name.span, format!("class `{}` does not implement `{}.{name}`", class.name.text, interface.name.text))),
                            Some(actual) if actual.parameters != required.parameters || actual.return_type != required.return_type => self.diagnostics.push(Diagnostic::error("S0076", class.name.span, format!("implementation of `{}.{name}` has an incompatible signature", interface.name.text))),
                            _ => {}
                        }
                    }
                }
            }
        }
    }

    fn lookup_method_in_hierarchy(&self, class_name: &str, method: &str) -> Option<FunctionInfo> {
        let mut current = Some(class_name.to_owned());
        while let Some(name) = current {
            let class = self.classes.get(&name)?;
            if let Some(value) = class.methods.get(method) {
                return Some(value.clone());
            }
            current = class.superclass.clone();
        }
        None
    }

    fn lookup_operator_method(&self, class_name: &str, method: &str) -> Option<FunctionInfo> {
        let mut current = Some(class_name.to_owned());
        while let Some(name) = current {
            let class = self.classes.get(&name)?;
            if let Some(value) = class.methods.get(method).filter(|value| value.is_operator) {
                return Some(value.clone());
            }
            current = class.superclass.clone();
        }
        None
    }

    }

