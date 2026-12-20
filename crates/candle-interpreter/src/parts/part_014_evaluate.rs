impl<'a> Interpreter<'a> {fn evaluate(&mut self, expression: &Expression) -> Result<Value, RuntimeError> {
        match expression {
            Expression::Const { expression, .. } => self.evaluate(expression),
            Expression::Await { expression, .. } => match self.evaluate(expression)? {
                Value::Future(result) => result.as_ref().clone(),
                _ => Err(RuntimeError::new("await requires Future")),
            },
            Expression::Integer { value, .. } => Ok(Value::Int(*value)),
            Expression::Float { value, .. } => Ok(Value::Double(*value)),
            Expression::Bool { value, .. } => Ok(Value::Bool(*value)),
            Expression::String { value, .. } => Ok(Value::String(value.clone())),
            Expression::FormattedString { parts, .. } => {
                let mut result = String::new();
                for part in parts {
                    match part {
                        FormattedStringPart::Text(value) => result.push_str(value),
                        FormattedStringPart::Expression(value) => {
                            result.push_str(&self.evaluate(value)?.to_string());
                        }
                    }
                }
                Ok(Value::String(result))
            }
            Expression::Character { value, .. } => Ok(Value::Char(*value)),
            Expression::Null { .. } => Ok(Value::Null),
            Expression::ListLiteral { elements, .. } => Ok(Value::List(
                elements
                    .iter()
                    .map(|element| self.evaluate(element))
                    .collect::<Result<Vec<_>, _>>()?,
            )),
            Expression::MapLiteral { entries, .. } => Ok(Value::Map(
                entries
                    .iter()
                    .map(|(key, value)| Ok((self.evaluate(key)?, self.evaluate(value)?)))
                    .collect::<Result<Vec<_>, RuntimeError>>()?,
            )),
            Expression::Name(name) if name.text == "super" => self.get("this"),
            Expression::Name(name) if name.text == "stdout" => Ok(Value::Stdout),
            Expression::Name(name) if name.text == "stderr" => Ok(Value::Stderr),
            Expression::Name(name) if name.text == "stdin" => Ok(Value::Stdin),
            Expression::Name(name) => self.get(&name.text).or_else(|_| {
                if let Some(class_name) = self.current_class.last().and_then(|value| value.as_ref())
                {
                    if let Some(slot) = self
                        .static_fields
                        .get(&format!("{}::{}", class_name, name.text))
                    {
                        return Ok(slot.value.clone());
                    }
                    if let Some(class) = self.classes.get(class_name.as_str()).copied() {
                        if let Some(field) = class.fields.iter().find(|field| {
                            field.is_static && field.is_getter && field.name.text == name.text
                        }) {
                            if let Some(initializer) = &field.initializer {
                                return self.evaluate(initializer);
                            }
                        }
                    }
                }
                if self.functions.contains_key(name.text.as_str()) {
                    Ok(Value::Function(name.text.clone()))
                } else {
                    Err(RuntimeError::new(format!(
                        "undefined variable `{}`",
                        name.text
                    )))
                }
            }),
            Expression::Lambda { .. } => Err(RuntimeError::new("Lambda lifting pass was not run")),
            Expression::Closure {
                function, captures, ..
            } => Ok(Value::Closure {
                function: function.text.clone(),
                captures: captures
                    .iter()
                    .map(|value| self.evaluate(value))
                    .collect::<Result<Vec<_>, _>>()?,
            }),
            Expression::CellNew { value, .. } => {
                Ok(Value::Cell(Rc::new(RefCell::new(self.evaluate(value)?))))
            }
            Expression::CellGet { cell, .. } => match self.evaluate(cell)? {
                Value::Cell(cell) => Ok(cell.borrow().clone()),
                _ => Err(RuntimeError::new("CellGet requires a Cell")),
            },
            Expression::CellSet { cell, value, .. } => {
                let cell = self.evaluate(cell)?;
                let value = self.evaluate(value)?;
                let Value::Cell(cell) = cell else {
                    return Err(RuntimeError::new("CellSet requires a Cell"));
                };
                *cell.borrow_mut() = value.clone();
                Ok(value)
            }
            Expression::ClosureSelf { .. } => self
                .closure_self
                .last()
                .and_then(|value| value.clone())
                .ok_or_else(|| RuntimeError::new("recursive closure self reference was not bound")),
            Expression::ClosureCapture { index, .. } => self
                .closure_captures
                .last()
                .and_then(|values| values.get(*index))
                .cloned()
                .ok_or_else(|| RuntimeError::new("invalid closure capture")),
            Expression::NamedArgument { value, .. } => self.evaluate(value),
            Expression::TypeApply { callee, .. } => self.evaluate(callee),
            Expression::TypeAssert {
                expression, target, ..
            } => {
                let value = self.evaluate(expression)?;
                let matches = match target.name.text.as_str() {
                    "int" => matches!(value, Value::Int(_)),
                    "double" => matches!(value, Value::Double(_)),
                    "bool" => matches!(value, Value::Bool(_)),
                    "char" => matches!(value, Value::Char(_)),
                    "String" => matches!(value, Value::String(_)),
                    "Object" => !matches!(value, Value::Void),
                    name => {
                        matches!(&value, Value::Object(id) if self.objects.get(*id).is_some_and(|object| object.class == name))
                    }
                };
                if matches {
                    Ok(value)
                } else {
                    Err(RuntimeError::typed(
                        "TypeAssertionError",
                        "type assertion failed",
                    ))
                }
            }
            Expression::Member { object, member, .. } => {
                if let Expression::Name(class_name) = object.as_ref() {
                    let id = match (class_name.text.as_str(), member.text.as_str()) {
                        ("FileMode", "ReadOnly") => Some(1),
                        ("FileMode", "WriteOnly") => Some(2),
                        ("FileMode", "AppendOnly") => Some(3),
                        ("FileMode", "CreateNew") => Some(4),
                        ("FileMode", "ReadWrite") => Some(5),
                        ("FileMode", "WriteRead") => Some(6),
                        ("FileMode", "AppendRead") => Some(7),
                        ("FileContentType", "text") => Some(1),
                        ("FileContentType", "binary") => Some(2),
                        ("Encoding", "utf8") => Some(1),
                        ("Encoding", "utf16Le") => Some(2),
                        ("Encoding", "utf16Be") => Some(3),
                        ("Encoding", "latin1") => Some(4),
                        ("Encoding", "ascii") => Some(5),
                        ("SeekOrigin", "start") => Some(1),
                        ("SeekOrigin", "current") => Some(2),
                        ("SeekOrigin", "end") => Some(3),
                        _ => None,
                    };
                    if let Some(id) = id {
                        return Ok(Value::IoOption {
                            class: class_name.text.clone(),
                            id,
                        });
                    }
                    if let Some(class) = self.classes.get(class_name.text.as_str()).copied() {
                        if let Some(field) = class
                            .fields
                            .iter()
                            .find(|field| field.is_static && field.name.text == member.text)
                        {
                            if field.is_getter {
                                return field
                                    .initializer
                                    .as_ref()
                                    .map(|value| self.evaluate_in_class(&class.name.text, value))
                                    .transpose()?
                                    .ok_or_else(|| {
                                        RuntimeError::new("static getter has no expression")
                                    });
                            }
                            return self
                                .static_fields
                                .get(&format!("{}::{}", class.name.text, member.text))
                                .map(|slot| slot.value.clone())
                                .ok_or_else(|| {
                                    RuntimeError::new("static field is not initialized")
                                });
                        }
                    }
                }
                let evaluated = self.evaluate(object)?;
                if let Value::HttpResponse {
                    status_code, body, ..
                } = &evaluated
                {
                    return match member.text.as_str() {
                        "statusCode" => Ok(Value::Int(*status_code)),
                        "body" => Ok(Value::String(body.clone())),
                        _ => Err(RuntimeError::new(format!(
                            "unknown HttpResponse member `{}`",
                            member.text
                        ))),
                    };
                }
                if let Value::File(state) = &evaluated {
                    let state = state.borrow();
                    return match member.text.as_str() {
                        "exists" => Ok(Value::Bool(std::path::Path::new(&state.path).exists())),
                        "closed" => Ok(Value::Bool(state.handle.is_none())),
                        "readable" => Ok(Value::Bool(matches!(state.mode, 1 | 5 | 6 | 7))),
                        "writable" => Ok(Value::Bool(matches!(state.mode, 2 | 3 | 4 | 5 | 6 | 7))),
                        "seekable" => Ok(Value::Bool(state.handle.is_some())),
                        "lastModified" => std::fs::metadata(&state.path)
                            .and_then(|value| value.modified())
                            .map(|value| {
                                Value::Int(
                                    value
                                        .duration_since(std::time::UNIX_EPOCH)
                                        .map(|duration| duration.as_millis() as i64)
                                        .unwrap_or(0),
                                )
                            })
                            .map_err(|error| io_runtime_error(&state.path, error)),
                        "length" => std::fs::metadata(&state.path)
                            .map(|value| Value::Int(value.len() as i64))
                            .map_err(|error| io_runtime_error(&state.path, error)),
                        _ => Err(RuntimeError::new(format!(
                            "unknown File member `{}`",
                            member.text
                        ))),
                    };
                }
                if let Value::Map(values) = evaluated.clone() {
                    return match member.text.as_str() {
                        "length" => Ok(Value::Int(values.len() as i64)),
                        "isEmpty" => Ok(Value::Bool(values.is_empty())),
                        "keys" => Ok(Value::List(
                            values.iter().map(|entry| entry.0.clone()).collect(),
                        )),
                        "values" => Ok(Value::List(
                            values.iter().map(|entry| entry.1.clone()).collect(),
                        )),
                        _ => Err(RuntimeError::new(format!(
                            "unknown Map member `{}`",
                            member.text
                        ))),
                    };
                }
                if let Value::Set(values) = evaluated.clone() {
                    return match member.text.as_str() {
                        "length" => Ok(Value::Int(values.len() as i64)),
                        "isEmpty" => Ok(Value::Bool(values.is_empty())),
                        _ => Err(RuntimeError::new(format!(
                            "unknown Set member `{}`",
                            member.text
                        ))),
                    };
                }
                if let Value::Generator(state) = evaluated.clone() {
                    if member.text == "current" {
                        return state
                            .borrow()
                            .current
                            .clone()
                            .ok_or_else(|| RuntimeError::new("Generator has no current element"));
                    }
                    if member.text == "iterator" {
                        return Ok(Value::Generator(state));
                    }
                    return Err(RuntimeError::new(format!(
                        "unknown Generator member `{}`",
                        member.text
                    )));
                }
                if let Value::Iterator { values, index } = evaluated.clone() {
                    if member.text == "current" && index >= 0 {
                        return values
                            .get(index as usize)
                            .cloned()
                            .ok_or_else(|| RuntimeError::new("Iterator has no current element"));
                    }
                    return Err(RuntimeError::new(format!(
                        "unknown Iterator member `{}`",
                        member.text
                    )));
                }
                if let Value::List(values) = evaluated.clone() {
                    // Fall through on unknown names so that
                    // `reflect List<int> { int count => ...; }` getters work.
                    match member.text.as_str() {
                        "length" => return Ok(Value::Int(values.len() as i64)),
                        "isEmpty" => return Ok(Value::Bool(values.is_empty())),
                        _ => {}
                    }
                }
                if let Value::Array { data, shape } = evaluated.clone() {
                    match member.text.as_str() {
                        "size" => return Ok(Value::Int(data.borrow().len() as i64)),
                        "ndim" => return Ok(Value::Int(shape.len() as i64)),
                        "shape" => {
                            return Ok(Value::List(
                                shape.iter().map(|value| Value::Int(*value)).collect(),
                            ))
                        }
                        "dtype" => return Ok(Value::Int(2)),
                        _ => {}
                    }
                }
                if let Value::String(value) = evaluated.clone() {
                    match member.text.as_str() {
                        "length" => return Ok(Value::Int(value.chars().count() as i64)),
                        "isEmpty" => return Ok(Value::Bool(value.is_empty())),
                        _ => {}
                    }
                }
                if let Some(getter) = self.find_extension_getter(&evaluated, &member.text) {
                    let expression = getter
                        .initializer
                        .as_ref()
                        .ok_or_else(|| RuntimeError::new("reflect getter has no expression"))?;
                    self.push_scope();
                    self.define("this", evaluated.clone(), false)?;
                    let result = self.evaluate(expression);
                    self.pop_scope();
                    return result;
                }
                if let Value::Type(name) = evaluated {
                    return match member.text.as_str() {
                        "name" => Ok(Value::String(name)),
                        "id" => Ok(Value::Int(self.runtime_type_id(&name) as i64)),
                        "parent" => Ok(self
                            .runtime_parent_name(&name)
                            .map(Value::Type)
                            .unwrap_or(Value::Null)),
                        _ => Err(RuntimeError::new(format!(
                            "unknown Type member `{}`",
                            member.text
                        ))),
                    };
                }
                let Value::Object(id) = evaluated else {
                    return Err(RuntimeError::new("member access requires an object"));
                };
                if member.text == "runtimeType" {
                    return Ok(Value::Type(
                        self.objects
                            .get(id)
                            .map(|object| object.class.clone())
                            .unwrap_or_else(|| "Object".into()),
                    ));
                }
                if member.text == "hashCode" {
                    return Ok(Value::Int(identity_hash(id)));
                }
                self.objects
                    .get(id)
                    .and_then(|object| object.fields.get(&member.text))
                    .cloned()
                    .ok_or_else(|| RuntimeError::new(format!("unknown field `{}`", member.text)))
            }
            Expression::Index { object, index, .. } => {
                let receiver = self.evaluate(object)?;
                let key = self.evaluate(index)?;
                if let Value::Object(id) = receiver {
                    if self.has_operator_method(id, "__get__") {
                        return self.call_method(id, "__get__", vec![key]);
                    }
                    return Err(RuntimeError::new("value is not indexable"));
                }
                if let Value::Map(entries) = receiver {
                    return entries
                        .iter()
                        .find(|entry| entry.0 == key)
                        .map(|entry| entry.1.clone())
                        .ok_or_else(|| RuntimeError::typed("KeyError", "Map key not found"));
                }
                let Value::Int(index) = key else {
                    return Err(RuntimeError::new("index must be int"));
                };
                if index < 0 {
                    return Err(RuntimeError::new("index out of range"));
                }
                match receiver {
                    Value::List(values) => values.get(index as usize).cloned().ok_or_else(|| {
                        RuntimeError::typed("RangeError", "List index out of range")
                    }),
                    Value::String(value) => value
                        .chars()
                        .nth(index as usize)
                        .map(Value::Char)
                        .ok_or_else(|| {
                            RuntimeError::typed("RangeError", "String index out of range")
                        }),
                    _ => Err(RuntimeError::new("value is not indexable")),
                }
            }
            Expression::SafeIndex { object, index, .. } => {
                let receiver = self.evaluate(object)?;
                if receiver == Value::Null {
                    return Ok(Value::Null);
                }
                let key = self.evaluate(index)?;
                if let Value::Object(id) = receiver {
                    if self.has_operator_method(id, "__get__") {
                        return self.call_method(id, "__get__", vec![key]);
                    }
                    return Err(RuntimeError::new("value is not indexable"));
                }
                if let Value::Map(entries) = receiver {
                    return entries
                        .iter()
                        .find(|entry| entry.0 == key)
                        .map(|entry| entry.1.clone())
                        .ok_or_else(|| RuntimeError::typed("KeyError", "Map key not found"));
                }
                let Value::Int(index) = key else {
                    return Err(RuntimeError::new("index must be int"));
                };
                if index < 0 {
                    return Err(RuntimeError::typed("RangeError", "index out of range"));
                }
                match receiver {
                    Value::List(values) => values.get(index as usize).cloned().ok_or_else(|| {
                        RuntimeError::typed("RangeError", "List index out of range")
                    }),
                    Value::String(value) => value
                        .chars()
                        .nth(index as usize)
                        .map(Value::Char)
                        .ok_or_else(|| {
                            RuntimeError::typed("RangeError", "String index out of range")
                        }),
                    _ => Err(RuntimeError::new("value is not indexable")),
                }
            }
            Expression::SafeMember { object, member, .. } => match self.evaluate(object)? {
                Value::Null => Ok(Value::Null),
                Value::Object(id) => self
                    .objects
                    .get(id)
                    .and_then(|value| value.fields.get(&member.text))
                    .cloned()
                    .ok_or_else(|| RuntimeError::new(format!("unknown field `{}`", member.text))),
                value => Err(RuntimeError::new(format!(
                    "safe member access requires nullable object, found {value}"
                ))),
            },
            Expression::NullCoalesce { left, right, .. } => {
                let value = self.evaluate(left)?;
                if value == Value::Null {
                    self.evaluate(right)
                } else {
                    Ok(value)
                }
            }
            Expression::Conditional {
                condition,
                then_expression,
                else_expression,
                ..
            } => {
                if self.evaluate_bool(condition)? {
                    self.evaluate(then_expression)
                } else {
                    self.evaluate(else_expression)
                }
            }
            Expression::Group { expression, .. } => self.evaluate(expression),
            Expression::Unary {
                operator, operand, ..
            } => self.evaluate_unary(*operator, operand),
            Expression::Binary {
                left,
                operator,
                right,
                ..
            } => self.evaluate_binary(left, *operator, right),
            Expression::Assignment {
                target,
                operator,
                value,
                ..
            } => self.evaluate_assignment(target, *operator, value),
            Expression::Call {
                callee, arguments, ..
            } => {
                if let Expression::SafeMember { object, member, .. } = callee.as_ref() {
                    let receiver = self.evaluate(object)?;
                    if receiver == Value::Null {
                        return Ok(Value::Null);
                    }
                    let arguments = arguments
                        .iter()
                        .map(|argument| self.evaluate(argument))
                        .collect::<Result<Vec<_>, _>>()?;
                    return match receiver {
                        Value::Object(id) => self.call_method(id, &member.text, arguments),
                        _ => Err(RuntimeError::new(
                            "safe method call requires nullable object",
                        )),
                    };
                }
                let arguments = arguments
                    .iter()
                    .map(|argument| self.evaluate(argument))
                    .collect::<Result<Vec<_>, _>>()?;
                match callee.as_ref() {
                    Expression::Name(name)
                        if matches!(name.text.as_str(), "File" | "Duration" | "AtomicInt")
                            || self.classes.contains_key(name.text.as_str()) =>
                    {
                        self.construct(&name.text, arguments)
                    }
                    Expression::Name(name) => match self.get(&name.text) {
                        Ok(Value::Function(target)) => self.call_function(&target, arguments),
                        Ok(Value::Closure { function, captures }) => {
                            self.call_function_with_captures(&function, arguments, captures)
                        }
                        Ok(Value::Object(id)) => self.call_method(id, "call", arguments),
                        Ok(_) => Err(RuntimeError::new(format!(
                            "`{}` is not callable",
                            name.text
                        ))),
                        Err(_) => self.call_function(&name.text, arguments),
                    },
                    Expression::Member { object, member, .. } => {
                        if matches!(object.as_ref(), Expression::Name(name) if name.text == "Future")
                            && member.text == "delayed"
                        {
                            let [Value::Duration(microseconds)] = arguments.as_slice() else {
                                return Err(RuntimeError::new("Future.delayed requires Duration"));
                            };
                            if *microseconds > 0 {
                                std::thread::sleep(std::time::Duration::from_micros(
                                    *microseconds as u64,
                                ));
                            }
                            return Ok(Value::Future(Rc::new(Ok(Value::Int(0)))));
                        }
                        if let Expression::Name(class_name) = object.as_ref() {
                            if let Some(class) = self.classes.get(class_name.text.as_str()).copied()
                            {
                                if let Some(value) = self.call_array_static(
                                    &class.name.text,
                                    &member.text,
                                    &arguments,
                                )? {
                                    return Ok(value);
                                }
                                if let Some(method) = class.methods.iter().find(|method| {
                                    method.is_static && method.function.name.text == member.text
                                }) {
                                    if arguments.len() != method.function.parameters.len() {
                                        return Err(RuntimeError::new(
                                            "wrong static method argument count",
                                        ));
                                    }
                                    self.push_scope();
                                    self.current_class.push(Some(class.name.text.clone()));
                                    for (parameter, value) in
                                        method.function.parameters.iter().zip(arguments)
                                    {
                                        self.define(&parameter.name.text, value, true)?;
                                    }
                                    let flow = self.execute_block_contents(&method.function.body);
                                    self.current_class.pop();
                                    self.pop_scope();
                                    return Ok(match flow? {
                                        Flow::Return(value) => value,
                                        Flow::Continue => Value::Void,
                                        Flow::LoopContinue => {
                                            return Err(RuntimeError::new(
                                                "continue escaped static method",
                                            ));
                                        }
                                        Flow::Break => {
                                            return Err(RuntimeError::new(
                                                "break escaped static method",
                                            ));
                                        }
                                    });
                                }
                            }
                        }
                        if matches!(object.as_ref(), Expression::Name(name) if name.text == "super")
                        {
                            let Value::Object(id) = self.get("this")? else {
                                return Err(RuntimeError::new("super requires this"));
                            };
                            let actual = self.objects[id].class.clone();
                            let parent = self
                                .classes
                                .get(actual.as_str())
                                .and_then(|class| class.superclass.as_ref())
                                .map(|ty| ty.name.text.clone())
                                .ok_or_else(|| RuntimeError::new("class has no superclass"))?;
                            return self.call_method_from(id, &parent, &member.text, arguments);
                        }
                        // `Class.staticAtomic.add(1)` — the receiver is a *static field*
                        // holding an AtomicInt. The generic Member path below would try to
                        // evaluate `Class` as a variable and fail with "undefined variable".
                        if let Expression::Member {
                            object: owner,
                            member: field,
                            ..
                        } = object.as_ref()
                        {
                            if let Expression::Name(class_name) = owner.as_ref() {
                                if let Some(class) = self
                                    .classes
                                    .get(class_name.text.as_str())
                                    .copied()
                                {
                                    if class.fields.iter().any(|candidate| {
                                        candidate.is_static
                                            && candidate.name.text == field.text
                                    }) {
                                        let receiver = self
                                            .static_fields
                                            .get(&format!("{}::{}", class.name.text, field.text))
                                            .map(|slot| slot.value.clone())
                                            .ok_or_else(|| {
                                                RuntimeError::new(
                                                    "static field is not initialized",
                                                )
                                            })?;
                                        if let Value::AtomicInt(atom) = receiver {
                                            return atomic_int_method(
                                                &atom,
                                                &member.text,
                                                &arguments,
                                            );
                                        }
                                    }
                                }
                            }
                            if member.text == "add" {
                                let value = arguments.first().cloned().ok_or_else(|| {
                                    RuntimeError::new("List.add requires one argument")
                                })?;
                                let Value::Object(id) = self.evaluate(owner)? else {
                                    return Err(RuntimeError::new(
                                        "field List.add requires object",
                                    ));
                                };
                                let instance = self
                                    .objects
                                    .get_mut(id)
                                    .ok_or_else(|| RuntimeError::new("invalid object"))?;
                                let slot =
                                    instance.fields.get_mut(&field.text).ok_or_else(|| {
                                        RuntimeError::new(format!("unknown field `{}`", field.text))
                                    })?;
                                let Value::List(values) = slot else {
                                    return Err(RuntimeError::new("add requires a List field"));
                                };
                                values.push(value);
                                return Ok(Value::Void);
                            }
                        }
                        if let Expression::Name(name) = object.as_ref() {
                            if matches!(member.text.as_str(), "containsKey" | "remove") {
                                let key = arguments.first().cloned().ok_or_else(|| {
                                    RuntimeError::new("Map operation requires one key")
                                })?;
                                let slot = self.lookup_slot_mut(&name.text)?;
                                if let Value::Map(entries) = &mut slot.value {
                                    return match member.text.as_str() {
                                        "containsKey" => Ok(Value::Bool(
                                            entries.iter().any(|entry| entry.0 == key),
                                        )),
                                        "remove" => {
                                            if let Some(index) =
                                                entries.iter().position(|entry| entry.0 == key)
                                            {
                                                entries.remove(index);
                                                Ok(Value::Bool(true))
                                            } else {
                                                Ok(Value::Bool(false))
                                            }
                                        }
                                        _ => unreachable!(),
                                    };
                                }
                            }
                            if matches!(member.text.as_str(), "add" | "contains" | "remove") {
                                let argument = arguments.first().cloned().ok_or_else(|| {
                                    RuntimeError::new("Set operation requires one argument")
                                })?;
                                let slot = self.lookup_slot_mut(&name.text)?;
                                if let Value::Set(values) = &mut slot.value {
                                    return match member.text.as_str() {
                                        "add" => {
                                            if values.contains(&argument) {
                                                Ok(Value::Bool(false))
                                            } else {
                                                values.push(argument);
                                                Ok(Value::Bool(true))
                                            }
                                        }
                                        "contains" => Ok(Value::Bool(values.contains(&argument))),
                                        "remove" => {
                                            if let Some(index) =
                                                values.iter().position(|value| value == &argument)
                                            {
                                                values.remove(index);
                                                Ok(Value::Bool(true))
                                            } else {
                                                Ok(Value::Bool(false))
                                            }
                                        }
                                        _ => unreachable!(),
                                    };
                                }
                            }
                            if member.text == "iterator" {
                                let receiver = self.get(&name.text)?;
                                return match receiver {
                                    Value::List(values) | Value::Set(values) => {
                                        Ok(Value::Iterator { values, index: -1 })
                                    }
                                    Value::String(value) => Ok(Value::Iterator {
                                        values: value.chars().map(Value::Char).collect(),
                                        index: -1,
                                    }),
                                    Value::Generator(state) => Ok(Value::Generator(state)),
                                    _ => Err(RuntimeError::new(
                                        "iterator requires a List, Set or String",
                                    )),
                                };
                            }
                            if member.text == "close" {
                                let receiver = self.get(&name.text)?;
                                if let Value::Generator(state) = receiver {
                                    self.generator_close(&state)?;
                                    return Ok(Value::Void);
                                }
                                if let Value::File(state) = receiver {
                                    return file_method(&state, "close", &[]);
                                }
                                return Ok(Value::Void);
                            }
                            if member.text == "moveNext" {
                                let receiver = self.get(&name.text)?;
                                if let Value::Generator(state) = receiver {
                                    return Ok(Value::Bool(self.generator_move_next(&state)?));
                                }
                                let slot = self.lookup_slot_mut(&name.text)?;
                                let Value::Iterator { values, index } = &mut slot.value else {
                                    return Err(RuntimeError::new("moveNext requires Iterator"));
                                };
                                if *index + 1 < values.len() as i64 {
                                    *index += 1;
                                    return Ok(Value::Bool(true));
                                }
                                *index = values.len() as i64;
                                return Ok(Value::Bool(false));
                            }
                            if member.text == "add"
                                && matches!(self.get(&name.text), Ok(Value::List(_)) | Ok(Value::Set(_)))
                            {
                                let value = arguments.first().cloned().ok_or_else(|| {
                                    RuntimeError::new("List.add requires one argument")
                                })?;
                                let slot = self.lookup_slot_mut(&name.text)?;
                                let Value::List(values) = &mut slot.value else {
                                    return Err(RuntimeError::new("add requires a List"));
                                };
                                values.push(value);
                                return Ok(Value::Void);
                            }
                            if member.text == "remove"
                                && matches!(self.get(&name.text), Ok(Value::List(_)) | Ok(Value::Set(_)))
                            {
                                let value = arguments.first().cloned().ok_or_else(|| {
                                    RuntimeError::new("List.remove requires one argument")
                                })?;
                                let slot = self.lookup_slot_mut(&name.text)?;
                                let Value::List(values) = &mut slot.value else {
                                    return Err(RuntimeError::new("remove requires a List"));
                                };
                                if let Some(index) = values.iter().position(|item| item == &value) {
                                    values.remove(index);
                                    return Ok(Value::Bool(true));
                                }
                                return Ok(Value::Bool(false));
                            }
                            if member.text == "contains" {
                                let receiver = self.get(&name.text)?;
                                if let Value::List(values) = receiver {
                                    let value = arguments.first().ok_or_else(|| {
                                        RuntimeError::new("List.contains requires one argument")
                                    })?;
                                    return Ok(Value::Bool(values.contains(value)));
                                }
                            }
                        }
                        let receiver = self.evaluate(object)?;
                        match &receiver {
                            Value::Stdout | Value::Stderr
                                if matches!(member.text.as_str(), "write" | "writeLine") =>
                            {
                                let text = arguments
                                    .first()
                                    .ok_or_else(|| RuntimeError::new("write requires String"))?
                                    .to_string();
                                if matches!(receiver, Value::Stdout) {
                                    self.output.push_str(&text);
                                    if member.text == "writeLine" {
                                        self.output.push('\n');
                                    }
                                } else {
                                    eprint!("{text}");
                                    if member.text == "writeLine" {
                                        eprintln!();
                                    }
                                }
                                return Ok(Value::Void);
                            }
                            Value::Stdin if member.text == "readLine" => {
                                let mut line = String::new();
                                let count = std::io::stdin().read_line(&mut line).map_err(|e| {
                                    RuntimeError::typed("IOException", e.to_string())
                                })?;
                                if count == 0 {
                                    return Ok(Value::Null);
                                }
                                while line.ends_with('\n') || line.ends_with('\r') {
                                    line.pop();
                                }
                                return Ok(Value::String(line));
                            }
                            Value::HttpResponse { body, .. } if member.text == "text" => {
                                return Ok(Value::String(body.clone()));
                            }
                            Value::HttpResponse { headers, .. } if member.text == "header" => {
                                let Some(Value::String(name)) = arguments.first() else {
                                    return Err(RuntimeError::new(
                                        "HttpResponse.header requires a String",
                                    ));
                                };
                                return Ok(headers
                                    .iter()
                                    .find(|(key, _)| key.eq_ignore_ascii_case(name))
                                    .map(|(_, value)| Value::String(value.clone()))
                                    .unwrap_or(Value::Null));
                            }
                            Value::AtomicInt(atom) => {
                                let ordering = std::sync::atomic::Ordering::SeqCst;
                                return match member.text.as_str() {
                                    "load" => Ok(Value::Int(atom.0.load(ordering))),
                                    "store" => {
                                        let Value::Int(v) = &arguments[0] else {
                                            return Err(RuntimeError::new("store requires int"));
                                        };
                                        atom.0.store(*v, ordering);
                                        Ok(Value::Void)
                                    }
                                    "fetchAdd" => {
                                        let Value::Int(v) = &arguments[0] else {
                                            return Err(RuntimeError::new("fetchAdd requires int"));
                                        };
                                        Ok(Value::Int(atom.0.fetch_add(*v, ordering)))
                                    }
                                    "add" => {
                                        let Value::Int(v) = &arguments[0] else {
                                            return Err(RuntimeError::new("add requires int"));
                                        };
                                        atom.0.fetch_add(*v, ordering);
                                        Ok(Value::Void)
                                    }
                                    "subtract" => {
                                        let Value::Int(v) = &arguments[0] else {
                                            return Err(RuntimeError::new("subtract requires int"));
                                        };
                                        atom.0.fetch_sub(*v, ordering);
                                        Ok(Value::Void)
                                    }
                                    "compareAndSwap" => {
                                        let [Value::Int(expected), Value::Int(desired)] =
                                            &arguments[..2]
                                        else {
                                            return Err(RuntimeError::new(
                                                "compareAndSwap requires two ints",
                                            ));
                                        };
                                        Ok(Value::Bool(
                                            atom.0.compare_exchange(
                                                *expected, *desired, ordering, ordering,
                                            )
                                            .is_ok(),
                                        ))
                                    }
                                    _ => Err(RuntimeError::new(format!(
                                        "AtomicInt has no method '{}'",
                                        member.text
                                    ))),
                                };
                            }
                            Value::File(state) => {
                                let result = file_method(state, &member.text, &arguments);
                                return result;
                            }
                            Value::Array { .. } => {
                                return self.call_array_method(
                                    &receiver,
                                    &member.text,
                                    arguments,
                                );
                            }
                            _ => {}
                        }
                        if member.text == "iterator" && arguments.is_empty() {
                            if let Value::Generator(state) = receiver.clone() {
                                return Ok(Value::Generator(state));
                            }
                            if let Value::List(values) | Value::Set(values) = receiver.clone() {
                                return Ok(Value::Iterator { values, index: -1 });
                            }
                        }
                        if let Value::String(value) = &receiver {
                            match member.text.as_str() {
                                "codePointAt" => {
                                    return match arguments.as_slice() {
                                        [Value::Int(index)] if *index >= 0 => value
                                            .chars()
                                            .nth(*index as usize)
                                            .map(Value::Char)
                                            .ok_or_else(|| {
                                                RuntimeError::typed(
                                                    "RangeError",
                                                    "String index out of range",
                                                )
                                            }),
                                        _ => Err(RuntimeError::new("codePointAt requires one int")),
                                    };
                                }
                                "substring" => {
                                    return match arguments.as_slice() {
                                        [Value::Int(start), Value::Int(end)]
                                            if *start >= 0 && end >= start =>
                                        {
                                            Ok(Value::String(
                                                value
                                                    .chars()
                                                    .skip(*start as usize)
                                                    .take((end - start) as usize)
                                                    .collect(),
                                            ))
                                        }
                                        _ => Err(RuntimeError::new(
                                            "substring requires valid start and end",
                                        )),
                                    };
                                }
                                "contains" => {
                                    return match arguments.as_slice() {
                                        [Value::String(needle)] => {
                                            Ok(Value::Bool(value.contains(needle)))
                                        }
                                        _ => Err(RuntimeError::new("contains requires one String")),
                                    };
                                }
                                "startsWith" => {
                                    return match arguments.as_slice() {
                                        [Value::String(prefix)] => {
                                            Ok(Value::Bool(value.starts_with(prefix)))
                                        }
                                        _ => {
                                            Err(RuntimeError::new("startsWith requires one String"))
                                        }
                                    };
                                }
                                "endsWith" => {
                                    return match arguments.as_slice() {
                                        [Value::String(suffix)] => {
                                            Ok(Value::Bool(value.ends_with(suffix)))
                                        }
                                        _ => Err(RuntimeError::new("endsWith requires one String")),
                                    };
                                }
                                "iterator" if arguments.is_empty() => {
                                    return Ok(Value::Iterator {
                                        values: value.chars().map(Value::Char).collect(),
                                        index: -1,
                                    });
                                }
                                _ => {}
                            }
                        }
                        if member.text == "close" && arguments.is_empty() {
                            if let Value::Generator(state) = receiver.clone() {
                                self.generator_close(&state)?;
                                return Ok(Value::Void);
                            }
                            if matches!(receiver, Value::Iterator { .. }) {
                                return Ok(Value::Void);
                            }
                        }
                        if matches!(receiver, Value::Array { .. }) {
                            return self.call_array_method(&receiver, &member.text, arguments);
                        }
                        if let Value::Object(id) = receiver.clone() {
                            if self.has_instance_method(id, &member.text) {
                                return self.call_method(id, &member.text, arguments);
                            }
                        }
                        if let Some(method) = self.find_extension_method(&receiver, &member.text) {
                            return self.call_extension_method(method, receiver, arguments);
                        }
                        if let Value::Object(id) = receiver {
                            self.call_method(id, &member.text, arguments)
                        } else {
                            Err(RuntimeError::new(format!(
                                "unknown method `{}`",
                                member.text
                            )))
                        }
                    }
                    _ => match self.evaluate(callee)? {
                        Value::Function(function) => self.call_function(&function, arguments),
                        Value::Closure { function, captures } => {
                            self.call_function_with_captures(&function, arguments, captures)
                        }
                        Value::Object(id) => self.call_method(id, "call", arguments),
                        _ => Err(RuntimeError::new("call target is not callable")),
                    },
                }
            }
            Expression::Postfix {
                operand, operator, ..
            } => self.evaluate_postfix(operand, *operator),
        }
    }

    fn is_runtime_subclass(&self, child: &str, parent: &str) -> bool {
        if child == parent {
            return true;
        }
        let standard_parent = match child {
            "Error" => Some("Exception"),
            "RangeError"
            | "TypeAssertionError"
            | "NullAssertionError"
            | "UnimplementedError"
            | "KeyError"
            | "IntegerDivisionByZeroError"
            | "StateError" => Some("Error"),
            "Exception" => Some("Object"),
            _ => None,
        };
        if let Some(next) = standard_parent {
            return self.is_runtime_subclass(next, parent);
        }
        let mut current = Some(child.to_owned());
        while let Some(name) = current {
            if name == parent {
                return true;
            }
            current = self
                .classes
                .get(name.as_str())
                .and_then(|class| class.superclass.as_ref())
                .map(|ty| ty.name.text.clone());
        }
        parent == "Object"
    }

    fn runtime_type_id(&self, name: &str) -> u32 {
        match name {
            "String" => 1,
            "Type" => 2,
            "Object" => 3,
            _ => {
                let mut names: Vec<_> = self.classes.keys().copied().collect();
                names.sort();
                names
                    .iter()
                    .position(|value| *value == name)
                    .map(|value| value as u32 + 100)
                    .unwrap_or(0)
            }
        }
    }

    fn runtime_parent_name(&self, name: &str) -> Option<String> {
        if name == "Object" {
            return None;
        }
        if matches!(name, "String" | "Type") {
            return Some("Object".into());
        }
        self.classes
            .get(name)
            .and_then(|value| value.superclass.as_ref().map(|ty| ty.name.text.clone()))
            .or_else(|| Some("Object".into()))
    }

    }


