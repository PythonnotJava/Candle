impl Checker {
    fn validate_operator(&mut self, method: &MethodDeclaration) {
        let f = &method.function;
        let name = f.name.text.as_str();
        let Some(arity) = magic::arity(name) else {
            self.diagnostics.push(Diagnostic::error(
                "S0090",
                f.name.span,
                format!("unsupported @operator method `{name}`"),
            ));
            return;
        };
        if method.is_static
            || method.visibility != Visibility::Public
            || (name != "__call__" && f.mode != FunctionMode::Sync)
        {
            self.diagnostics.push(Diagnostic::error(
                "S0091", f.name.span,
                format!("@operator `{name}` requires a public instance method (synchronous except __call__)"),
            ));
        }
        if let magic::Arity::Exact(n) = arity {
            if f.parameters.len() != n
                || f.parameters
                    .iter()
                    .any(|p| p.named || p.default_value.is_some())
            {
                self.diagnostics.push(Diagnostic::error(
                    "S0091",
                    f.name.span,
                    format!("@operator method `{name}` requires {n} positional parameter(s)"),
                ));
            }
        }
        if name == "__format__"
            && f.parameters
                .first()
                .is_some_and(|p| p.ty.name.text != "String" || p.ty.nullable)
        {
            self.diagnostics.push(Diagnostic::error(
                "S0091",
                f.name.span,
                "__format__ expects a String format specification",
            ));
        }
        let expected = match name {
            "__set__" => Some("void"),
            "__len__" | "__int__" | "__hash__" => Some("int"),
            "__double__" => Some("double"),
            "__contains__" | "__bool__" => Some("bool"),
            "__str__" | "__repr__" | "__format__" => Some("String"),
            _ => None,
        };
        let ty = &f.return_type;
        if let Some(value) = expected {
            if ty.name.text != value || ty.nullable || !ty.arguments.is_empty() {
                let code = if name == "__set__" { "S0093" } else { "S0092" };
                self.diagnostics.push(Diagnostic::error(
                    code,
                    ty.span,
                    format!("@operator method `{name}` must return `{value}`"),
                ));
            }
        } else if ty.name.text == "void" && name != "__call__" {
            self.diagnostics.push(Diagnostic::error(
                "S0092",
                ty.span,
                format!("@operator method `{name}` must return a value"),
            ));
        }
    }

    fn magic_method(&self, ty: &Type, name: &str) -> Option<FunctionInfo> {
        let Type::Class(class, args) = ty else {
            return None;
        };
        let mut method = self.lookup_operator_method(class, name)?;
        if !args.is_empty() {
            let params = &self.classes.get(class)?.type_parameters;
            for arg in &mut method.parameters {
                *arg = substitute_type(arg, params, args);
            }
            method.return_type = substitute_type(&method.return_type, params, args);
        }
        Some(method)
    }

    fn binary_overload(
        &mut self,
        left: &Type,
        op: BinaryOperator,
        right: &Type,
        span: Span,
    ) -> Option<Type> {
        use BinaryOperator::*;
        let direct = magic::binary(op)?;
        let reflected = magic::reflected(op)?;
        let equality = matches!(op, Equal | NotEqual);
        if equality && (left == &Type::Null || right == &Type::Null) {
            return None;
        }
        // Class references have the same representation for C and C?.
        // Equality checks for null before dispatch. A non-boolean result
        // cannot also represent that null case, so require explicit unwrap.
        let has_nullable = matches!(left, Type::Nullable(_)) || matches!(right, Type::Nullable(_));
        fn class_inner(ty: &Type) -> &Type {
            match ty {
                Type::Nullable(inner) if matches!(**inner, Type::Class(_, _)) => inner,
                _ => ty,
            }
        }
        let (left, right) = if equality && has_nullable {
            (class_inner(left), class_inner(right))
        } else {
            (left, right)
        };
        let mut mismatch = None;
        for (receiver, method_name, argument) in [(left, direct, right), (right, reflected, left)] {
            if let Some(method) = self.magic_method(receiver, method_name) {
                if let [expected] = method.parameters.as_slice() {
                    if self.is_assignable(expected, argument) {
                        if equality && method.return_type != Type::Bool && has_nullable {
                            self.diagnostics.push(Diagnostic::error(
                                "S0092",
                                span,
                                "unwrap the nullable operand before a symbolic comparison",
                            ));
                            return Some(Type::Error);
                        }
                        return Some(method.return_type);
                    }
                    mismatch.get_or_insert((expected.clone(), argument));
                }
            }
        }
        if let Some(other) = magic::complement(op) {
            for (receiver, argument) in [(left, right), (right, left)] {
                if let Some(method) = self.magic_method(receiver, other) {
                    if method.return_type == Type::Bool
                        && method
                            .parameters
                            .first()
                            .is_some_and(|p| self.is_assignable(p, argument))
                    {
                        return Some(Type::Bool);
                    }
                }
            }
        }
        if let Some((expected, actual)) = mismatch {
            self.require_assignable(&expected, actual, span);
            return Some(Type::Error);
        }
        None
    }

    fn check_write(
        &mut self,
        target: &Type,
        op: AssignmentOperator,
        value: &Expression,
        span: Span,
    ) {
        let actual = self.check_expression(value);
        if op == AssignmentOperator::Assign {
            self.require_assignable(target, &actual, value.span());
            return;
        }
        if op == AssignmentOperator::NullCoalesce {
            let expected = match target {
                Type::Nullable(inner) => inner.as_ref(),
                Type::Null => &actual,
                other => other,
            };
            self.require_assignable(expected, &actual, value.span());
            return;
        }
        let binary = magic::assignment(op).expect("compound operator");
        if let Some(method) = self.magic_method(target, magic::inplace(op).unwrap()) {
            if method
                .parameters
                .first()
                .is_some_and(|p| self.is_assignable(p, &actual))
            {
                self.require_assignable(target, &method.return_type, span);
                return;
            }
        }
        if let Some(ty) = self.binary_overload(target, binary, &actual, span) {
            self.require_assignable(target, &ty, span);
            return;
        }
        use BinaryOperator::*;
        if matches!(
            binary,
            BitwiseAnd | BitwiseOr | BitwiseXor | ShiftLeft | ShiftRight | UnsignedShiftRight
        ) {
            if target != &Type::Int || actual != Type::Int {
                self.diagnostics.push(Diagnostic::error(
                    "S0096",
                    span,
                    "bitwise compound assignment needs integers or an overload",
                ));
            }
        } else if !(target.is_numeric() && actual.is_numeric()) {
            self.diagnostics.push(Diagnostic::error(
                "S0027",
                span,
                "compound assignment needs numeric operands or an overload",
            ));
        } else {
            self.require_assignable(target, &actual, value.span());
        }
    }

    fn check_mutating_operand(
        &mut self,
        operand: &Expression,
        op: UnaryOperator,
        span: Span,
    ) -> Type {
        let ty = self.check_expression(operand);
        let mutable = match operand {
            Expression::Name(n) => self.find_variable(n).map(|v| v.mutable).or_else(|| {
                self.current_class
                    .as_ref()
                    .and_then(|c| self.lookup_field_in_hierarchy(c, &n.text))
                    .map(|v| v.mutable)
            }),
            Expression::CellGet { .. } => Some(true),
            Expression::Member { object, member, .. } => {
                let class = match object.as_ref() {
                    Expression::Name(name) if self.classes.contains_key(&name.text) => {
                        Some(name.text.clone())
                    }
                    _ => match self.check_expression(object) {
                        Type::Class(n, _) => Some(n),
                        _ => None,
                    },
                };
                class
                    .and_then(|c| self.lookup_field_in_hierarchy(&c, &member.text))
                    .map(|v| v.mutable)
            }
            Expression::Index { object, index, .. } => {
                let owner = self.check_expression(object);
                if let Type::Class(ref name, _) = owner {
                    if name.starts_with("List__") || name.starts_with("Map__") {
                        Some(true)
                    } else if let Some(set) = self.magic_method(&owner, "__set__") {
                        let get = self.magic_method(&owner, "__get__");
                        if !get.is_some_and(|g| {
                            g.parameters.first() == set.parameters.first()
                                && set.parameters.get(1) == Some(&g.return_type)
                        }) {
                            self.diagnostics.push(Diagnostic::error("S0063", index.span(),
                                "increment or decrement requires matching __get__ and __set__ signatures"));
                        }
                        Some(true)
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
            _ => None,
        };
        match mutable {
            Some(false) => self.diagnostics.push(Diagnostic::error(
                "S0026",
                span,
                "cannot modify immutable storage",
            )),
            None => self.diagnostics.push(Diagnostic::error(
                "S0028",
                span,
                "increment or decrement requires writable storage",
            )),
            _ => {}
        }
        if let Some(method) = self.magic_method(&ty, magic::unary(op)) {
            self.require_assignable(&ty, &method.return_type, span);
        } else if !ty.is_numeric() && ty != Type::Error {
            self.type_error(
                span,
                "increment or decrement needs a number or an overload",
                &ty,
            );
        }
        ty
    }
}
