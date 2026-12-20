impl<'a> Interpreter<'a> {fn evaluate_unary(
        &mut self,
        operator: UnaryOperator,
        operand: &Expression,
    ) -> Result<Value, RuntimeError> {
        match operator {
            UnaryOperator::Not => Ok(Value::Bool(!self.evaluate_bool(operand)?)),
            UnaryOperator::Negate => match self.evaluate(operand)? {
                Value::Int(value) => value
                    .checked_neg()
                    .map(Value::Int)
                    .ok_or_else(|| RuntimeError::new("integer overflow")),
                Value::Double(value) => Ok(Value::Double(-value)),
                _ => Err(RuntimeError::new("invalid numeric negation")),
            },
            UnaryOperator::Positive => self.evaluate(operand),
            UnaryOperator::BitwiseNot => match self.evaluate(operand)? {
                Value::Int(value) => Ok(Value::Int(!value)),
                _ => Err(RuntimeError::new("bitwise not requires int")),
            },
            UnaryOperator::PreIncrement => self.mutate_by_one(operand, 1, false),
            UnaryOperator::PreDecrement => self.mutate_by_one(operand, -1, false),
        }
    }

    fn evaluate_postfix(
        &mut self,
        operand: &Expression,
        operator: PostfixOperator,
    ) -> Result<Value, RuntimeError> {
        match operator {
            PostfixOperator::Increment => self.mutate_by_one(operand, 1, true),
            PostfixOperator::Decrement => self.mutate_by_one(operand, -1, true),
            PostfixOperator::NullAssert => {
                let value = self.evaluate(operand)?;
                if value == Value::Null {
                    Err(RuntimeError::typed(
                        "NullAssertionError",
                        "null assertion failed",
                    ))
                } else {
                    Ok(value)
                }
            }
        }
    }

    fn mutate_by_one(
        &mut self,
        operand: &Expression,
        amount: i64,
        return_old: bool,
    ) -> Result<Value, RuntimeError> {
        let Expression::Name(name) = operand else {
            return Err(RuntimeError::new("increment target is not a variable"));
        };
        let old = self.get(&name.text)?;
        let new = match old {
            Value::Int(value) => Value::Int(
                value
                    .checked_add(amount)
                    .ok_or_else(|| RuntimeError::new("integer overflow"))?,
            ),
            Value::Double(value) => Value::Double(value + amount as f64),
            _ => return Err(RuntimeError::new("increment requires numeric value")),
        };
        self.assign(&name.text, new.clone())?;
        Ok(if return_old { old } else { new })
    }

    fn evaluate_binary(
        &mut self,
        left: &Expression,
        operator: BinaryOperator,
        right: &Expression,
    ) -> Result<Value, RuntimeError> {
        if operator == BinaryOperator::LogicalAnd {
            let left = self.evaluate_bool(left)?;
            return if left {
                Ok(Value::Bool(self.evaluate_bool(right)?))
            } else {
                Ok(Value::Bool(false))
            };
        }
        if operator == BinaryOperator::LogicalOr {
            let left = self.evaluate_bool(left)?;
            return if left {
                Ok(Value::Bool(true))
            } else {
                Ok(Value::Bool(self.evaluate_bool(right)?))
            };
        }
        let left = self.evaluate(left)?;
        let right = self.evaluate(right)?;
        if let Value::Object(id) = left {
            if let Some(method) = operator_method_name(operator) {
                if self.has_operator_method(id, method) {
                    return self.call_method(id, method, vec![right]);
                }
            }
            return match operator {
                BinaryOperator::Equal => Ok(Value::Bool(
                    matches!(right, Value::Object(other) if other == id),
                )),
                BinaryOperator::NotEqual => Ok(Value::Bool(
                    !matches!(right, Value::Object(other) if other == id),
                )),
                _ => Err(RuntimeError::new("operator is not defined for object")),
            };
        }
        use BinaryOperator::*;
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

    fn evaluate_assignment(
        &mut self,
        target: &Expression,
        operator: AssignmentOperator,
        value: &Expression,
    ) -> Result<Value, RuntimeError> {
        if let Expression::Index { object, index, .. } = target {
            if operator != AssignmentOperator::Assign {
                return Err(RuntimeError::new(
                    "compound index assignment is not implemented",
                ));
            }
            let key = self.evaluate(index)?;
            let right = self.evaluate(value)?;
            let receiver = self.evaluate(object)?;
            if let Value::Object(id) = receiver {
                if self.has_operator_method(id, "__set__") {
                    self.call_method(id, "__set__", vec![key, right.clone()])?;
                    return Ok(right);
                }
                return Err(RuntimeError::new(
                    "value does not support indexed assignment",
                ));
            }
            let Expression::Name(name) = object.as_ref() else {
                return Err(RuntimeError::new(
                    "indexed assignment requires a List or Map variable",
                ));
            };
            let slot = self.lookup_slot_mut(&name.text)?;
            if let Value::Map(entries) = &mut slot.value {
                if let Some(entry) = entries.iter_mut().find(|entry| entry.0 == key) {
                    entry.1 = right.clone();
                } else {
                    entries.push((key, right.clone()));
                }
                return Ok(right);
            }
            let Value::Int(index) = key else {
                return Err(RuntimeError::new("index must be int"));
            };
            let Value::List(values) = &mut slot.value else {
                return Err(RuntimeError::new("indexed assignment requires List or Map"));
            };
            let Some(element) = values.get_mut(index as usize) else {
                return Err(RuntimeError::typed("RangeError", "List index out of range"));
            };
            *element = right.clone();
            return Ok(right);
        }
        if let Expression::Member { object, member, .. } = target {
            // `Class.staticField = value`
            if let Expression::Name(class_name) = object.as_ref() {
                if let Some(class) = self.classes.get(class_name.text.as_str()).copied() {
                    if let Some(field) = class
                        .fields
                        .iter()
                        .find(|field| field.is_static && field.name.text == member.text)
                    {
                        if field.is_getter {
                            return Err(RuntimeError::new(
                                "cannot assign to a static getter",
                            ));
                        }
                        let key = format!("{}::{}", class.name.text, member.text);
                        let right = self.evaluate(value)?;
                        let result = if operator == AssignmentOperator::Assign {
                            right
                        } else {
                            let current = self
                                .static_fields
                                .get(&key)
                                .map(|slot| slot.value.clone())
                                .ok_or_else(|| {
                                    RuntimeError::new("static field is not initialized")
                                })?;
                            arithmetic(current, assignment_binary(operator), right)?
                        };
                        let slot = self
                            .static_fields
                            .get_mut(&key)
                            .ok_or_else(|| RuntimeError::new("static field is not initialized"))?;
                        if !slot.mutable {
                            return Err(RuntimeError::new(format!(
                                "cannot assign to immutable field `{}`",
                                member.text
                            )));
                        }
                        slot.value = result.clone();
                        return Ok(result);
                    }
                }
            }
            if operator != AssignmentOperator::Assign {
                return Err(RuntimeError::new(
                    "compound field assignment is not implemented",
                ));
            }
            let Value::Object(id) = self.evaluate(object)? else {
                return Err(RuntimeError::new("field assignment requires an object"));
            };
            let right = self.evaluate(value)?;
            let instance = self
                .objects
                .get_mut(id)
                .ok_or_else(|| RuntimeError::new("invalid object"))?;
            if !instance.fields.contains_key(&member.text) {
                return Err(RuntimeError::new(format!(
                    "unknown field `{}`",
                    member.text
                )));
            }
            instance.fields.insert(member.text.clone(), right.clone());
            return Ok(right);
        }
        let Expression::Name(name) = target else {
            return Err(RuntimeError::new("assignment target is not a variable"));
        };
        // Bare static field name inside a static method of the enclosing class.
        if let Some(class_name) = self.current_class.last().and_then(|inner| inner.clone()) {
            let key = format!("{class_name}::{}", name.text);
            if self.static_fields.contains_key(&key) {
                let right = self.evaluate(value)?;
                let result = if operator == AssignmentOperator::Assign {
                    right
                } else {
                    let current = self
                        .static_fields
                        .get(&key)
                        .map(|slot| slot.value.clone())
                        .ok_or_else(|| RuntimeError::new("static field is not initialized"))?;
                    arithmetic(current, assignment_binary(operator), right)?
                };
                let slot = self
                    .static_fields
                    .get_mut(&key)
                    .ok_or_else(|| RuntimeError::new("static field is not initialized"))?;
                if !slot.mutable {
                    return Err(RuntimeError::new(format!(
                        "cannot assign to immutable field `{}`",
                        name.text
                    )));
                }
                slot.value = result.clone();
                return Ok(result);
            }
        }
        if operator == AssignmentOperator::NullCoalesce {
            let current = self.get(&name.text)?;
            if current != Value::Null {
                return Ok(current);
            }
            let right = self.evaluate(value)?;
            self.assign(&name.text, right.clone())?;
            return Ok(right);
        }
        let right = self.evaluate(value)?;
        let result = match operator {
            AssignmentOperator::Assign => right,
            AssignmentOperator::Add => {
                arithmetic(self.get(&name.text)?, BinaryOperator::Add, right)?
            }
            AssignmentOperator::Subtract => {
                arithmetic(self.get(&name.text)?, BinaryOperator::Subtract, right)?
            }
            AssignmentOperator::Multiply => {
                arithmetic(self.get(&name.text)?, BinaryOperator::Multiply, right)?
            }
            AssignmentOperator::Divide => {
                arithmetic(self.get(&name.text)?, BinaryOperator::Divide, right)?
            }
            AssignmentOperator::Remainder => {
                arithmetic(self.get(&name.text)?, BinaryOperator::Remainder, right)?
            }
            AssignmentOperator::BitwiseAnd => {
                bitwise(self.get(&name.text)?, BinaryOperator::BitwiseAnd, right)?
            }
            AssignmentOperator::BitwiseOr => {
                bitwise(self.get(&name.text)?, BinaryOperator::BitwiseOr, right)?
            }
            AssignmentOperator::BitwiseXor => {
                bitwise(self.get(&name.text)?, BinaryOperator::BitwiseXor, right)?
            }
            AssignmentOperator::ShiftLeft => {
                bitwise(self.get(&name.text)?, BinaryOperator::ShiftLeft, right)?
            }
            AssignmentOperator::ShiftRight => {
                bitwise(self.get(&name.text)?, BinaryOperator::ShiftRight, right)?
            }
            AssignmentOperator::NullCoalesce => unreachable!(),
            AssignmentOperator::UnsignedShiftRight => bitwise(
                self.get(&name.text)?,
                BinaryOperator::UnsignedShiftRight,
                right,
            )?,
        };
        self.assign(&name.text, result.clone())?;
        Ok(result)
    }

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
            return Ok(Value::Map(Vec::new()));
        }
        if class_name.starts_with("Set__") {
            if !arguments.is_empty() {
                return Err(RuntimeError::new("Set constructor takes no arguments"));
            }
            return Ok(Value::Set(Vec::new()));
        }
        if class_name.starts_with("List__") {
            if !arguments.is_empty() {
                return Err(RuntimeError::new("List constructor takes no arguments"));
            }
            return Ok(Value::List(Vec::new()));
        }
        let class = *self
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
                .and_then(|ty| self.classes.get(ty.name.text.as_str()).copied());
        }
        for value in lineage.into_iter().rev() {
            for field in &value.fields {
                fields.insert(field.name.text.clone(), Value::Null);
            }
        }
        let id = self.objects.len();
        self.objects.push(ObjectInstance {
            class: class_name.into(),
            fields,
        });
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
        let class = *self
            .classes
            .get(class_name)
            .ok_or_else(|| RuntimeError::new("constructor class missing"))?;
        let constructor = class.constructors.first();
        if arguments.len() != constructor.map(|value| value.parameters.len()).unwrap_or(0) {
            return Err(RuntimeError::new("wrong constructor argument count"));
        }
        self.push_scope();
        self.define("this", Value::Object(id), false)?;
        if let Some(constructor) = constructor {
            for (parameter, argument) in constructor.parameters.iter().zip(arguments) {
                match parameter {
                    ConstructorParameter::Value(parameter) => {
                        self.define(&parameter.name.text, argument, true)?
                    }
                    ConstructorParameter::Field { name, .. } => {
                        self.objects[id]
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
                self.pop_scope();
                return Err(RuntimeError::new("invalid constructor control flow"));
            }
        } else if let Some(parent) = &class.superclass {
            self.run_constructor(id, &parent.name.text, Vec::new())?;
        }
        self.pop_scope();
        Ok(())
    }

    fn extension_matches(&self, extension: &ExtensionDeclaration, value: &Value) -> bool {
        // Monomorphization rewrites `reflect List<int>` into the concrete
        // class name `List__int`, so compare the base name before the
        // `__` mangling separator.
        let raw = extension.target.name.text.as_str();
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
            | ("Iterator", Value::Iterator { .. })
            | ("Iterable", Value::Generator(_))
            | ("Iterator", Value::Generator(_)) => true,
            (name, Value::Object(id)) => self
                .objects
                .get(*id)
                .is_some_and(|object| object.class == name || object.class == raw),
            _ => false,
        }
    }

    fn find_extension_getter(&self, value: &Value, name: &str) -> Option<&'a FieldDeclaration> {
        // Several `reflect T { ... }` blocks may target the same type (the
        // prelude ships one for `String#toString`, the stdlib another for
        // `String#split`), so scan every matching extension.
        self.extensions
            .iter()
            .copied()
            .filter(|extension| self.extension_matches(extension, value))
            .find_map(|extension| {
                extension
                    .fields
                    .iter()
                    .find(|field| field.is_getter && field.name.text == name)
            })
    }

    fn find_extension_method(&self, value: &Value, name: &str) -> Option<&'a MethodDeclaration> {
        self.extensions
            .iter()
            .copied()
            .filter(|extension| self.extension_matches(extension, value))
            .find_map(|extension| {
                extension
                    .methods
                    .iter()
                    .find(|method| method.function.name.text == name)
            })
    }

    fn has_operator_method(&self, id: usize, name: &str) -> bool {
        let mut current = self.objects.get(id).map(|object| object.class.clone());
        while let Some(class_name) = current {
            let Some(class) = self.classes.get(class_name.as_str()).copied() else {
                return false;
            };
            if class.methods.iter().any(|method| {
                method.function.name.text == name
                    && method
                        .annotations
                        .iter()
                        .any(|annotation| annotation.name.text == "operator")
            }) {
                return true;
            }
            current = class.superclass.as_ref().map(|ty| ty.name.text.clone());
        }
        false
    }

    fn has_instance_method(&self, id: usize, name: &str) -> bool {
        let mut current = self.objects.get(id).map(|object| object.class.clone());
        while let Some(class_name) = current {
            let Some(class) = self.classes.get(class_name.as_str()).copied() else {
                return false;
            };
            if class
                .methods
                .iter()
                .any(|method| !method.is_static && method.function.name.text == name)
            {
                return true;
            }
            current = class.superclass.as_ref().map(|ty| ty.name.text.clone());
        }
        false
    }

    fn call_extension_method(
        &mut self,
        method: &'a MethodDeclaration,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> Result<Value, RuntimeError> {
        if arguments.len() != method.function.parameters.len() {
            return Err(RuntimeError::new("wrong reflect method argument count"));
        }
        if method.function.mode == FunctionMode::SyncGenerator {
            let mut scope = HashMap::new();
            scope.insert(
                "this".into(),
                Slot {
                    value: receiver,
                    mutable: false,
                },
            );
            for (parameter, value) in method.function.parameters.iter().zip(arguments) {
                scope.insert(
                    parameter.name.text.clone(),
                    Slot {
                        value,
                        mutable: true,
                    },
                );
            }
            return Ok(self.create_generator_value(&method.function, scope, Vec::new(), None));
        }
        self.push_scope();
        self.define("this", receiver, false)?;
        for (parameter, value) in method.function.parameters.iter().zip(arguments) {
            self.define(&parameter.name.text, value, true)?;
        }
        let flow = self.execute_block_contents(&method.function.body);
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
        let class_name = self
            .objects
            .get(id)
            .ok_or_else(|| RuntimeError::new("invalid object"))?
            .class
            .clone();
        self.call_method_from(id, &class_name, name, arguments)
    }

    fn call_method_from(
        &mut self,
        id: usize,
        start_class: &str,
        name: &str,
        arguments: Vec<Value>,
    ) -> Result<Value, RuntimeError> {
        let class_name = start_class.to_owned();
        let _actual_class = self
            .objects
            .get(id)
            .ok_or_else(|| RuntimeError::new("invalid object"))?
            .class
            .clone();
        let mut current = class_name;
        let method = loop {
            let class = *self
                .classes
                .get(current.as_str())
                .ok_or_else(|| RuntimeError::new("object class is missing"))?;
            if let Some(method) = class
                .methods
                .iter()
                .find(|method| method.function.name.text == name)
            {
                break method;
            }
            let Some(superclass) = &class.superclass else {
                return Err(RuntimeError::new(format!("unknown method `{name}`")));
            };
            current = superclass.name.text.clone();
        };
        if arguments.len() != method.function.parameters.len() {
            return Err(RuntimeError::new("wrong method argument count"));
        }
        if method.function.mode == FunctionMode::SyncGenerator {
            let mut scope = HashMap::new();
            scope.insert(
                "this".into(),
                Slot {
                    value: Value::Object(id),
                    mutable: false,
                },
            );
            for (parameter, value) in method.function.parameters.iter().zip(arguments) {
                scope.insert(
                    parameter.name.text.clone(),
                    Slot {
                        value,
                        mutable: true,
                    },
                );
            }
            return Ok(self.create_generator_value(&method.function, scope, Vec::new(), None));
        }
        self.push_scope();
        self.define("this", Value::Object(id), false)?;
        for (parameter, value) in method.function.parameters.iter().zip(arguments) {
            self.define(&parameter.name.text, value, true)?;
        }
        let flow = self.execute_block_contents(&method.function.body)?;
        self.pop_scope();
        Ok(match flow {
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
        let scope = self
            .scopes
            .last_mut()
            .ok_or_else(|| RuntimeError::new("no active scope"))?;
        if scope.contains_key(name) {
            return Err(RuntimeError::new(format!(
                "variable `{name}` already exists"
            )));
        }
        scope.insert(name.into(), Slot { value, mutable });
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
        slot.value = value;
        Ok(())
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }
    fn pop_scope(&mut self) {
        self.scopes.pop();
    }
}


fn assignment_binary(operator: AssignmentOperator) -> BinaryOperator {
    match operator {
        AssignmentOperator::Add => BinaryOperator::Add,
        AssignmentOperator::Subtract => BinaryOperator::Subtract,
        AssignmentOperator::Multiply => BinaryOperator::Multiply,
        AssignmentOperator::Divide => BinaryOperator::Divide,
        AssignmentOperator::Remainder => BinaryOperator::Remainder,
        AssignmentOperator::BitwiseAnd => BinaryOperator::BitwiseAnd,
        AssignmentOperator::BitwiseOr => BinaryOperator::BitwiseOr,
        AssignmentOperator::BitwiseXor => BinaryOperator::BitwiseXor,
        AssignmentOperator::ShiftLeft => BinaryOperator::ShiftLeft,
        AssignmentOperator::ShiftRight => BinaryOperator::ShiftRight,
        AssignmentOperator::UnsignedShiftRight => BinaryOperator::UnsignedShiftRight,
        AssignmentOperator::Assign | AssignmentOperator::NullCoalesce => BinaryOperator::Add,
    }
}