/// Dispatch an `AtomicInt` method call. Shared by the whole-value receiver path
/// and the `Class.staticAtomic.add(...)` path.
fn atomic_int_method(
    atom: &AtomicIntValue,
    name: &str,
    arguments: &[Value],
) -> Result<Value, RuntimeError> {
    let ordering = std::sync::atomic::Ordering::SeqCst;
    Ok(match name {
        "load" => Value::Int(atom.0.load(ordering)),
        "store" => {
            let Some(Value::Int(value)) = arguments.first() else {
                return Err(RuntimeError::new("store requires int"));
            };
            atom.0.store(*value, ordering);
            Value::Void
        }
        "fetchAdd" => {
            let Some(Value::Int(value)) = arguments.first() else {
                return Err(RuntimeError::new("fetchAdd requires int"));
            };
            Value::Int(atom.0.fetch_add(*value, ordering))
        }
        "add" => {
            let Some(Value::Int(value)) = arguments.first() else {
                return Err(RuntimeError::new("add requires int"));
            };
            atom.0.fetch_add(*value, ordering);
            Value::Void
        }
        "subtract" => {
            let Some(Value::Int(value)) = arguments.first() else {
                return Err(RuntimeError::new("subtract requires int"));
            };
            atom.0.fetch_sub(*value, ordering);
            Value::Void
        }
        "compareAndSwap" => {
            let (Some(Value::Int(expected)), Some(Value::Int(desired))) =
                (arguments.first(), arguments.get(1))
            else {
                return Err(RuntimeError::new("compareAndSwap requires two ints"));
            };
            Value::Bool(
                atom.0
                    .compare_exchange(*expected, *desired, ordering, ordering)
                    .is_ok(),
            )
        }
        _ => return Err(RuntimeError::new(format!("AtomicInt has no method '{}'", name))),
    })
}
