impl<'a> FunctionBuilder<'a> {
    // Match before lowering the receiver. Ordinary Array methods fall through to
    // virtual dispatch, where evaluating the receiver again would repeat its effects.
    fn lower_array_builtin(
        &mut self,
        class: &ClassLayout,
        object: Option<&Expression>,
        name: &str,
        arguments: &[Expression],
    ) -> Result<Option<ValueId>, LowerError> {
        let type_id = class.id;
        let array_type = CirType::Object(type_id);
        // Empty literals have no element type of their own. Allocate their
        // scalar storage using the specialized signature, including `_view`'s
        // implicit receiver when indexing the parameter list.
        let lower_list = |builder: &mut Self, index: usize, expr: &Expression| {
            let expected = class
                .methods
                .get(name)
                .and_then(|hidden| builder.signatures.get(hidden))
                .and_then(|signature| signature.parameters.get(index))
                .copied()
                .ok_or_else(|| error(format!("missing Array.{name} parameter type")))?;
            builder.lower_expression_as(expr, expected)
        };
        let (result, instruction) = match (name, object, arguments) {
            ("_allocate", None, [shape, dtype]) => {
                let shape = lower_list(self, 0, shape)?;
                self.lower_expression(dtype)?;
                let result = self.value(array_type);
                (
                    result,
                    Instruction::ArrayAllocate {
                        result,
                        type_id,
                        shape,
                        dtype: 2, // double storage
                    },
                )
            }
            ("_from_buffer", None, [data, shape]) => {
                let data = lower_list(self, 0, data)?;
                let shape = lower_list(self, 1, shape)?;
                let result = self.value(array_type);
                (
                    result,
                    Instruction::ArrayFromBuffer {
                        result,
                        type_id,
                        data,
                        shape,
                    },
                )
            }
            ("_get_flat", Some(object), [index]) => {
                let array = self.lower_expression(object)?;
                let index = self.lower_expression_as(index, CirType::Int)?;
                let result = self.value(CirType::Double);
                (
                    result,
                    Instruction::ArrayGetFlat {
                        result,
                        array,
                        index,
                    },
                )
            }
            (
                "_raw_add" | "_raw_sub" | "_raw_mul" | "_raw_div" | "_blas_matmul" | "_blas_fast" | "_blas_solve" | "_raw_dot",
                Some(object),
                [other],
            ) => {
                let left = self.lower_expression(object)?;
                let right = self.lower_expression(other)?;
                let result = self.value(if name == "_raw_dot" {
                    CirType::Double
                } else {
                    array_type
                });
                let op = match name {
                    "_raw_add" => Instruction::ArrayAdd {
                        result,
                        left,
                        right,
                    },
                    "_raw_sub" => Instruction::ArraySub {
                        result,
                        left,
                        right,
                    },
                    "_raw_mul" => Instruction::ArrayMul {
                        result,
                        left,
                        right,
                    },
                    "_raw_div" => Instruction::ArrayDiv {
                        result,
                        left,
                        right,
                    },
                    "_blas_fast" => Instruction::ArrayFastMatmul { result, left, right },
                    "_blas_solve" => Instruction::ArraySolve { result, left, right },
                    "_blas_matmul" => Instruction::ArrayMatmul {
                        result,
                        left,
                        right,
                    },
                    "_raw_dot" => Instruction::ArrayDot {
                        result,
                        left,
                        right,
                    },
                    _ => unreachable!(),
                };
                (result, op)
            }
            ("_raw_sum" | "_raw_min" | "_raw_max", Some(object), []) => {
                let array = self.lower_expression(object)?;
                let result = self.value(CirType::Double);
                let op = match name {
                    "_raw_sum" => Instruction::ArraySum { result, array },
                    "_raw_min" => Instruction::ArrayMin { result, array },
                    "_raw_max" => Instruction::ArrayMax { result, array },
                    _ => unreachable!(),
                };
                (result, op)
            }
            ("_raw_convolve", Some(object), [kernel, mode]) => {
                let array = self.lower_expression(object)?;
                let kernel = self.lower_expression(kernel)?;
                let mode = self.lower_expression_as(mode, CirType::Int)?;
                let result = self.value(array_type);
                (result, Instruction::ArrayConvolve { result, array, kernel, mode })
            }
            ("_raw_variance", Some(object), [mean]) => {
                let array = self.lower_expression(object)?;
                let mean = self.lower_expression_as(mean, CirType::Double)?;
                let result = self.value(CirType::Double);
                (
                    result,
                    Instruction::ArraySquaredDeviations {
                        result,
                        array,
                        mean,
                    },
                )
            }
            ("_raw_copy", Some(object), []) => {
                let array = self.lower_expression(object)?;
                let result = self.value(array_type);
                (result, Instruction::ArrayCopy { result, array })
            }
            ("_raw_transpose", Some(object), []) => {
                let array = self.lower_expression(object)?;
                let result = self.value(array_type);
                (result, Instruction::ArrayTranspose { result, array })
            }
            ("_raw_fill", Some(object), [value]) => {
                let array = self.lower_expression(object)?;
                let value = self.lower_expression_as(value, CirType::Double)?;
                let result = self.value(array_type);
                (
                    result,
                    Instruction::ArrayFill {
                        result,
                        array,
                        value,
                    },
                )
            }
            ("_raw_iota", Some(object), [start, step]) => {
                let array = self.lower_expression(object)?;
                let start = self.lower_expression_as(start, CirType::Double)?;
                let step = self.lower_expression_as(step, CirType::Double)?;
                let result = self.value(array_type);
                (
                    result,
                    Instruction::ArrayIota {
                        result,
                        array,
                        start,
                        step,
                    },
                )
            }
            ("_parallel_map", Some(object), [callback]) => {
                let array = self.lower_expression(object)?;
                let closure = self.lower_expression_as(callback, CirType::Function)?;
                let result = self.value(array_type);
                (
                    result,
                    Instruction::ArrayParallelMap {
                        result,
                        array,
                        closure,
                    },
                )
            }
            ("_parallel_reduce", Some(object), [callback, initial]) => {
                let array = self.lower_expression(object)?;
                let closure = self.lower_expression_as(callback, CirType::Function)?;
                let initial = self.lower_expression_as(initial, CirType::Double)?;
                let result = self.value(CirType::Double);
                (
                    result,
                    Instruction::ArrayParallelReduce {
                        result,
                        array,
                        closure,
                        initial,
                    },
                )
            }
            ("_view", Some(object), [shape, strides, offset]) => {
                let array = self.lower_expression(object)?;
                let new_shape = lower_list(self, 1, shape)?;
                let strides = lower_list(self, 2, strides)?;
                let offset = self.lower_expression_as(offset, CirType::Int)?;
                let result = self.value(array_type);
                (
                    result,
                    Instruction::ArrayView {
                        result,
                        array,
                        new_shape,
                        strides,
                        offset,
                    },
                )
            }
            _ => return Ok(None),
        };
        self.emit(instruction);
        self.propagate_pending_exception_now()?;
        Ok(Some(result))
    }
}
