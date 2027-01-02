impl<'a> Interpreter<'a, '_> {
    fn construct(
        &mut self,
        class_name: &str,
        arguments: Vec<Value>,
    ) -> Result<Value, RuntimeError> {
        if class_name == "Duration" {
            let [
                Value::Int(days),
                Value::Int(hours),
                Value::Int(minutes),
                Value::Int(seconds),
                Value::Int(milliseconds),
                Value::Int(microseconds),
            ] = arguments.as_slice()
            else {
                return Err(RuntimeError::new(
                    "Duration requires six integer components",
                ));
            };
            let total = days
                .checked_mul(86_400_000_000)
                .and_then(|value| value.checked_add(hours.checked_mul(3_600_000_000)?))
                .and_then(|value| value.checked_add(minutes.checked_mul(60_000_000)?))
                .and_then(|value| value.checked_add(seconds.checked_mul(1_000_000)?))
                .and_then(|value| value.checked_add(milliseconds.checked_mul(1_000)?))
                .and_then(|value| value.checked_add(*microseconds))
                .ok_or_else(|| RuntimeError::typed("ArgumentError", "Duration overflow"))?;
            return Ok(Value::Duration(total));
        }
        if class_name == "AtomicInt" {
            let [Value::Int(initial)] = arguments.as_slice() else {
                return Err(RuntimeError::new("AtomicInt requires an int argument"));
            };
            return Ok(Value::AtomicInt(Rc::new(AtomicIntValue(
                std::sync::atomic::AtomicI64::new(*initial),
            ))));
        }
        if class_name == "File" {
            return match arguments.as_slice() {
                [
                    Value::String(path),
                    Value::IoOption {
                        class: mode_class,
                        id: mode,
                    },
                    Value::IoOption {
                        class: content_class,
                        id: content_type,
                    },
                    Value::IoOption {
                        class: encoding_class,
                        id: encoding,
                    },
                ] if mode_class == "FileMode"
                    && content_class == "FileContentType"
                    && encoding_class == "Encoding" =>
                {
                    open_file_value(path, *mode, *content_type, *encoding)
                }
                [Value::String(path)] => open_file_value(path, 1, 1, 1),
                _ => Err(RuntimeError::new(
                    "File requires path, FileMode, FileContentType and Encoding",
                )),
            };
        }
        if class_name.starts_with("Map__") {
            if !arguments.is_empty() {
                return Err(RuntimeError::new("Map constructor takes no arguments"));
            }
            return Ok(Value::map(Vec::new()));
        }
        if class_name.starts_with("Set__") {
            if !arguments.is_empty() {
                return Err(RuntimeError::new("Set constructor takes no arguments"));
            }
            return Ok(Value::set(Vec::new()));
        }
        if class_name.starts_with("List__") {
            if !arguments.is_empty() {
                return Err(RuntimeError::new("List constructor takes no arguments"));
            }
            return Ok(Value::list(Vec::new()));
        }
        let class = *self.decls
            .classes
            .get(class_name)
            .ok_or_else(|| RuntimeError::new(format!("unknown class `{class_name}`")))?;
        let constructor = class.constructors.first();
        if arguments.len() != constructor.map(|value| value.parameters.len()).unwrap_or(0) {
            return Err(RuntimeError::new("wrong constructor argument count"));
        }
        let mut fields = HashMap::new();
        let mut lineage = Vec::new();
        let mut current = Some(class);
        while let Some(value) = current {
            lineage.push(value);
            current = value
                .superclass
                .as_ref()
                .and_then(|ty| self.decls.classes.get(ty.name.text.as_str()).copied());
        }
        let mut defaults: Vec<(&str, &Expression)> = Vec::new();
        for value in lineage.into_iter().rev() {
            for field in &value.fields {
                if field.is_static {
                    continue;
                }
                fields.insert(field.name.text.clone(), Value::Null);
                if let Some(initializer) = &field.initializer {
                    defaults.push((field.name.text.as_str(), initializer));
                }
            }
        }
        let id = self.world.objects.len();
        self.world.objects.push(ObjectInstance {
            class: class_name.into(),
            fields,
        });
        // Field default initializers (`int kind = 5;`) run before the
        // constructor body so explicit arguments still win.
        for (name, initializer) in defaults {
            let value = self.evaluate_in_class(class_name, initializer)?;
            self.world.objects[id].fields.insert(name.to_string(), value);
        }
        if constructor.is_some() {
            self.run_constructor(id, class_name, arguments)?;
        } else if let Some(parent) = class.superclass.as_ref() {
            self.run_constructor(id, &parent.name.text, Vec::new())?;
        }
        Ok(Value::Object(id))
    }

    fn run_constructor(
        &mut self,
        id: usize,
        class_name: &str,
        arguments: Vec<Value>,
    ) -> Result<(), RuntimeError> {
        // User exceptions may inherit a synthetic base with no AST body.
        if !self.decls.classes.contains_key(class_name)
            && self.is_runtime_subclass(class_name, "Exception")
        {
            if let [Value::String(message)] = arguments.as_slice() {
                self.world.objects[id].fields.insert("message".into(), Value::String(message.clone()));
                return Ok(());
            }
        }
        // The built-in root class has no AST declaration or constructor body.
        if class_name == "Object" && arguments.is_empty() && !self.decls.classes.contains_key(class_name) {
            return Ok(());
        }
        let class = *self.decls
            .classes
            .get(class_name)
            .ok_or_else(|| RuntimeError::new("constructor class missing"))?;
        self.push_scope();
        self.current_class.push(Some(class.name.text.clone()));
        let result = self.run_constructor_body(id, class, arguments);
        self.current_class.pop();
        self.pop_scope();
        result
    }

    fn run_constructor_body(
        &mut self,
        id: usize,
        class: &'a ClassDeclaration,
        arguments: Vec<Value>,
    ) -> Result<(), RuntimeError> {
        let constructor = class.constructors.first();
        if arguments.len() != constructor.map(|value| value.parameters.len()).unwrap_or(0) {
            return Err(RuntimeError::new("wrong constructor argument count"));
        }
        self.define("this", Value::Object(id), false)?;
        if let Some(constructor) = constructor {
            for (parameter, argument) in constructor.parameters.iter().zip(arguments) {
                match parameter {
                    ConstructorParameter::Value(parameter) => {
                        self.define_typed(&parameter.name.text, argument, true, &parameter.ty)?
                    }
                    ConstructorParameter::Field { name, .. } => {
                        self.world.objects[id]
                            .fields
                            .insert(name.text.clone(), argument.clone());
                        self.define(&name.text, argument, true)?;
                    }
                }
            }
            let super_arguments = constructor
                .super_arguments
                .as_ref()
                .map(|values| {
                    values
                        .iter()
                        .map(|value| self.evaluate(value))
                        .collect::<Result<Vec<_>, _>>()
                })
                .transpose()?
                .unwrap_or_default();
            if let Some(parent) = &class.superclass {
                self.run_constructor(id, &parent.name.text, super_arguments)?;
            }
            let flow = self.execute_block_contents(&constructor.body)?;
            if !matches!(flow, Flow::Continue | Flow::Return(Value::Void)) {
                return Err(RuntimeError::new("invalid constructor control flow"));
            }
        } else if let Some(parent) = &class.superclass {
            self.run_constructor(id, &parent.name.text, Vec::new())?;
        }
        Ok(())
    }

    fn extension_matches(&self, extension: &ExtensionDeclaration, value: &Value, object: &Expression) -> bool {
        // Containers erase their element type at runtime. When a declaration is
        // available, select the same specialization used by the call binder.
        let raw = extension.target.name.text.as_str();
        if raw.contains("__") && matches!(value, Value::List(_) | Value::Map(_) | Value::Set(_)) {
            if let Some(owner) = self.operand_class(self.operand_hint(object)) {
                if owner.contains("__") {
                    return raw == owner;
                }
            }
        }
        let target = raw.split("__").next().unwrap_or(raw);
        match (target, value) {
            ("int", Value::Int(_))
            | ("double", Value::Double(_))
            | ("bool", Value::Bool(_))
            | ("char", Value::Char(_))
            | ("String", Value::String(_))
            | ("List", Value::List(_))
            | ("Map", Value::Map(_))
            | ("Set", Value::Set(_))
            | ("Iterator", Value::Iterator(_))
            | ("Iterable", Value::Generator(_))
            | ("Iterator", Value::Generator(_)) => true,
            (name, Value::Object(id)) => self.world
                .objects
                .get(*id)
                .is_some_and(|object| object.class == name || object.class == raw),
            _ => false,
        }
    }

    fn find_extension_getter(&self, object: &Expression, value: &Value, name: &str) -> Option<(&'a str, &'a FieldDeclaration)> {
        // Several `reflect T { ... }` blocks may target the same type (the
        // prelude ships one for `String#toString`, the stdlib another for
        // `String#split`), so scan every matching extension.
        self.decls.extensions
            .iter()
            .copied()
            .filter(|extension| self.extension_matches(extension, value, object))
            .find_map(|extension| {
                extension
                    .fields
                    .iter()
                    .find(|field| field.is_getter && field.name.text == name)
                    .map(|field| (extension.target.name.text.as_str(), field))
            })
    }

    fn find_extension_method(&self, object: &Expression, value: &Value, name: &str) -> Option<ResolvedMethod<'a>> {
        self.decls.extensions
            .iter()
            .copied()
            .filter(|extension| self.extension_matches(extension, value, object))
            .find_map(|extension| {
                extension
                    .methods
                    .iter()
                    .find(|method| method.function.name.text == name)
                    .map(|method| (extension.target.name.text.as_str(), method))
            })
    }

    /// 沿类的继承链找静态字段（`Type.member` 或实例上的 `obj.staticMember`）。
    fn static_field_value(&mut self, class_name: &str, member: &str) -> Option<Value> {
        let mut current = Some(class_name.to_owned());
        while let Some(name) = current {
            let class = self.decls.classes.get(name.as_str()).copied()?;
            for field in &class.fields {
                if field.name.text == member {
                    let key = format!("{name}.{member}");
                    if let Some(slot) = self.world.static_fields.get(&key) {
                        return Some(slot.value.clone());
                    }
                }
            }
            current = class.superclass.as_ref().map(|ty| ty.name.text.clone());
        }
        None
    }

    fn has_instance_method(&self, id: usize, name: &str) -> bool {
        self.world.objects.get(id)
            .and_then(|obj| self.resolve_method(&obj.class, name))
            .is_some_and(|(_, method)| !method.is_static)
    }

    fn call_extension_method(
        &mut self,
        (owner, method): ResolvedMethod<'a>,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> Result<Value, RuntimeError> {
        if arguments.len() != method.function.parameters.len() {
            return Err(RuntimeError::new("wrong reflect method argument count"));
        }
        if method.function.mode != FunctionMode::Sync {
            return Ok(self.defer_call(
                &method.function, arguments, Some(receiver), Some(owner.to_owned()), Vec::new(), None,
            ));
        }
        self.push_scope();
        self.define("this", receiver, false)?;
        for (parameter, value) in method.function.parameters.iter().zip(arguments) {
            self.define_typed(&parameter.name.text, value, true, &parameter.ty)?;
        }
        self.current_class.push(Some(owner.to_owned()));
        let flow = self.execute_block_contents(&method.function.body);
        self.current_class.pop();
        self.pop_scope();
        Ok(match flow? {
            Flow::Return(value) => value,
            Flow::Continue => Value::Void,
            Flow::LoopContinue => {
                return Err(RuntimeError::new("continue escaped a reflect method"));
            }
            Flow::Break => return Err(RuntimeError::new("break escaped a reflect method")),
        })
    }

    fn call_method(
        &mut self,
        id: usize,
        name: &str,
        arguments: Vec<Value>,
    ) -> Result<Value, RuntimeError> {
        let class = &self.world.objects.get(id)
            .ok_or_else(|| RuntimeError::new("invalid object"))?.class;
        let resolved = self.resolve_method(class, name)
            .ok_or_else(|| RuntimeError::new(format!("unknown method `{name}`")))?;
        self.invoke_method(id, resolved, arguments)
    }

    fn call_method_from(
        &mut self,
        id: usize,
        start_class: &str,
        name: &str,
        arguments: Vec<Value>,
    ) -> Result<Value, RuntimeError> {
        let resolved = self.resolve_method(start_class, name)
            .ok_or_else(|| RuntimeError::new(format!("unknown method `{name}`")))?;
        self.invoke_method(id, resolved, arguments)
    }

    fn invoke_method(
        &mut self,
        id: usize,
        (current, method): ResolvedMethod<'a>,
        mut arguments: Vec<Value>,
    ) -> Result<Value, RuntimeError> {
        if arguments.len() != method.function.parameters.len() {
            return Err(RuntimeError::new("wrong method argument count"));
        }
        if method.annotations.iter().any(|a| a.name.text == "operator") {
            for (param, value) in method.function.parameters.iter().zip(&mut arguments) {
                match (param.ty.name.text.as_str(), &*value) {
                    ("double", Value::Int(i)) => *value = Value::Double(*i as f64),
                    ("int", Value::Char(c)) => *value = Value::Int(*c as i64),
                    ("char", Value::Int(i)) => {
                        *value = Value::Char(u32::try_from(*i).ok().and_then(char::from_u32)
                            .ok_or_else(|| RuntimeError::typed("RangeError", "invalid character"))?);
                    }
                    _ => {}
                }
            }
        }
        if method.function.mode != FunctionMode::Sync {
            return Ok(self.defer_call(
                &method.function, arguments, Some(Value::Object(id)), Some(current.to_owned()), Vec::new(), None,
            ));
        }
        self.push_scope();
        self.define("this", Value::Object(id), false)?;
        for (parameter, value) in method.function.parameters.iter().zip(arguments) {
            self.define_typed(&parameter.name.text, value, true, &parameter.ty)?;
        }
        self.current_class.push(Some(current.to_owned()));
        let flow = self.execute_block_contents(&method.function.body);
        self.current_class.pop();
        self.pop_scope();
        Ok(match flow? {
            Flow::Return(value) => value,
            Flow::Continue => Value::Void,
            Flow::LoopContinue => return Err(RuntimeError::new("continue escaped a method")),
            Flow::Break => return Err(RuntimeError::new("break escaped a method")),
        })
    }

    fn evaluate_bool(&mut self, expression: &Expression) -> Result<bool, RuntimeError> {
        match self.evaluate(expression)? {
            Value::Bool(value) => Ok(value),
            _ => Err(RuntimeError::new("condition did not evaluate to bool")),
        }
    }

    fn define(&mut self, name: &str, value: Value, mutable: bool) -> Result<(), RuntimeError> {
        self.define_slot(name, value, mutable, OperandType::default())
    }

    fn define_typed(
        &mut self,
        name: &str,
        value: Value,
        mutable: bool,
        ty: &TypeRef,
    ) -> Result<(), RuntimeError> {
        // `void f(double x)` 收到 int 实参时也要转成 double。
        let value = self.widen_declared(&Some(ty.clone()), value);
        self.define_slot(name, value, mutable, self.operand_type(ty))
    }

    fn define_slot(
        &mut self,
        name: &str,
        value: Value,
        mutable: bool,
        operand_type: OperandType,
    ) -> Result<(), RuntimeError> {
        let scope = self
            .scopes
            .last_mut()
            .ok_or_else(|| RuntimeError::new("no active scope"))?;
        if scope.contains_key(name) {
            return Err(RuntimeError::new(format!(
                "variable `{name}` already exists"
            )));
        }
        scope.insert(name.into(), Slot { value, mutable, operand_type });
        Ok(())
    }

    fn lookup_slot_mut(&mut self, name: &str) -> Result<&mut Slot, RuntimeError> {
        self.scopes
            .iter_mut()
            .rev()
            .find_map(|scope| scope.get_mut(name))
            .ok_or_else(|| RuntimeError::new(format!("undefined variable `{name}`")))
    }

    fn get(&self, name: &str) -> Result<Value, RuntimeError> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name))
            .map(|slot| slot.value.clone())
            .ok_or_else(|| RuntimeError::new(format!("undefined variable `{name}`")))
    }

    fn assign(&mut self, name: &str, value: Value) -> Result<(), RuntimeError> {
        let slot = self
            .scopes
            .iter_mut()
            .rev()
            .find_map(|scope| scope.get_mut(name))
            .ok_or_else(|| RuntimeError::new(format!("undefined variable `{name}`")))?;
        if !slot.mutable {
            return Err(RuntimeError::new(format!(
                "cannot assign to immutable variable `{name}`"
            )));
        }
        // 已经声明成 double 的变量再赋 int 时转成 double，和声明时一致。
        slot.value = match (&slot.value, value) {
            (Value::Double(_), Value::Int(n)) => Value::Double(n as f64),
            (_, value) => value,
        };
        Ok(())
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }
    fn pop_scope(&mut self) {
        self.scopes.pop();
    }
}
