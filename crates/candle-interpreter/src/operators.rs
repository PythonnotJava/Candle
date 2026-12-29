type ResolvedMethod<'a> = (&'a str, &'a MethodDeclaration);

// Values erase declared base types, nullability and collection specializations.
// A compact declaration id fits beside Slot::mutable without growing a slot.
// Zero falls back to runtime type, e.g. for literals or inferred locals.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct OperandType(u32);

impl OperandType {
    const NULLABLE: u32 = 1 << 31;
}

impl<'a> Interpreter<'a, '_> {
    fn operand_type(&self, ty: &TypeRef) -> OperandType {
        let name = ty.name.text.as_str();
        if !ty.nullable {
            // A scalar declaration, including int, needs no type lookup.
            if matches!(name, "int" | "double" | "char" | "bool" | "String") {
                return OperandType::default();
            }
            return OperandType(self.runtime_type_id(name));
        }
        // Built-in classes occupy 1..=3 and user classes start at 100.
        let id = match name {
            "int" => 4,
            "double" => 5,
            "char" => 6,
            "bool" => 7,
            _ => self.runtime_type_id(name),
        };
        OperandType(id | OperandType::NULLABLE)
    }

    fn operand_class(&self, ty: OperandType) -> Option<&'a str> {
        match ty.0 & !OperandType::NULLABLE {
            1 => Some("String"),
            2 => Some("Type"),
            3 => Some("Object"),
            n if n >= 100 => self.decls.class_names.get((n - 100) as usize).copied(),
            _ => None,
        }
    }

    fn field_type(&self, class: &str, field: &str) -> Option<OperandType> {
        let mut decl = *self.decls.classes.get(class)?;
        loop {
            if let Some(f) = decl.fields.iter().find(|f| f.name.text == field) {
                return Some(self.operand_type(&f.ty));
            }
            decl = *self.decls
                .classes
                .get(decl.superclass.as_ref()?.name.text.as_str())?;
        }
    }

    fn literal_element_type(&self, expr: &Expression) -> Option<&'a str> {
        match expr {
            Expression::Integer { .. } => Some("int"),
            Expression::Float { .. } => Some("double"),
            Expression::Character { .. } => Some("char"),
            Expression::Bool { .. } => Some("bool"),
            Expression::String { .. } | Expression::FormattedString { .. } => Some("String"),
            _ => self.operand_class(self.operand_hint(expr)),
        }
    }

    // Called only when dispatching an operator. Inspect declarations
    // without evaluating any part of the expression a second time.
    fn operand_hint(&self, expression: &Expression) -> OperandType {
        match expression {
            Expression::Name(name) => {
                let owner = self.current_class.last().and_then(Option::as_deref);
                if name.text == "this" {
                    return OperandType(owner.map_or(0, |n| self.runtime_type_id(n)));
                }
                self.scopes
                    .iter()
                    .rev()
                    .find_map(|scope| scope.get(&name.text))
                    .map(|slot| slot.operand_type)
                    .or_else(|| owner.and_then(|owner| self.field_type(owner, &name.text)))
                    .unwrap_or_else(|| OperandType(self.runtime_type_id(&name.text)))
            }
            Expression::Member { object, member, .. } => self
                .operand_class(self.operand_hint(object))
                .and_then(|owner| self.field_type(owner, &member.text))
                .unwrap_or_default(),
            Expression::Index { object, .. } => {
                let Some(owner) = self.operand_class(self.operand_hint(object)) else {
                    return OperandType::default();
                };
                let element = owner.strip_prefix("List__").or_else(|| {
                    owner
                        .strip_prefix("Map__")?
                        .split_once("__")
                        .map(|(_, value)| value)
                });
                if let Some(name) = element {
                    return OperandType(self.runtime_type_id(name));
                }
                self.lookup_operator(owner, "__get__")
                    .map(|(_, method)| self.operand_type(&method.function.return_type))
                    .unwrap_or_default()
            }
            Expression::Group { expression, .. } => self.operand_hint(expression),
            Expression::ListLiteral { elements, .. } => elements
                .first()
                .and_then(|expr| self.literal_element_type(expr))
                .map(|name| OperandType(self.runtime_type_id(&format!("List__{name}"))))
                .unwrap_or_default(),
            Expression::MapLiteral { entries, .. } => entries
                .first()
                .and_then(|(key, value)| {
                    let key = self.literal_element_type(key)?;
                    let value = self.literal_element_type(value)?;
                    Some(OperandType(
                        self.runtime_type_id(&format!("Map__{key}__{value}")),
                    ))
                })
                .unwrap_or_default(),
            Expression::CellGet { value_type: ty, .. }
            | Expression::CellSet { value_type: ty, .. }
            | Expression::ClosureCapture { ty, .. }
            | Expression::TypeAssert { target: ty, .. } => self.operand_type(ty),
            Expression::Call { callee, .. } => match callee.as_ref() {
                Expression::Name(name) => self.decls
                    .functions
                    .get(name.text.as_str())
                    .map(|f| self.operand_type(&f.return_type))
                    .unwrap_or_else(|| OperandType(self.runtime_type_id(&name.text))),
                Expression::Member { object, member, .. } => self
                    .operand_class(self.operand_hint(object))
                    .and_then(|owner| self.resolve_method(owner, &member.text))
                    .map(|(_, method)| self.operand_type(&method.function.return_type))
                    .unwrap_or_default(),
                _ => OperandType::default(),
            },
            _ => OperandType::default(),
        }
    }

    // Look up the nearest declaration *before* inspecting its annotations.
    // An ordinary method with the same spelling shadows a base operator.
    fn resolve_method(&self, class: &str, name: &str) -> Option<ResolvedMethod<'a>> {
        let mut owner = *self.decls.classes.get(class)?;
        loop {
            if let Some(method) = owner.methods.iter().find(|m| m.function.name.text == name) {
                return Some((&owner.name.text, method));
            }
            let parent = owner.superclass.as_ref()?;
            owner = *self.decls.classes.get(parent.name.text.as_str())?;
        }
    }

    fn lookup_operator(&self, class: &str, name: &str) -> Option<ResolvedMethod<'a>> {
        self.resolve_method(class, name).filter(|(_, method)| {
            !method.is_static && method.annotations.iter().any(|a| a.name.text == "operator")
        })
    }

    // First bind against the static receiver. Only another annotated
    // operator can override that binding through virtual dispatch.
    fn operator_method(
        &self,
        id: usize,
        receiver: &Expression,
        name: &str,
    ) -> Option<ResolvedMethod<'a>> {
        let actual = self.world.objects.get(id)?.class.as_str();
        let declared = self
            .operand_class(self.operand_hint(receiver))
            .unwrap_or(actual);
        let method = self.lookup_operator(declared, name)?;
        if actual != declared {
            return Some(self.lookup_operator(actual, name).unwrap_or(method));
        }
        Some(method)
    }

    fn binary_method(
        &self,
        receiver: &Value,
        receiver_expr: &Expression,
        name: Option<&str>,
        arg: &Value,
        expression: &Expression,
    ) -> Option<(usize, ResolvedMethod<'a>)> {
        let Value::Object(id) = receiver else {
            return None;
        };
        let method = self.operator_method(*id, receiver_expr, name?)?;
        let [param] = method.1.function.parameters.as_slice() else {
            return None;
        };
        self.operator_accepts(&param.ty, arg, self.operand_hint(expression))
            .then_some((*id, method))
    }

    fn compatible_classes(&self, name: &str, actual: &str) -> bool {
        if actual == name {
            return true;
        }
        let mut pending = vec![actual];
        let mut visited = std::collections::HashSet::new();
        while let Some(class) = pending.pop() {
            if class == name {
                return true;
            }
            if !visited.insert(class) {
                continue;
            }
            if let Some(decl) = self.decls.classes.get(class) {
                pending.extend(
                    decl.superclass
                        .iter()
                        .chain(&decl.interfaces)
                        .map(|ty| ty.name.text.as_str()),
                );
            }
        }
        false
    }

    // A reflected operator may apply even when the left type declares its
    // own operator whose parameter is incompatible. Use the same widening
    // and superclass/interface rules as the semantic checker.
    /// 把值对齐到声明的标量类型：`double` 声明收到 int 时转成 double。
    ///
    /// 解释器里 int 与 double 是两个 Value 变体，原生后端在 LLVM 里是一次
    /// `sitofp`。不对齐会让 `double t = i;` 里的 t 保持 int，后面
    /// `t / steps` 走整数除法（0 而不是 0.125）。
    fn widen_declared(&self, ty: &Option<TypeRef>, value: Value) -> Value {
        let Some(ty) = ty else { return value; };
        if ty.name.text != "double" {
            return value;
        }
        match value {
            Value::Int(n) => Value::Double(n as f64),
            other => other,
        }
    }

    fn operator_accepts(&self, param: &TypeRef, arg: &Value, hint: OperandType) -> bool {
        let name = param.name.text.as_str();
        if hint.0 & OperandType::NULLABLE != 0 {
            return self.operand_type(param) == hint;
        }
        if name == "Object" {
            return !matches!(arg, Value::Void);
        }
        if let Some(actual) = self.operand_class(hint) {
            return (actual == "List__Object" && name.starts_with("List__"))
                || self.compatible_classes(name, actual);
        }
        let base = name.split_once("__").map_or(name, |(prefix, _)| prefix);
        match arg {
            Value::Null => param.nullable || self.decls.classes.contains_key(name),
            Value::Int(_) => matches!(name, "int" | "char" | "double"),
            Value::Double(_) => name == "double",
            Value::Char(_) => matches!(name, "char" | "int"),
            Value::Bool(_) => name == "bool",
            Value::String(_) => name == "String",
            Value::Object(id) => {
                let Some(object) = self.world.objects.get(*id) else {
                    return false;
                };
                self.compatible_classes(name, &object.class)
            }
            Value::List(_) => base == "List",
            Value::Set(_) => base == "Set",
            Value::Map(_) => base == "Map",
            Value::Array { .. } => base == "Array",
            Value::Iterator(_) => base == "Iterator",
            Value::Generator(_) => matches!(base, "Iterable" | "Stream" | "Iterator"),
            Value::Function(_) | Value::Closure { .. } => name == "Function",
            Value::Future(_) => base == "Future",
            Value::Type(_) => name == "Type",
            Value::Duration(_) => name == "Duration",
            Value::HttpResponse { .. } => name == "HttpResponse",
            Value::File(_) => name == "File",
            Value::AtomicInt(_) => name == "AtomicInt",
            Value::TypedException { class, .. } | Value::IoOption { class, .. } => {
                self.is_runtime_subclass(class, name)
            }
            _ => false,
        }
    }

    fn apply_unary(
        &mut self,
        id: usize,
        operand: &Expression,
        op: UnaryOperator,
    ) -> Result<Value, RuntimeError> {
        let name = magic::unary(op);
        let method = self
            .operator_method(id, operand, name)
            .ok_or_else(|| RuntimeError::new(format!("missing @operator {name}")))?;
        self.invoke_method(id, method, Vec::new())
    }

    fn evaluate_unary(
        &mut self,
        operator: UnaryOperator,
        operand: &Expression,
    ) -> Result<Value, RuntimeError> {
        use UnaryOperator::*;
        if matches!(operator, PreIncrement | PreDecrement) {
            return self.mutate_by_one(operand, operator, false);
        }
        match (operator, self.evaluate(operand)?) {
            (_, Value::Object(id)) => self.apply_unary(id, operand, operator),
            (Not, Value::Bool(b)) => Ok(Value::Bool(!b)),
            (Negate, Value::Int(i)) => i
                .checked_neg()
                .map(Value::Int)
                .ok_or_else(|| RuntimeError::new("integer overflow")),
            (Negate, Value::Double(v)) => Ok(Value::Double(-v)),
            (Positive, n @ (Value::Int(_) | Value::Double(_))) => Ok(n),
            (BitwiseNot, Value::Int(i)) => Ok(Value::Int(!i)),
            _ => Err(RuntimeError::new("invalid unary operand")),
        }
    }

    fn evaluate_postfix(
        &mut self,
        operand: &Expression,
        operator: PostfixOperator,
    ) -> Result<Value, RuntimeError> {
        match operator {
            PostfixOperator::Increment => {
                self.mutate_by_one(operand, UnaryOperator::PreIncrement, true)
            }
            PostfixOperator::Decrement => {
                self.mutate_by_one(operand, UnaryOperator::PreDecrement, true)
            }
            PostfixOperator::NullAssert => match self.evaluate(operand)? {
                Value::Null => Err(RuntimeError::typed(
                    "NullAssertionError",
                    "null assertion failed",
                )),
                value => Ok(value),
            },
        }
    }

    fn evaluate_binary(
        &mut self,
        left: &Expression,
        operator: BinaryOperator,
        right: &Expression,
    ) -> Result<Value, RuntimeError> {
        if operator == BinaryOperator::LogicalAnd {
            return Ok(Value::Bool(
                self.evaluate_bool(left)? && self.evaluate_bool(right)?,
            ));
        }
        if operator == BinaryOperator::LogicalOr {
            return Ok(Value::Bool(
                self.evaluate_bool(left)? || self.evaluate_bool(right)?,
            ));
        }
        let lhs = self.evaluate(left)?;
        let rhs = self.evaluate(right)?;
        self.apply_binary(lhs, operator, rhs, left, right)
    }

    fn apply_binary(
        &mut self,
        left: Value,
        operator: BinaryOperator,
        right: Value,
        lhs: &Expression,
        rhs: &Expression,
    ) -> Result<Value, RuntimeError> {
        use BinaryOperator::*;
        // Only equality treats null specially. Other operators can take a
        // nullable argument, including on the left of a reflected call.
        let null_identity = matches!(operator, Equal | NotEqual)
            && (matches!(left, Value::Null) || matches!(right, Value::Null));
        if (matches!(left, Value::Object(_)) || matches!(right, Value::Object(_))) && !null_identity
        {
            if let Some((id, method)) =
                self.binary_method(&left, lhs, magic::binary(operator), &right, rhs)
            {
                return self.invoke_method(id, method, vec![right]);
            }
            if let Some((id, method)) =
                self.binary_method(&right, rhs, magic::reflected(operator), &left, lhs)
            {
                return self.invoke_method(id, method, vec![left]);
            }
            if let Some(name) = magic::complement(operator) {
                for (receiver, recv_expr, argument, expr) in
                    [(&left, lhs, &right, rhs), (&right, rhs, &left, lhs)]
                {
                    if let Some((id, method)) =
                        self.binary_method(receiver, recv_expr, Some(name), argument, expr)
                    {
                        let ret = &method.1.function.return_type;
                        if ret.name.text == "bool" && !ret.nullable {
                            let answer = self.invoke_method(id, method, vec![argument.clone()])?;
                            let Value::Bool(b) = answer else {
                                return Err(RuntimeError::new("comparison did not return bool"));
                            };
                            return Ok(Value::Bool(!b));
                        }
                    }
                }
            }
        }
        match operator {
            Add | Subtract | Multiply | Divide | Remainder | Power | FloorDivide => {
                arithmetic(left, operator, right)
            }
            BitwiseAnd | BitwiseOr | BitwiseXor | ShiftLeft | ShiftRight | UnsignedShiftRight => {
                bitwise(left, operator, right)
            }
            Equal => Ok(Value::Bool(values_equal(&left, &right))),
            NotEqual => Ok(Value::Bool(!values_equal(&left, &right))),
            Less | LessEqual | Greater | GreaterEqual => compare(left, operator, right),
            LogicalAnd | LogicalOr => unreachable!(),
        }
    }
}
