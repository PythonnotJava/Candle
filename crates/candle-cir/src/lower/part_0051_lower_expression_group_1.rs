impl<'a> FunctionBuilder<'a> {
    fn lower_expression_group_1(&mut self, expression: &Expression) -> Result<ValueId, LowerError> {
        match expression {

            Expression::Const { expression, .. } => self.lower_expression(expression),

            Expression::Await { expression, .. } => {
                if !self.async_resume {
                    return Err(error("await outside async resume"));
                }
                let awaited = self.lower_expression(expression)?;
                let owner_local = self
                    .async_owner
                    .ok_or_else(|| error("async owner missing"))?;
                let owner = self.value(CirType::Ptr);
                self.emit(Instruction::Load {
                    result: owner,
                    local: owner_local,
                });
                let resume_block = self.new_block();
                if self.generator_resume {
                    self.terminate(Terminator::StreamSuspend {
                        owner,
                        awaited,
                        resume_block,
                    });
                } else {
                    self.terminate(Terminator::AsyncSuspend {
                        owner,
                        awaited,
                        resume_block,
                    });
                }
                self.current = resume_block;
                // Resume blocks can be entered by a fresh invocation of the resume
                // function, so no SSA value produced before suspension dominates here.
                let resumed_owner = self.value(CirType::Ptr);
                self.emit(Instruction::Load {
                    result: resumed_owner,
                    local: owner_local,
                });
                let result_type = self
                    .expression_type(expression)
                    .ok()
                    .and_then(|ty| {
                        if let CirType::Object(id) = ty {
                            self.classes
                                .values()
                                .find(|c| c.id == id)
                                .and_then(|c| c.element_type)
                        } else {
                            None
                        }
                    })
                    .ok_or_else(|| error("await requires Future<T>"))?;
                let result = self.value(result_type);
                self.emit(Instruction::AsyncAwaitedValue {
                    result,
                    owner: resumed_owner,
                });
                self.propagate_pending_exception_now()?;
                Ok(result)
            }
            Expression::Lambda { .. } => Err(error("lambda lowering is not implemented yet")),

            Expression::Closure {
                function,
                captures,
                capture_types,
                ..
            } => {
                let mut values = Vec::new();
                let mut reference_mask = 0u64;
                for (index, (capture, ty)) in captures.iter().zip(capture_types).enumerate() {
                    let capture_type = lower_type_with_classes(ty, self.class_ids)?;
                    if is_gc_reference(capture_type) && index < 64 {
                        reference_mask |= 1u64 << index;
                    }
                    values.push(self.lower_expression_as(capture, capture_type)?);
                }
                let result = self.value(CirType::Function);
                self.emit(Instruction::ClosureNew {
                    result,
                    function: function.text.clone(),
                    captures: values,
                    reference_mask,
                });
                Ok(result)
            }
            Expression::CellNew {
                value, value_type, ..
            } => {
                let ty = lower_type_with_classes(value_type, self.class_ids)?;
                let value = self.lower_expression_as(value, ty)?;
                let result = self.value(CirType::Ptr);
                self.emit(Instruction::CellNew {
                    result,
                    value,
                    value_type: ty,
                });
                Ok(result)
            }
            Expression::CellGet {
                cell, value_type, ..
            } => {
                let cell = self.lower_expression(cell)?;
                let result = self.value(lower_type_with_classes(value_type, self.class_ids)?);
                self.emit(Instruction::CellGet { result, cell });
                Ok(result)
            }
            Expression::CellSet {
                cell,
                value,
                value_type,
                ..
            } => {
                let ty = lower_type_with_classes(value_type, self.class_ids)?;
                let cell = self.lower_expression(cell)?;
                let value = self.lower_expression_as(value, ty)?;
                let result = self.value(ty);
                self.emit(Instruction::CellSet {
                    result,
                    cell,
                    value,
                });
                Ok(result)
            }
            Expression::ClosureSelf { .. } => {
                let local = self
                    .closure_env
                    .ok_or_else(|| error("closure self outside lifted closure"))?;
                let result = self.value(CirType::Function);
                self.emit(Instruction::Load { result, local });
                Ok(result)
            }
            Expression::ClosureCapture { index, ty, .. } => {
                let local = self
                    .closure_env
                    .ok_or_else(|| error("closure capture outside lifted closure"))?;
                let closure = self.value(CirType::Ptr);
                self.emit(Instruction::Load {
                    result: closure,
                    local,
                });
                let result = self.value(lower_type_with_classes(ty, self.class_ids)?);
                self.emit(Instruction::ClosureCaptureGet {
                    result,
                    closure,
                    index: *index,
                });
                Ok(result)
            }
            Expression::NamedArgument { value, .. } => self.lower_expression(value),

            Expression::TypeApply { callee, .. } => self.lower_expression(callee),
            _ => unreachable!("expression routed to wrong lowering group"),
        }
    }
}
