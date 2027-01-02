// Resolve both scalar boundaries in a single pass. The end of the string is
// itself a valid boundary, including for an empty slice at the end.
fn scalar_substring(text: &str, start: i64, end: i64) -> Option<&str> {
    let start = usize::try_from(start).ok()?;
    let end = usize::try_from(end).ok()?;
    if end < start || end > text.len() {
        return None;
    }
    let mut boundaries = text.char_indices().map(|(i, _)| i).chain(std::iter::once(text.len()));
    let first = boundaries.nth(start)?;
    let last = if start == end { first } else { boundaries.nth(end - start - 1)? };
    Some(&text[first..last])
}

impl<'a> Interpreter<'a, '_> {fn evaluate(&mut self, expression: &Expression) -> Result<Value, RuntimeError> {
        match expression {
            Expression::Const { expression, .. } => self.evaluate(expression),
            Expression::Await { expression, .. } => match self.evaluate(expression)? {
                Value::Future(future) => self.await_future(future),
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
            Expression::ListLiteral { elements, .. } => Ok(Value::list(
                elements
                    .iter()
                    .map(|element| self.evaluate(element))
                    .collect::<Result<Vec<_>, _>>()?,
            )),
            Expression::MapLiteral { entries, .. } => Ok(Value::map(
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
                    if let Some(slot) = self.world
                        .static_fields
                        .get(&format!("{}::{}", class_name, name.text))
                    {
                        return Ok(slot.value.clone());
                    }
                    if let Some(class) = self.decls.classes.get(class_name.as_str()).copied() {
                        if let Some(field) = class.fields.iter().find(|field| {
                            field.is_static && field.is_getter && field.name.text == name.text
                        }) {
                            if let Some(initializer) = &field.initializer {
                                return self.evaluate(initializer);
                            }
                        }
                    }
                }
                if self.decls.functions.contains_key(name.text.as_str()) {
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
                        // `x assert T` accepts subtypes: walk the superclass
                        // chain in the declared classes (runtime `assert_ref`
                        // does the same over the type registry).
                        matches!(&value, Value::Object(id) if self.world.objects.get(*id).is_some_and(|object| {
                            let mut class = object.class.as_str();
                            loop {
                                if class == name {
                                    break true;
                                }
                                let Some(declaration) = self.decls.classes.get(class) else {
                                    break false;
                                };
                                let Some(parent) = &declaration.superclass else {
                                    break false;
                                };
                                class = parent.name.text.as_str();
                            }
                        }))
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
                    if let Some(class) = self.decls.classes.get(class_name.text.as_str()).copied() {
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
                            return self.world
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
                if let Value::TypedException { message, .. } = &evaluated {
                    if member.text == "message" { return Ok(Value::String(message.clone())); }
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
                if let Value::Map(values) = &evaluated {
                    let values = values.borrow();
                    match member.text.as_str() {
                        "length" => return Ok(Value::Int(values.len() as i64)),
                        "isEmpty" => return Ok(Value::Bool(values.is_empty())),
                        "keys" => {
                            return Ok(Value::list(
                                values.iter().map(|entry| entry.0.clone()).collect(),
                            ))
                        }
                        "values" => {
                            return Ok(Value::list(
                                values.iter().map(|entry| entry.1.clone()).collect(),
                            ))
                        }
                        _ => {}
                    }
                    return Err(RuntimeError::new(format!(
                        "unknown Map member `{}`",
                        member.text
                    )));
                }
                if let Value::Set(values) = &evaluated {
                    let values = values.borrow();
                    return match member.text.as_str() {
                        "length" => Ok(Value::Int(values.len() as i64)),
                        "isEmpty" => Ok(Value::Bool(values.is_empty())),
                        _ => Err(RuntimeError::new(format!(
                            "unknown Set member `{}`",
                            member.text
                        ))),
                    };
                }
                if let Value::Generator(state) = &evaluated {
                    if member.text == "current" {
                        return state
                            .borrow()
                            .current
                            .clone()
                            .ok_or_else(|| RuntimeError::new("Generator has no current element"));
                    }
                    if member.text == "iterator" {
                        return Ok(Value::Generator(Rc::clone(state)));
                    }
                    return Err(RuntimeError::new(format!(
                        "unknown Generator member `{}`",
                        member.text
                    )));
                }
                if let Value::Iterator(cursor) = &evaluated {
                    if member.text == "current" {
                        return cursor.borrow().current()
                            .ok_or_else(|| RuntimeError::new("Iterator has no current element"));
                    }
                    return Err(RuntimeError::new(format!(
                        "unknown Iterator member `{}`",
                        member.text
                    )));
                }
                if let Value::List(values) = &evaluated {
                    // Fall through on unknown names so that
                    // `reflect List<int> { int count => ...; }` getters work.
                    let values = values.borrow();
                    match member.text.as_str() {
                        "length" => return Ok(Value::Int(values.len() as i64)),
                        "isEmpty" => return Ok(Value::Bool(values.is_empty())),
                        _ => {}
                    }
                }
                if let Value::Array { data, shape } = &evaluated {
                    match member.text.as_str() {
                        "size" => return Ok(Value::Int(data.borrow().len() as i64)),
                        "ndim" => return Ok(Value::Int(shape.len() as i64)),
                        "shape" => {
                            return Ok(Value::list(
                                shape.iter().map(|value| Value::Int(*value)).collect(),
                            ))
                        }
                        "dtype" => return Ok(Value::Int(2)),
                        _ => {}
                    }
                }
                if let Value::String(value) = &evaluated {
                    match member.text.as_str() {
                        "length" => return Ok(Value::Int(value.chars().count() as i64)),
                        "isEmpty" => return Ok(Value::Bool(value.is_empty())),
                        _ => {}
                    }
                }
                if let Some((owner, getter)) = self.find_extension_getter(object, &evaluated, &member.text) {
                    let expression = getter
                        .initializer
                        .as_ref()
                        .ok_or_else(|| RuntimeError::new("reflect getter has no expression"))?;
                    self.push_scope();
                    self.define("this", evaluated.clone(), false)?;
                    self.current_class.push(Some(owner.to_owned()));
                    let result = self.evaluate(expression);
                    self.current_class.pop();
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
                        self.world.objects
                            .get(id)
                            .map(|object| object.class.clone())
                            .unwrap_or_else(|| "Object".into()),
                    ));
                }
                if member.text == "hashCode" {
                    return Ok(Value::Int(identity_hash(id)));
                }
                self.world.objects
                    .get(id)
                    .and_then(|object| object.fields.get(&member.text))
                    .cloned()
                    .ok_or_else(|| RuntimeError::new(format!("unknown field `{}`", member.text)))
            }
            Expression::Index { object, index, .. }
            | Expression::SafeIndex { object, index, .. } => {
                let receiver = self.evaluate(object)?;
                if matches!(expression, Expression::SafeIndex { .. }) && matches!(receiver, Value::Null) {
                    return Ok(Value::Null);
                }
                let key = self.evaluate(index)?;
                self.read_index(&receiver, &key, object)
            }
            Expression::SafeMember { object, member, .. } => match self.evaluate(object)? {
                Value::Null => Ok(Value::Null),
                Value::Object(id) => self.world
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
                // Protocol calls generated from callable objects, conversions
                // and container syntax evaluate their receiver before arguments.
                // Do not try to evaluate class names (static calls) or super.
                let early_receiver = match callee.as_ref() {
                    // An add method on a field can belong to a user class.
                    // Hold on to its receiver before arguments can replace it.
                    Expression::Member { object, member, .. }
                        if member.text == "add" && matches!(object.as_ref(), Expression::Member { .. }) =>
                    {
                        Some(self.evaluate(object)?)
                    }
                    Expression::Member { object, member, .. }
                        if member.text.starts_with("__") && member.text.ends_with("__")
                            && !matches!(object.as_ref(), Expression::Name(n)
                                if n.text == "super" || self.decls.classes.contains_key(n.text.as_str())) =>
                    {
                        Some(self.evaluate(object)?)
                    }
                    _ => None,
                };
                let arguments = arguments
                    .iter()
                    .map(|argument| self.evaluate(argument))
                    .collect::<Result<Vec<_>, _>>()?;
                match callee.as_ref() {
                    Expression::Name(name)
                        if matches!(name.text.as_str(), "File" | "Duration" | "AtomicInt")
                            || self.decls.classes.contains_key(name.text.as_str()) =>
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
                        if let Some(Value::Object(id)) = &early_receiver {
                            // This is a member call, so an explicit b.__eq__(x)
                            // still uses ordinary virtual dispatch even when
                            // b == x would bind an annotated base operator.
                            if let Some(method) = self.world.objects.get(*id)
                                .and_then(|obj| self.resolve_method(&obj.class, &member.text))
                                .filter(|(_, method)| !method.is_static)
                            {
                                return self.invoke_method(*id, method, arguments);
                            }
                        }
                        if matches!(object.as_ref(), Expression::Name(name) if name.text == "Future")
                            && member.text == "delayed"
                        {
                            let [Value::Duration(microseconds)] = arguments.as_slice() else {
                                return Err(RuntimeError::new("Future.delayed requires Duration"));
                            };
                            let delay = std::time::Duration::from_micros((*microseconds).max(0) as u64);
                            return self.world.delay(delay);
                        }
                        if let Expression::Name(class_name) = object.as_ref() {
                            if let Some(class) = self.decls.classes.get(class_name.text.as_str()).copied()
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
                                    if method.function.mode != FunctionMode::Sync {
                                        return Ok(self.defer_call(
                                            &method.function, arguments, None,
                                            Some(class.name.text.clone()), Vec::new(), None,
                                        ));
                                    }
                                    self.push_scope();
                                    self.current_class.push(Some(class.name.text.clone()));
                                    for (parameter, value) in
                                        method.function.parameters.iter().zip(arguments)
                                    {
                                        self.define_typed(&parameter.name.text, value, true, &parameter.ty)?;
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
                            // super starts above the defining class, even if
                            // the method was inherited by a deeper subclass.
                            let actual = self.current_class.last()
                                .and_then(Option::as_deref)
                                .unwrap_or(&self.world.objects[id].class);
                            let parent = self.decls
                                .classes
                                .get(actual)
                                .and_then(|class| class.superclass.as_ref())
                                .map(|ty| ty.name.text.clone())
                                .ok_or_else(|| RuntimeError::new("class has no superclass"))?;
                            return self.call_method_from(id, &parent, &member.text, arguments);
                        }
                        // Never reread a static field captured before the arguments.
                        if let (None, Expression::Member {
                            object: owner,
                            member: field,
                            ..
                        }) = (&early_receiver, object.as_ref())
                        {
                            if let Expression::Name(class_name) = owner.as_ref() {
                                if let Some(class) = self.decls
                                    .classes
                                    .get(class_name.text.as_str())
                                    .copied()
                                {
                                    if class.fields.iter().any(|candidate| {
                                        candidate.is_static
                                            && candidate.name.text == field.text
                                    }) {
                                        let receiver = self.world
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
                                        // `Class.staticList.contains(x)` /
                                        // `clear` / `length`: the receiver is a
                                        // *static field* holding a List. Without this
                                        // the generic Member path evaluated `Class` as a
                                        // variable and failed with "undefined variable".
                                        // `Class.staticMap.containsKey(k)` / `.remove(k)` /
                                        // `.keys` / `.values` / `.length` / `.isEmpty`:
                                        // same shape as the static List branch below — the
                                        // receiver is a *static field*, so the generic Member
                                        // path would evaluate `Class` as a variable and fail
                                        // with "undefined variable".
                                        if let Value::Map(_) = receiver {
                                            let key =
                                                format!("{}::{}", class.name.text, field.text);
                                            let slot =
                                                self.world.static_fields.get_mut(&key).ok_or_else(|| {
                                                    RuntimeError::new(
                                                        "static field is not initialized",
                                                    )
                                                })?;
                                            let Value::Map(entries) = &slot.value else {
                                                return Err(RuntimeError::new(
                                                    "static map method requires a Map field",
                                                ));
                                            };
                                            let mut entries = entries.borrow_mut();
                                            return match member.text.as_str() {
                                                "containsKey" => {
                                                    let wanted = arguments.first().cloned().ok_or_else(|| {
                                                        RuntimeError::new(
                                                            "Map.containsKey requires one key",
                                                        )
                                                    })?;
                                                    Ok(Value::Bool(entries.iter().any(|entry| values_equal(&entry.0, &wanted))))
                                                }
                                                "remove" => {
                                                    let wanted = arguments.first().cloned().ok_or_else(|| {
                                                        RuntimeError::new(
                                                            "Map.remove requires one key",
                                                        )
                                                    })?;
                                                    if let Some(index) =
                                                        entries.iter().position(|entry| values_equal(&entry.0, &wanted))
                                                    {
                                                        entries.remove(index);
                                                        Ok(Value::Bool(true))
                                                    } else {
                                                        Ok(Value::Bool(false))
                                                    }
                                                }
                                                "get" => {
                                                    let wanted = arguments.first().cloned().ok_or_else(|| {
                                                        RuntimeError::new("Map.get requires one key")
                                                    })?;
                                                    Ok(entries
                                                        .iter()
                                                        .find(|entry| values_equal(&entry.0, &wanted))
                                                        .map(|entry| entry.1.clone())
                                                        .unwrap_or(Value::Null))
                                                }
                                                "keys" => Ok(Value::list(
                                                    entries.iter().map(|entry| entry.0.clone()).collect(),
                                                )),
                                                "values" => Ok(Value::list(
                                                    entries.iter().map(|entry| entry.1.clone()).collect(),
                                                )),
                                                "length" => Ok(Value::Int(entries.len() as i64)),
                                                "isEmpty" => Ok(Value::Bool(entries.is_empty())),
                                                other => Err(RuntimeError::new(format!(
                                                    "unknown Map method `{other}`"
                                                ))),
                                            };
                                        }
                                        if let Value::List(_) = receiver {
                                            let key =
                                                format!("{}::{}", class.name.text, field.text);
                                            let slot =
                                                self.world.static_fields.get_mut(&key).ok_or_else(|| {
                                                    RuntimeError::new(
                                                        "static field is not initialized",
                                                    )
                                                })?;
                                            let Value::List(values) = &slot.value else {
                                                return Err(RuntimeError::new(
                                                    "static list method requires a List field",
                                                ));
                                            };
                                            let mut values = values.borrow_mut();
                                            if member.text == "contains" {
                                                let value = arguments.first().cloned().ok_or_else(|| {
                                                    RuntimeError::new(
                                                        "List.contains requires one argument",
                                                    )
                                                })?;
                                                return Ok(Value::Bool(values.iter().any(|item| values_equal(item, &value))));
                                            }
                                            if member.text == "clear" {
                                                values.clear();
                                                return Ok(Value::Void);
                                            }
                                            if member.text == "length" {
                                                return Ok(Value::Int(values.len() as i64));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if let Expression::Name(name) = object.as_ref() {
                            if matches!(member.text.as_str(), "containsKey" | "remove") {
                                let key = arguments.first().cloned().ok_or_else(|| {
                                    RuntimeError::new("Map operation requires one key")
                                })?;
                                let slot = self.lookup_slot_mut(&name.text)?;
                                if let Value::Map(entries) = &slot.value {
                                    let mut entries = entries.borrow_mut();
                                    return match member.text.as_str() {
                                        "containsKey" => Ok(Value::Bool(
                                            entries.iter().any(|entry| values_equal(&entry.0, &key)),
                                        )),
                                        "remove" => {
                                            if let Some(index) =
                                                entries.iter().position(|entry| values_equal(&entry.0, &key))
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
                                if let Value::Set(values) = &slot.value {
                                    let mut values = values.borrow_mut();
                                    return match member.text.as_str() {
                                        "add" => {
                                            if values.iter().any(|item| values_equal(item, &argument)) {
                                                Ok(Value::Bool(false))
                                            } else {
                                                values.push(argument);
                                                Ok(Value::Bool(true))
                                            }
                                        }
                                        "contains" => Ok(Value::Bool(values.iter().any(|item| values_equal(item, &argument)))),
                                        "remove" => {
                                            if let Some(index) =
                                                values.iter().position(|value| values_equal(value, &argument))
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
                            if member.text == "add"
                                && matches!(self.get(&name.text), Ok(Value::List(_)) | Ok(Value::Set(_)))
                            {
                                let value = arguments.first().cloned().ok_or_else(|| {
                                    RuntimeError::new("List.add requires one argument")
                                })?;
                                let slot = self.lookup_slot_mut(&name.text)?;
                                let Value::List(values) = &slot.value else {
                                    return Err(RuntimeError::new("add requires a List"));
                                };
                                values.borrow_mut().push(value);
                                return Ok(Value::Void);
                            }
                            if member.text == "remove"
                                && matches!(self.get(&name.text), Ok(Value::List(_)) | Ok(Value::Set(_)))
                            {
                                let value = arguments.first().cloned().ok_or_else(|| {
                                    RuntimeError::new("List.remove requires one argument")
                                })?;
                                let slot = self.lookup_slot_mut(&name.text)?;
                                let Value::List(values) = &slot.value else {
                                    return Err(RuntimeError::new("remove requires a List"));
                                };
                                let mut values = values.borrow_mut();
                                if let Some(index) = values.iter().position(|item| values_equal(item, &value)) {
                                    values.remove(index);
                                    return Ok(Value::Bool(true));
                                }
                                return Ok(Value::Bool(false));
                            }
                        }
                        let receiver = match early_receiver {
                            Some(value) => value,
                            None => self.evaluate(object)?,
                        };
                        match &receiver {
                            Value::List(values) if member.text == "add" => {
                                let value = arguments.into_iter().next().ok_or_else(|| {
                                    RuntimeError::new("List.add requires one argument")
                                })?;
                                values.borrow_mut().push(value);
                                return Ok(Value::Void);
                            }
                            Value::List(values) | Value::Set(values) if member.text == "contains" => {
                                let value = arguments.first().ok_or_else(|| {
                                    RuntimeError::new("contains requires one argument")
                                })?;
                                return Ok(Value::Bool(
                                    values.borrow().iter().any(|item| values_equal(item, value)),
                                ));
                            }
                            Value::Stdout | Value::Stderr
                                if matches!(member.text.as_str(), "write" | "writeLine") =>
                            {
                                let text = arguments
                                    .first()
                                    .ok_or_else(|| RuntimeError::new("write requires String"))?
                                    .to_string();
                                self.console_write(
                                    &text,
                                    member.text == "writeLine",
                                    matches!(receiver, Value::Stderr),
                                )?;
                                return Ok(Value::Void);
                            }
                            Value::Stdin if member.text == "readLine" => {
                                return candle_stdlib::console::read_line()
                                    .map(|line| line.map_or(Value::Null, Value::String))
                                    .map_err(|e| RuntimeError::typed("IOException", e.to_string()));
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
                        // Dispatch on the evaluated value so aliases, fields and
                        // temporaries all share the same cursor semantics. Ordinary
                        // user methods with these names must still be callable.
                        if arguments.is_empty() {
                            if member.text == "iterator" {
                                if let Value::String(text) = receiver {
                                    let state = IteratorState::Text { text, next: 0, current: None };
                                    return Ok(Value::Iterator(Rc::new(RefCell::new(state))));
                                }
                            }
                            match (&receiver, member.text.as_str()) {
                                (Value::Generator(_), "iterator") => return Ok(receiver),
                                (Value::Generator(state), "moveNext") => {
                                    return self.generator_move_next(state).map(Value::Bool);
                                }
                                (Value::Generator(state), "close") => {
                                    self.generator_close(state)?;
                                    return Ok(Value::Void);
                                }
                                (Value::Iterator(cursor), "moveNext") => {
                                    return Ok(Value::Bool(cursor.borrow_mut().move_next()));
                                }
                                (Value::Iterator(_), "close") => return Ok(Value::Void),
                                (Value::List(values) | Value::Set(values), "iterator") => {
                                    let state = IteratorState::Collection {
                                        values: Rc::clone(values),
                                        index: -1,
                                    };
                                    return Ok(Value::Iterator(Rc::new(RefCell::new(state))));
                                }
                                _ => {}
                            }
                        }
                        if let Value::Map(entries) = &receiver {
                            let entries = entries.borrow();
                            match member.text.as_str() {
                                "containsKey" => {
                                    let wanted = arguments.first().cloned().ok_or_else(|| {
                                        RuntimeError::new("Map.containsKey requires one key")
                                    })?;
                                    return Ok(Value::Bool(
                                        entries.iter().any(|entry| values_equal(&entry.0, &wanted)),
                                    ));
                                }
                                "get" => {
                                    let wanted = arguments.first().cloned().ok_or_else(|| {
                                        RuntimeError::new("Map.get requires one key")
                                    })?;
                                    return Ok(entries
                                        .iter()
                                        .find(|entry| values_equal(&entry.0, &wanted))
                                        .map(|entry| entry.1.clone())
                                        .unwrap_or(Value::Null));
                                }
                                "keys" => {
                                    return Ok(Value::list(
                                        entries.iter().map(|entry| entry.0.clone()).collect(),
                                    ))
                                }
                                "values" => {
                                    return Ok(Value::list(
                                        entries.iter().map(|entry| entry.1.clone()).collect(),
                                    ))
                                }
                                "length" => return Ok(Value::Int(entries.len() as i64)),
                                "isEmpty" => return Ok(Value::Bool(entries.is_empty())),
                                _ => {}
                            }
                        }
                        // `Map.remove(key)`：就地删（Map 是引用语义 Rc<RefCell<..>>，
                        // 所以这里拿可变借用直接改）。
                        if let Value::Map(entries) = &receiver {
                            if member.text == "remove" {
                                let wanted = arguments.first().cloned().ok_or_else(|| {
                                    RuntimeError::new("Map.remove requires one key")
                                })?;
                                let mut guard = entries.borrow_mut();
                                let before = guard.len();
                                guard.retain(|entry| !values_equal(&entry.0, &wanted));
                                return Ok(Value::Bool(guard.len() != before));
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
                                        [Value::Int(start), Value::Int(end)] =>
                                            scalar_substring(value, *start, *end)
                                                .map(|part| Value::String(part.to_owned()))
                                                .ok_or_else(|| RuntimeError::typed(
                                                    "RangeError", "String range out of range",
                                                )),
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
                                _ => {}
                            }
                        }
                        if let Value::Object(id) = receiver {
                            if self.has_instance_method(id, &member.text) {
                                return self.call_method(id, &member.text, arguments);
                            }
                            // 对象字段里存着函数值（`void Function() cb;`）也能直接调用：
                            // `this.cb();` 是 GUI 回调的标准写法。
                            if let Some(field_value) = self.world.objects.get(id).and_then(|value| value.fields.get(&member.text)).cloned() {
                                match field_value {
                                    Value::Function(function) => {
                                        return self.call_function(&function, arguments);
                                    }
                                    Value::Closure { function, captures } => {
                                        return self.call_function_with_captures(
                                            &function, arguments, captures,
                                        );
                                    }
                                    Value::Null => {
                                        return Err(RuntimeError::new(format!(
                                            "cannot call `{}`: function value is null",
                                            member.text
                                        )));
                                    }
                                    _ => {}
                                }
                            }
                        }
                        if let Some(method) = self.find_extension_method(object, &receiver, &member.text) {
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
            | "StateError"
            | "IOException" => Some("Error"),
            // Runtime-only exception types: they are raised by the runtime but
            // never declared in a program, so they need an explicit parent or
            // `catch (Exception e)` never matches them.
            "HttpException" | "HttpFormatException" | "JsonException" => Some("Exception"),
            "FileNotFoundError" | "FileExistsError" | "PermissionError" => Some("IOException"),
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
            current = self.decls
                .classes
                .get(name.as_str())
                .and_then(|class| class.superclass.as_ref())
                .map(|ty| ty.name.text.clone());
        }
        parent == "Object"
    }

    fn runtime_type_id(&self, name: &str) -> u32 {
        // 与 candle-cir 的 class id 表保持一致（内置表 + 声明顺序号）。
        self.decls.class_ids.get(name).copied().unwrap_or(0)
    }

    fn runtime_parent_name(&self, name: &str) -> Option<String> {
        if name == "Object" {
            return None;
        }
        if matches!(name, "String" | "Type") {
            return Some("Object".into());
        }
        self.decls.classes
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
