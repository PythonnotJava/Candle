// Alias handles share mutations. New views and callback inputs retain a
// read-only snapshot until the next write, even if a callback mutates an alias.
fn numeric_array(values: Rc<Vec<f64>>, shape: Rc<[i64]>) -> Value {
    Value::Array {
        data: Rc::new(RefCell::new(values)),
        shape,
    }
}

fn array_range(message: &str) -> RuntimeError {
    RuntimeError::typed("RangeError", message)
}

fn array_number(value: &Value) -> Result<f64, RuntimeError> {
    match value {
        Value::Double(v) => Ok(*v),
        Value::Int(v) => Ok(*v as f64),
        _ => Err(RuntimeError::new("array element must be double")),
    }
}

fn array_shape(value: &Value) -> Result<Vec<i64>, RuntimeError> {
    let Value::List(values) = value else {
        return Err(RuntimeError::new(
            "array shape or strides must be a List<int>",
        ));
    };
    values
        .borrow()
        .iter()
        .map(|value| match value {
            Value::Int(v) => Ok(*v),
            _ => Err(array_range("Array dimension must be an integer")),
        })
        .collect()
}

fn array_size(shape: &[i64]) -> Result<usize, RuntimeError> {
    let size = shape.iter().rev().try_fold(1usize, |size, &axis| {
        let length = usize::try_from(axis).map_err(|_| array_range("Invalid array dimension"))?;
        size.checked_mul(length)
            .ok_or_else(|| array_range("Array size overflow"))
    })?;
    if size > (isize::MAX as usize) / size_of::<f64>() {
        return Err(array_range("Array size overflow"));
    }
    Ok(size)
}

fn array_buffer(length: usize) -> Result<Vec<f64>, RuntimeError> {
    let mut data = Vec::new();
    data.try_reserve_exact(length)
        .map_err(|_| array_range("Array allocation failed"))?;
    Ok(data)
}

fn array_filled(length: usize, value: f64) -> Result<Vec<f64>, RuntimeError> {
    let mut data = array_buffer(length)?;
    data.resize(length, value);
    Ok(data)
}

// Match the native kernel's operation order, including the short final block.
// Grouping must be independent of how many worker threads a backend uses.
fn array_sum(values: &[f64], term: impl Fn(usize, f64) -> f64) -> f64 {
    const BLOCK: usize = 8192;
    let mut total = 0.0;
    for (block, values) in values.chunks(BLOCK).enumerate() {
        let mut index = block * BLOCK;
        let mut lanes = [0.0; 8];
        let mut groups = values.chunks_exact(lanes.len());
        for group in &mut groups {
            for (lane, &value) in lanes.iter_mut().zip(group) {
                *lane += term(index, value);
                index += 1;
            }
        }
        let mut sum = lanes.iter().sum::<f64>();
        for &value in groups.remainder() {
            sum += term(index, value);
            index += 1;
        }
        total += sum;
    }
    total
}

fn array_view(
    source: &Rc<Vec<f64>>,
    shape: Vec<i64>,
    strides: &[i64],
    offset: i64,
) -> Result<Value, RuntimeError> {
    let size = array_size(&shape)?;
    if strides.is_empty() {
        // The public reshape API uses the empty-strides sentinel. Reshaping
        // preserves every element, unlike a general strided slice.
        if offset != 0 || size != source.len() {
            return Err(array_range("Array reshape size mismatch"));
        }
        return Ok(numeric_array(source.clone(), shape.into()));
    }
    if shape.len() != strides.len() {
        return Err(array_range("Array view stride rank mismatch"));
    }
    let start = usize::try_from(offset).map_err(|_| array_range("Array view out of range"))?;
    if start > source.len() {
        return Err(array_range("Array view out of range"));
    }
    if size == 0 {
        return Ok(numeric_array(Rc::new(Vec::new()), shape.into()));
    }

    // Validate the extrema of the affine index before allocating anything.
    // Each term fits i128. Reject it immediately if either end leaves the
    // source, keeping both partial sums bounded even for very high ranks.
    let (mut lo, mut hi) = (i128::from(offset), i128::from(offset));
    let mut contiguous = true;
    let mut expected_stride = 1;
    for (&axis, &stride) in shape.iter().zip(strides).rev() {
        let span = i128::from(axis - 1) * i128::from(stride);
        lo += span.min(0);
        hi += span.max(0);
        if lo < 0 || hi >= source.len() as i128 {
            return Err(array_range("Array view out of range"));
        }
        contiguous &= axis <= 1 || stride == expected_stride;
        expected_stride *= axis;
    }
    let data = if contiguous && start == 0 && size == source.len() {
        source.clone()
    } else {
        let mut data = array_buffer(size)?;
        if contiguous {
            data.extend_from_slice(&source[start..start + size]);
        } else {
            for position in 0..size {
                let mut remainder = position;
                let mut index = offset;
                for (&axis, &stride) in shape.iter().zip(strides).rev() {
                    index += (remainder % axis as usize) as i64 * stride;
                    remainder /= axis as usize;
                }
                data.push(source[index as usize]);
            }
        }
        Rc::new(data)
    };
    Ok(numeric_array(data, shape.into()))
}

