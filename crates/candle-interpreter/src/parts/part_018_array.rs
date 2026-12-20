impl<'a> Interpreter<'a> {
    /// Dispatch a panum `Array<T>` method.
    ///
    /// The native backend lowers the 15 `@builtin` primitives to `candle_array_*`
    /// runtime calls and runs the rest of the class as ordinary Candle code. The
    /// interpreter has to mirror both halves: primitives here, plain methods by
    /// executing the class body with `this` bound to the array value.
    fn call_array_method(
        &mut self,
        receiver: &Value,
        name: &str,
        arguments: Vec<Value>,
    ) -> Result<Value, RuntimeError> {
        if let Some(value) = self.call_array_primitive(receiver, name, &arguments)? {
            return Ok(value);
        }
        self.call_array_class_method(receiver, name, arguments)
    }

    /// The `@builtin` primitives: the interpreter equivalent of `candle_array_*`.
    /// Returns `None` for anything that is not a primitive.
    fn call_array_primitive(
        &mut self,
        receiver: &Value,
        name: &str,
        arguments: &[Value],
    ) -> Result<Option<Value>, RuntimeError> {
        let Value::Array { data, shape } = receiver.clone() else {
            return Err(RuntimeError::new("array method requires an Array"));
        };
        let index_of = |value: &Value| -> Result<usize, RuntimeError> {
            match value {
                Value::Int(index) => Ok(*index as usize),
                _ => Err(RuntimeError::new("array index must be int")),
            }
        };
        let element_of = |value: &Value| -> Result<f64, RuntimeError> {
            match value {
                Value::Double(value) => Ok(*value),
                Value::Int(value) => Ok(*value as f64),
                _ => Err(RuntimeError::new("array element must be double")),
            }
        };
        let result = match name {
            "_get_flat" => {
                let index = index_of(&arguments[0])?;
                Value::Double(data.borrow().get(index).copied().unwrap_or(0.0))
            }
            "_set_flat" => {
                let index = index_of(&arguments[0])?;
                let value = element_of(&arguments[1])?;
                let mut buffer = data.borrow_mut();
                if index < buffer.len() {
                    buffer[index] = value;
                }
                Value::Void
            }
            "_raw_sum" => Value::Double(data.borrow().iter().sum()),
            "_raw_max" => Value::Double(
                data.borrow()
                    .iter()
                    .copied()
                    .fold(f64::NEG_INFINITY, f64::max),
            ),
            "_raw_min" => Value::Double(
                data.borrow().iter().copied().fold(f64::INFINITY, f64::min),
            ),
            "_raw_add" | "_raw_sub" | "_raw_mul" | "_raw_div" => {
                let Value::Array { data: other, .. } = &arguments[0] else {
                    return Err(RuntimeError::new("array operand must be an Array"));
                };
                let left = data.borrow();
                let right = other.borrow();
                let combined: Vec<f64> = left
                    .iter()
                    .zip(right.iter())
                    .map(|(left, right)| match name {
                        "_raw_add" => left + right,
                        "_raw_sub" => left - right,
                        "_raw_mul" => left * right,
                        _ => left / right,
                    })
                    .collect();
                Value::Array {
                    data: Rc::new(std::cell::RefCell::new(combined)),
                    shape,
                }
            }
            "_blas_matmul" => {
                let Value::Array {
                    data: other,
                    shape: other_shape,
                } = &arguments[0]
                else {
                    return Err(RuntimeError::new("matmul requires an Array"));
                };
                if shape.len() != 2 || other_shape.len() != 2 {
                    return Err(RuntimeError::new("matmul requires 2-D arrays"));
                }
                let (rows, inner) = (shape[0] as usize, shape[1] as usize);
                let columns = other_shape[1] as usize;
                let left = data.borrow();
                let right = other.borrow();
                let mut result = vec![0.0f64; rows * columns];
                for row in 0..rows {
                    for column in 0..columns {
                        let mut sum = 0.0;
                        for step in 0..inner {
                            sum += left[row * inner + step] * right[step * columns + column];
                        }
                        result[row * columns + column] = sum;
                    }
                }
                Value::Array {
                    data: Rc::new(std::cell::RefCell::new(result)),
                    shape: vec![rows as i64, columns as i64],
                }
            }
            "_parallel_map" => {
                let Value::Closure {
                    function, captures, ..
                } = &arguments[0]
                else {
                    return Err(RuntimeError::new("_parallel_map requires a lambda"));
                };
                let values = data.borrow().clone();
                let mut mapped = Vec::with_capacity(values.len());
                for value in values {
                    let outcome = self.call_function_with_captures(
                        &function.clone(),
                        vec![Value::Double(value)],
                        captures.clone(),
                    )?;
                    match outcome {
                        Value::Double(value) => mapped.push(value),
                        Value::Int(value) => mapped.push(value as f64),
                        other => {
                            return Err(RuntimeError::new(format!(
                                "_parallel_map lambda must return double, got {other}"
                            )))
                        }
                    }
                }
                Value::Array {
                    data: Rc::new(std::cell::RefCell::new(mapped)),
                    shape,
                }
            }
            "_parallel_reduce" => {
                let Value::Closure {
                    function, captures, ..
                } = &arguments[0]
                else {
                    return Err(RuntimeError::new("_parallel_reduce requires a lambda"));
                };
                let mut accumulator = match arguments.get(1) {
                    Some(Value::Double(value)) => *value,
                    Some(Value::Int(value)) => *value as f64,
                    _ => 0.0,
                };
                let values = data.borrow().clone();
                for value in values {
                    let reduced = self.call_function_with_captures(
                        &function.clone(),
                        vec![Value::Double(accumulator), Value::Double(value)],
                        captures.clone(),
                    )?;
                    match reduced {
                        Value::Double(value) => accumulator = value,
                        Value::Int(value) => accumulator = value as f64,
                        other => {
                            return Err(RuntimeError::new(format!(
                                "_parallel_reduce lambda must return double, got {other}"
                            )))
                        }
                    }
                }
                Value::Double(accumulator)
            }
            "_view" => {
                let Value::List(new_shape) = &arguments[0] else {
                    return Err(RuntimeError::new("_view requires a shape list"));
                };
                let view_shape: Vec<i64> = new_shape
                    .iter()
                    .filter_map(|value| match value {
                        Value::Int(value) => Some(*value),
                        _ => None,
                    })
                    .collect();
                let offset = index_of(&arguments[2])?;
                let size: usize = view_shape.iter().map(|value| *value as usize).product();
                let source = data.borrow();
                let view: Vec<f64> = (0..size)
                    .map(|position| source.get(offset + position).copied().unwrap_or(0.0))
                    .collect();
                Value::Array {
                    data: Rc::new(std::cell::RefCell::new(view)),
                    shape: view_shape,
                }
            }
            _ => return Ok(None),
        };
        Ok(Some(result))
    }

    /// Run a plain (non-`@builtin`) `Array<T>` method from the class body.
    fn call_array_class_method(
        &mut self,
        receiver: &Value,
        name: &str,
        arguments: Vec<Value>,
    ) -> Result<Value, RuntimeError> {
        let class_name = self
            .classes
            .keys()
            .find(|candidate| candidate.starts_with("Array__"))
            .cloned()
            .ok_or_else(|| RuntimeError::new("typeof Array class is missing"))?;
        let method = self
            .classes
            .get(class_name.clone())
            .and_then(|class| {
                class
                    .methods
                    .iter()
                    .find(|method| method.function.name.text == name)
            })
            .cloned()
            .ok_or_else(|| RuntimeError::new(format!("unknown Array method `{name}`")))?;
        if method.function.parameters.len() != arguments.len() {
            return Err(RuntimeError::new("wrong Array method argument count"));
        }
        self.push_scope();
        self.define("this", receiver.clone(), false)?;
        for (parameter, value) in method.function.parameters.iter().zip(arguments) {
            self.define(&parameter.name.text, value, true)?;
        }
        let flow = self.execute_block_contents(&method.function.body);
        self.pop_scope();
        Ok(match flow? {
            Flow::Return(value) => value,
            Flow::Continue => Value::Void,
            _ => return Err(RuntimeError::new("control flow escaped an Array method")),
        })
    }

    /// `Array<T>._allocate(...)` / `._from_buffer(...)`.
    fn call_array_static(
        &mut self,
        class_name: &str,
        name: &str,
        arguments: &[Value],
    ) -> Result<Option<Value>, RuntimeError> {
        if !class_name.starts_with("Array") {
            return Ok(None);
        }
        let shape_of = |value: &Value| -> Result<Vec<i64>, RuntimeError> {
            let Value::List(values) = value else {
                return Err(RuntimeError::new("array shape must be a List<int>"));
            };
            Ok(values
                .iter()
                .filter_map(|value| match value {
                    Value::Int(value) => Some(*value),
                    _ => None,
                })
                .collect())
        };
        match name {
            "_allocate" => {
                let shape = shape_of(&arguments[0])?;
                let size: usize = shape.iter().map(|value| *value as usize).product();
                Ok(Some(Value::Array {
                    data: Rc::new(std::cell::RefCell::new(vec![0.0f64; size])),
                    shape,
                }))
            }
            "_from_buffer" => {
                let Value::List(values) = &arguments[0] else {
                    return Err(RuntimeError::new("_from_buffer requires a List"));
                };
                let data: Vec<f64> = values
                    .iter()
                    .map(|value| match value {
                        Value::Double(value) => *value,
                        Value::Int(value) => *value as f64,
                        _ => 0.0,
                    })
                    .collect();
                let shape = shape_of(&arguments[1])?;
                Ok(Some(Value::Array {
                    data: Rc::new(std::cell::RefCell::new(data)),
                    shape,
                }))
            }
            _ => Ok(None),
        }
    }
}
