// Resolving a write location captures handles, not borrowed RefCells. In
// particular, f()[g()] += h() must call f and g once, read the old value,
// then run h and finally store through the original receiver and key.
enum Place<'e> {
    Local(&'e str),
    Static(String),
    Field(usize, &'e str),
    Indexed(Value, Value, &'e Expression),
    Cell(Rc<RefCell<Value>>),
}

impl Interpreter<'_, '_> {
    fn resolve_place<'e>(&mut self, target: &'e Expression) -> Result<Place<'e>, RuntimeError> {
        match target {
            Expression::Name(name) => {
                // Locals shadow implicit static fields.
                if let Some(owner) = self.current_class.last().and_then(Option::as_deref) {
                    if !self.scopes.iter().rev().any(|s| s.contains_key(&name.text)) {
                        let key = format!("{owner}::{}", name.text);
                        if self.world.static_fields.contains_key(&key) {
                            return Ok(Place::Static(key));
                        }
                    }
                }
                Ok(Place::Local(&name.text))
            }
            Expression::Index { object, index, .. } => {
                let receiver = self.evaluate(object)?;
                let key = self.evaluate(index)?;
                Ok(Place::Indexed(receiver, key, object))
            }
            Expression::CellGet { cell, .. } => match self.evaluate(cell)? {
                Value::Cell(value) => Ok(Place::Cell(value)),
                _ => Err(RuntimeError::new("capture is not a cell")),
            },
            Expression::Member { object, member, .. } => {
                if let Expression::Name(owner) = object.as_ref() {
                    if self.decls.classes.contains_key(owner.text.as_str()) {
                        let key = format!("{}::{}", owner.text, member.text);
                        if self.world.static_fields.contains_key(&key) {
                            return Ok(Place::Static(key));
                        }
                    }
                }
                let Value::Object(id) = self.evaluate(object)? else {
                    return Err(RuntimeError::new("field assignment requires an object"));
                };
                Ok(Place::Field(id, &member.text))
            }
            Expression::Group { expression, .. } => self.resolve_place(expression),
            _ => Err(RuntimeError::new("invalid assignment target")),
        }
    }

    fn read_place(&mut self, target: &Place<'_>) -> Result<Value, RuntimeError> {
        match target {
            Place::Local(name) => self.get(name),
            Place::Static(key) => self.world
                .static_fields
                .get(key)
                .map(|slot| slot.value.clone())
                .ok_or_else(|| RuntimeError::new("static field is not initialized")),
            Place::Field(id, name) => self.world
                .objects
                .get(*id)
                .and_then(|obj| obj.fields.get(*name))
                .cloned()
                .ok_or_else(|| RuntimeError::new(format!("unknown field `{name}`"))),
            Place::Cell(value) => Ok(value.borrow().clone()),
            Place::Indexed(object, index, expr) => self.read_index(object, index, expr),
        }
    }

    fn read_index(
        &mut self,
        receiver: &Value,
        key: &Value,
        expr: &Expression,
    ) -> Result<Value, RuntimeError> {
        match (receiver, key) {
            (Value::Object(id), _) => {
                let method = self
                    .operator_method(*id, expr, "__get__")
                    .ok_or_else(|| RuntimeError::new("value is not indexable"))?;
                self.invoke_method(*id, method, vec![key.clone()])
            }
            (Value::Map(entries), _) => entries
                .borrow()
                .iter()
                .find(|(k, _)| values_equal(k, key))
                .map(|(_, v)| v.clone())
                .ok_or_else(|| RuntimeError::typed("KeyError", "Map key not found")),
            (Value::List(values), Value::Int(i)) => values
                .borrow()
                .get(*i as usize)
                .cloned()
                .ok_or_else(|| RuntimeError::typed("RangeError", "List index out of range")),
            (Value::String(value), Value::Int(i)) => value
                .chars()
                .nth(*i as usize)
                .map(Value::Char)
                .ok_or_else(|| RuntimeError::typed("RangeError", "String index out of range")),
            (Value::List(_) | Value::String(_), _) => Err(RuntimeError::new("index must be int")),
            _ => Err(RuntimeError::new("value is not indexable")),
        }
    }

    fn write_place(&mut self, target: Place<'_>, value: Value) -> Result<(), RuntimeError> {
        match target {
            Place::Local(name) => self.assign(name, value)?,
            Place::Static(key) => {
                let slot = self.world
                    .static_fields
                    .get_mut(&key)
                    .ok_or_else(|| RuntimeError::new("static field is not initialized"))?;
                if !slot.mutable {
                    return Err(RuntimeError::new(format!(
                        "cannot assign to immutable field `{key}`"
                    )));
                }
                slot.value = value;
            }
            Place::Field(id, name) => {
                let field = self.world
                    .objects
                    .get_mut(id)
                    .and_then(|obj| obj.fields.get_mut(name))
                    .ok_or_else(|| RuntimeError::new(format!("unknown field `{name}`")))?;
                *field = value;
            }
            Place::Cell(cell) => *cell.borrow_mut() = value,
            Place::Indexed(Value::Map(entries), key, _) => {
                let mut entries = entries.borrow_mut();
                if let Some((_, slot)) = entries.iter_mut().find(|(k, _)| values_equal(k, &key)) {
                    *slot = value;
                } else {
                    entries.push((key, value));
                }
            }
            Place::Indexed(Value::List(values), Value::Int(i), _) => {
                let mut values = values.borrow_mut();
                let slot = values
                    .get_mut(i as usize)
                    .ok_or_else(|| RuntimeError::typed("RangeError", "List index out of range"))?;
                *slot = value;
            }
            Place::Indexed(Value::Object(id), key, expr) => {
                let method = self.operator_method(id, expr, "__set__").ok_or_else(|| {
                    RuntimeError::new("value does not support indexed assignment")
                })?;
                self.invoke_method(id, method, vec![key, value])?;
            }
            Place::Indexed(_, _, _) => return Err(RuntimeError::new("invalid indexed assignment")),
        }
        Ok(())
    }

    fn evaluate_assignment(
        &mut self,
        target: &Expression,
        operator: AssignmentOperator,
        value: &Expression,
    ) -> Result<Value, RuntimeError> {
        let place = self.resolve_place(target)?;
        let result = match operator {
            AssignmentOperator::Assign => self.evaluate(value)?,
            AssignmentOperator::NullCoalesce => {
                let old = self.read_place(&place)?;
                if !matches!(old, Value::Null) {
                    return Ok(old);
                }
                self.evaluate(value)?
            }
            _ => {
                let old = self.read_place(&place)?;
                let right = self.evaluate(value)?;
                let binary = magic::assignment(operator)
                    .ok_or_else(|| RuntimeError::new("unknown compound assignment"))?;
                if let Some((id, method)) =
                    self.binary_method(&old, target, magic::inplace(operator), &right, value)
                {
                    self.invoke_method(id, method, vec![right])?
                } else {
                    self.apply_binary(old, binary, right, target, value)?
                }
            }
        };
        self.write_place(place, result.clone())?;
        Ok(result)
    }

    fn mutate_by_one(
        &mut self,
        operand: &Expression,
        op: UnaryOperator,
        return_old: bool,
    ) -> Result<Value, RuntimeError> {
        let place = self.resolve_place(operand)?;
        let old = self.read_place(&place)?;
        let amount = if op == UnaryOperator::PreIncrement {
            1
        } else {
            -1
        };
        let new = match old {
            Value::Int(n) => Value::Int(
                n.checked_add(amount)
                    .ok_or_else(|| RuntimeError::new("integer overflow"))?,
            ),
            Value::Double(n) => Value::Double(n + amount as f64),
            Value::Object(id) => self.apply_unary(id, operand, op)?,
            _ => return Err(RuntimeError::new("invalid increment target")),
        };
        // Prefix yields the replacement. Postfix preserves the old handle,
        // even when the replacement method mutates its receiver in place.
        if return_old {
            self.write_place(place, new)?;
            Ok(old)
        } else {
            self.write_place(place, new.clone())?;
            Ok(new)
        }
    }
}