impl<'a> Interpreter<'a, '_> {
    /// Native kernels may run on multiple workers. The reference interpreter
    /// invokes callbacks in source order, preserving normal scope unwinding.
    fn call_array_method(
        &mut self,
        receiver: &Value,
        name: &str,
        arguments: Vec<Value>,
    ) -> Result<Value, RuntimeError> {
        let Value::Array { data, shape } = receiver else {
            return Err(RuntimeError::new("array method requires an Array"));
        };
        let with_shape = |values| numeric_array(Rc::new(values), shape.clone());
        let result = match (name, arguments.as_slice()) {
            ("_get_flat", [Value::Int(index)]) => {
                let index =
                    usize::try_from(*index).map_err(|_| array_range("Array index out of range"))?;
                let value = data
                    .borrow()
                    .get(index)
                    .copied()
                    .ok_or_else(|| array_range("Array index out of range"))?;
                Value::Double(value)
            }
            ("_set_flat", [Value::Int(index), value]) => {
                let index =
                    usize::try_from(*index).map_err(|_| array_range("Array index out of range"))?;
                let mut values = data.borrow_mut();
                if index >= values.len() {
                    return Err(array_range("Array index out of range"));
                }
                Rc::make_mut(&mut values)[index] = array_number(value)?;
                Value::Void
            }
            ("_raw_fill", [value]) => {
                let value = array_number(value)?;
                let mut values = data.borrow_mut();
                if let Some(buffer) = Rc::get_mut(&mut values) {
                    buffer.fill(value);
                } else {
                    // A complete overwrite needn't copy the previous snapshot.
                    *values = Rc::new(array_filled(values.len(), value)?);
                }
                receiver.clone()
            }
            ("_raw_iota", [start, step]) => {
                let (start, step) = (array_number(start)?, array_number(step)?);
                let mut values = data.borrow_mut();
                let sequence = (0..values.len()).map(|index| start + index as f64 * step);
                if let Some(buffer) = Rc::get_mut(&mut values) {
                    for (dst, value) in buffer.iter_mut().zip(sequence) {
                        *dst = value;
                    }
                } else {
                    let mut buffer = array_buffer(values.len())?;
                    buffer.extend(sequence);
                    *values = Rc::new(buffer);
                }
                receiver.clone()
            }
            ("_raw_copy", []) => with_shape(data.borrow().as_ref().clone()),
            ("_raw_sum", []) => Value::Double(array_sum(&data.borrow(), |_, x| x)),
            ("_raw_max", []) => Value::Double(
                data.borrow()
                    .iter()
                    .copied()
                    .fold(f64::NEG_INFINITY, f64::max),
            ),
            ("_raw_min", []) => {
                Value::Double(data.borrow().iter().copied().fold(f64::INFINITY, f64::min))
            }
            ("_raw_convolve", [Value::Array { data: kernel, shape: dims }, Value::Int(mode)]) => {
                let input = data.borrow();
                let weights = kernel.borrow();
                let plan = candle_stdlib::convolution::Convolution::new(
                    &input, shape, &weights, dims, *mode,
                ).map_err(array_range)?;
                let shape = plan.shape();
                let mut output = array_filled(array_size(&shape)?, 0.0)?;
                plan.accumulate(0, &mut output);
                numeric_array(Rc::new(output), Rc::from(shape))
            }
            ("_raw_variance", [mean]) => {
                let mean = array_number(mean)?;
                Value::Double(array_sum(&data.borrow(), |_, x| {
                    let delta = x - mean;
                    delta * delta
                }))
            }
            (
                "_raw_add" | "_raw_sub" | "_raw_mul" | "_raw_div" | "_raw_dot",
                [
                    Value::Array {
                        data: other,
                        shape: other_shape,
                    },
                ],
            ) => {
                if shape != other_shape {
                    return Err(array_range("Array shape mismatch"));
                }
                let left = data.borrow();
                let right = other.borrow();
                let pairs = left.iter().zip(right.iter());
                match name {
                    "_raw_dot" => Value::Double(array_sum(&left, |i, x| x * right[i])),
                    "_raw_add" => with_shape(pairs.map(|(x, y)| x + y).collect()),
                    "_raw_sub" => with_shape(pairs.map(|(x, y)| x - y).collect()),
                    "_raw_mul" => with_shape(pairs.map(|(x, y)| x * y).collect()),
                    _ => with_shape(pairs.map(|(x, y)| x / y).collect()),
                }
            }
            ("_raw_transpose", []) => {
                let [rows, cols] = shape.as_ref() else {
                    return Err(array_range("transpose requires a 2-D array"));
                };
                let values = data.borrow();
                let mut result = array_filled(values.len(), 0.0)?;
                if !result.is_empty() {
                    for (row, items) in values.chunks_exact(*cols as usize).enumerate() {
                        for (column, &value) in items.iter().enumerate() {
                            result[column * *rows as usize + row] = value;
                        }
                    }
                }
                numeric_array(Rc::new(result), Rc::from([*cols, *rows]))
            }
            (
                "_blas_solve",
                [Value::Array { data: rhs, shape: dims }],
            ) => {
                let result = candle_stdlib::panum::solve(
                    shape, &data.borrow(), dims, &rhs.borrow(),
                ).map_err(array_range)?;
                numeric_array(Rc::new(result), dims.clone())
            }
            (
                "_blas_matmul" | "_blas_fast",
                [
                    Value::Array {
                        data: other,
                        shape: other_shape,
                    },
                ],
            ) => {
                let ([rows, inner], [inner_b, columns]) = (shape.as_ref(), other_shape.as_ref())
                else {
                    return Err(array_range("matmul requires 2-D arrays"));
                };
                if inner != inner_b {
                    return Err(array_range("matmul inner dimensions differ"));
                }
                let shape = [*rows, *columns];
                let mut result = array_filled(array_size(&shape)?, 0.0)?;
                let (inner, columns) = (*inner as usize, *columns as usize);
                if !result.is_empty() && inner != 0 {
                    let left = data.borrow();
                    let right = other.borrow();
                    // Updating contiguous rows avoids a strided read from B.
                    for (a, out) in left
                        .chunks_exact(inner)
                        .zip(result.chunks_exact_mut(columns))
                    {
                        for (&coefficient, b) in a.iter().zip(right.chunks_exact(columns)) {
                            for (dst, &value) in out.iter_mut().zip(b) {
                                *dst += coefficient * value;
                            }
                        }
                    }
                }
                numeric_array(Rc::new(result), Rc::from(shape))
            }
            ("_parallel_map", [callback]) => {
                let values = data.borrow().clone();
                let mut mapped = array_buffer(values.len())?;
                for &value in values.iter() {
                    mapped.push(self.array_callback(callback, vec![Value::Double(value)])?);
                }
                with_shape(mapped)
            }
            ("_parallel_reduce", [callback, initial]) => {
                let values = data.borrow().clone();
                let mut accumulator = array_number(initial)?;
                for &value in values.iter() {
                    accumulator = self.array_callback(
                        callback,
                        vec![Value::Double(accumulator), Value::Double(value)],
                    )?;
                }
                Value::Double(accumulator)
            }
            ("_view", [new_shape, strides, Value::Int(offset)]) => array_view(
                &data.borrow(),
                array_shape(new_shape)?,
                &array_shape(strides)?,
                *offset,
            )?,
            _ => return self.call_array_class_method(receiver, name, arguments),
        };
        Ok(result)
    }

    fn array_callback(&mut self, callback: &Value, args: Vec<Value>) -> Result<f64, RuntimeError> {
        array_number(&self.invoke_callback(callback, args)?)
    }

    /// Run a regular method from its class body. The declarations are immutable
    /// and live for the duration of the interpreter, so no AST clone is needed.
    fn call_array_class_method(
        &mut self,
        receiver: &Value,
        name: &str,
        arguments: Vec<Value>,
    ) -> Result<Value, RuntimeError> {
        let class = self.decls
            .classes
            .get("Array__double")
            .copied()
            .or_else(|| {
                self.decls.classes
                    .iter()
                    .find_map(|(name, class)| name.starts_with("Array__").then_some(*class))
            })
            .ok_or_else(|| RuntimeError::new("typeof Array class is missing"))?;
        let method = class
            .methods
            .iter()
            .find(|method| method.function.name.text == name)
            .ok_or_else(|| RuntimeError::new(format!("unknown Array method `{name}`")))?;
        if method.function.parameters.len() != arguments.len() {
            return Err(RuntimeError::new("wrong Array method argument count"));
        }
        self.push_scope();
        let flow = (|| {
            self.define("this", receiver.clone(), false)?;
            for (parameter, value) in method.function.parameters.iter().zip(arguments) {
                self.define_typed(&parameter.name.text, value, true, &parameter.ty)?;
            }
            self.execute_block_contents(&method.function.body)
        })();
        self.pop_scope();
        Ok(match flow? {
            Flow::Return(value) => value,
            Flow::Continue => Value::Void,
            _ => return Err(RuntimeError::new("control flow escaped an Array method")),
        })
    }

    fn call_array_static(
        &mut self,
        class_name: &str,
        name: &str,
        arguments: &[Value],
    ) -> Result<Option<Value>, RuntimeError> {
        if !class_name.starts_with("Array__") && class_name != "Array" {
            return Ok(None);
        }
        match (name, arguments) {
            ("_allocate", [shape, _dtype]) => {
                let shape = array_shape(shape)?;
                let values = array_filled(array_size(&shape)?, 0.0)?;
                Ok(Some(numeric_array(Rc::new(values), shape.into())))
            }
            ("_from_buffer", [Value::List(values), shape]) => {
                let shape = array_shape(shape)?;
                let values = values.borrow();
                if array_size(&shape)? != values.len() {
                    return Err(array_range("Array buffer length does not match shape"));
                }
                let mut data = array_buffer(values.len())?;
                for value in values.iter() {
                    data.push(array_number(value)?);
                }
                Ok(Some(numeric_array(Rc::new(data), shape.into())))
            }
            _ => Ok(None),
        }
    }
}
