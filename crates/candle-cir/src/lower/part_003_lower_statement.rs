impl<'a> FunctionBuilder<'a> {fn lower_statement(&mut self, statement: &Statement) -> Result<(), LowerError> {
        match statement {
            Statement::Block(block) => self.lower_block(block),
            Statement::Variable(variable) => {
                if variable.binding == BindingKind::Const {
                    let initializer = variable
                        .initializer
                        .as_ref()
                        .ok_or_else(|| error("const variable has no initializer"))?;
                    self.constants
                        .last_mut()
                        .unwrap()
                        .insert(variable.name.text.clone(), initializer.clone());
                    return Ok(());
                }
                let ty = match &variable.ty {
                    Some(ty) => lower_type_with_classes(ty, self.class_ids)?,
                    None => self.expression_type(
                        variable
                            .initializer
                            .as_ref()
                            .ok_or_else(|| error("inferred variable has no initializer"))?,
                    )?,
                };
                let local = self.declare(
                    &variable.name.text,
                    ty,
                    matches!(
                        variable.binding,
                        BindingKind::Mutable | BindingKind::Inferred
                    ),
                );
                if ty == CirType::Function {
                    if let Some(function_type) = &variable.ty {
                        self.function_value_types
                            .insert(variable.name.text.clone(), function_type.clone());
                    } else if let Some(Expression::Closure { function, .. }) = &variable.initializer
                    {
                        if let Some(signature) = self.signatures.get(&function.text) {
                            self.function_value_signatures
                                .insert(variable.name.text.clone(), signature.clone());
                        }
                    } else if let Some(Expression::Name(name)) = &variable.initializer {
                        // `alias f = bump;`（无显式类型）：f 的签名就是 bump 的签名，
                        // 记下来，之后 `f(41)` 才知道参数类型与返回类型。
                        if let Some(signature) = self.signatures.get(&name.text) {
                            self.function_value_signatures
                                .insert(variable.name.text.clone(), signature.clone());
                        }
                    }
                }
                if let Some(initializer) = &variable.initializer {
                    let value = self.lower_expression_as(initializer, ty)?;
                    self.emit(Instruction::Store { local, value });
                }
                Ok(())
            }
            Statement::Expression(statement) => self.lower_discarded(&statement.expression),
            Statement::Return(statement) => {
                self.emit_active_generator_closes()?;
                if self.generator_resume {
                    if statement.value.is_some() {
                        return Err(error("generator return cannot carry a value"));
                    }
                    let finalizers = self.active_finalizers.clone();
                    for finalizer in finalizers.iter().rev() {
                        self.lower_block(finalizer)?;
                        if self.current_block().terminator.is_some() {
                            return Ok(());
                        }
                    }
                    if self.async_resume {
                        let owner_local = self
                            .async_owner
                            .ok_or_else(|| error("stream owner missing"))?;
                        let owner = self.value(CirType::Ptr);
                        self.emit(Instruction::Load {
                            result: owner,
                            local: owner_local,
                        });
                        self.terminate(Terminator::StreamComplete { owner });
                    } else {
                        self.terminate(Terminator::GeneratorComplete);
                    }
                    return Ok(());
                }
                if self.async_resume {
                    let future_type =
                        lower_type_with_classes(&self.source.return_type, self.class_ids)?;
                    let result_type = if let CirType::Object(id) = future_type {
                        self.classes
                            .values()
                            .find(|class| class.id == id)
                            .and_then(|class| class.element_type)
                            .unwrap_or(CirType::Void)
                    } else {
                        CirType::Void
                    };
                    let value = statement
                        .value
                        .as_ref()
                        .map(|value| self.lower_expression_as(value, result_type))
                        .transpose()?;
                    self.lower_active_finalizers()?;
                    if self.current_block().terminator.is_some() {
                        return Ok(());
                    }
                    let owner_local = self
                        .async_owner
                        .ok_or_else(|| error("async owner missing"))?;
                    let owner = self.value(CirType::Ptr);
                    self.emit(Instruction::Load {
                        result: owner,
                        local: owner_local,
                    });
                    self.terminate(Terminator::AsyncComplete {
                        owner,
                        value,
                        value_type: result_type,
                    });
                    return Ok(());
                }
                let return_type =
                    lower_type_with_classes(&self.source.return_type, self.class_ids)?;
                let value = statement
                    .value
                    .as_ref()
                    .map(|value| self.lower_expression_as(value, return_type))
                    .transpose()?;
                self.lower_active_finalizers()?;
                if self.current_block().terminator.is_some() {
                    return Ok(());
                }
                self.terminate(Terminator::Return(value));
                Ok(())
            }
            Statement::Break(_) => {
                let target = *self
                    .loop_exits
                    .last()
                    .ok_or_else(|| error("break outside loop"))?;
                if let Some(local) = self.loop_generator_closers.last().copied().flatten() {
                    self.emit_generator_close_for_local(local)?;
                }
                self.lower_active_finalizers()?;
                if self.current_block().terminator.is_some() {
                    return Ok(());
                }
                self.terminate(Terminator::Jump(target));
                Ok(())
            }
            Statement::Continue(_) => {
                let target = self
                    .loop_continues
                    .last()
                    .copied()
                    .ok_or_else(|| error("continue outside loop"))?;
                self.lower_active_finalizers_to(target.1)?;
                if self.current_block().terminator.is_none() {
                    self.terminate(Terminator::Jump(target.0));
                }
                Ok(())
            }
            Statement::If(statement) => self.lower_if(statement),
            Statement::When(statement) => self.lower_when(statement),
            Statement::For(statement) => self.lower_for(statement),
            Statement::ForEach(statement) => self.lower_for_each(statement),
            Statement::Yield(statement) => {
                if !self.generator_resume {
                    return Err(error("yield requires generator lowering"));
                }
                let element_type =
                    generator_element_type(&self.source.return_type, self.class_ids)?;
                let value = self.lower_expression_as(&statement.value, element_type)?;
                let resume_block = self.new_block();
                self.generator_close_states
                    .push((resume_block, self.active_finalizers.clone()));
                if self.async_resume {
                    let owner_local = self
                        .async_owner
                        .ok_or_else(|| error("stream owner missing"))?;
                    let owner = self.value(CirType::Ptr);
                    self.emit(Instruction::Load {
                        result: owner,
                        local: owner_local,
                    });
                    self.terminate(Terminator::StreamYield {
                        owner,
                        value,
                        value_type: element_type,
                        resume_block,
                    });
                } else {
                    self.terminate(Terminator::GeneratorYield {
                        value,
                        resume_block,
                    });
                }
                self.current = resume_block;
                Ok(())
            }
            Statement::Throw(statement) => self.lower_throw(statement),
            Statement::Try(statement) => self.lower_try(statement),
            Statement::Parallel(statement) => self.lower_parallel(statement),
            Statement::ParallelFor(statement) => self.lower_parallel_for(statement),
            Statement::Signal(statement) => {
                self.lower_block(&statement.body)?;
                if self.current_block().terminator.is_none() {
                    if let Some(&signal) = self.parallel_plans.signals.get(&parallel_plan_key(statement.span)) {
                        // A throw or a failed call must never release consumers.
                        self.propagate_pending_exception_now()?;
                        self.emit(Instruction::ParallelSignal { signal, label: statement.name.text.clone() });
                    }
                }
                Ok(())
            }
        }
    }

    fn parallel_environment(&mut self, task: &parallel::ParallelTask) -> Result<Option<ValueId>, LowerError> {
        Ok(if task.captures.is_empty() {
            None
        } else {
            let mut values = Vec::new();
            let mut reference_mask = 0u64;
            for (index, (capture, ty)) in task
                .captures
                .iter()
                .zip(task.capture_types.iter())
                .enumerate()
            {
                let capture_type = lower_type_with_classes(ty, self.class_ids)?;
                if is_gc_reference(capture_type) && index < 64 {
                    reference_mask |= 1u64 << index;
                }
                // Nested task plans were extracted before the outer body
                // was rewritten. Resolve an inherited capture in its parent.
                let forwarded = match capture {
                    Expression::Name(name) => self.parallel_plans.capture_slots
                        .get(&self.source.name.text)
                        .and_then(|slots| slots.get(&name.text))
                        .map(|&index| Expression::ClosureCapture {
                            index, ty: ty.clone(), span: name.span,
                        }),
                    _ => None,
                };
                values.push(self.lower_expression_as(
                    forwarded.as_ref().unwrap_or(capture), capture_type,
                )?);
            }
            let result = self.value(CirType::Function);
            self.emit(Instruction::ClosureNew {
                result,
                function: task.function.clone(),
                captures: values,
                reference_mask,
            });
            Some(result)
        })
    }

    fn lower_parallel(&mut self, statement: &ParallelStatement) -> Result<(), LowerError> {
        let plan = self.parallel_plans.sections.get(&parallel_plan_key(statement.span))
            .ok_or_else(|| error("parallel task plan missing"))?;
        // Capture inputs once, before any worker can publish a signal.
        let mut tasks = Vec::with_capacity(plan.tasks.len());
        for task in &plan.tasks {
            let closure = self.parallel_environment(task)?;
            tasks.push(crate::ParallelTaskCall {
                function: task.function.clone(),
                closure,
            });
        }
        let id = self.next_parallel_run_id;
        self.next_parallel_run_id += 1;
        self.emit(Instruction::ParallelRun {
            id, tasks, dependencies: plan.dependencies.clone(),
        });
        self.propagate_pending_exception_now()
    }

    fn lower_parallel_for(&mut self, statement: &ForStatement) -> Result<(), LowerError> {
        let variable = match statement.initializer.as_deref() {
            Some(Statement::Variable(variable)) => variable,
            _ => {
                return Err(error(
                    "native parallel for requires an initialized loop variable",
                ));
            }
        };
        let start = self.lower_expression(
            variable
                .initializer
                .as_ref()
                .ok_or_else(|| error("parallel for start missing"))?,
        )?;
        // `i < end` is the canonical form; `i <= end` is accepted too and lowered
        // as `end + 1` so both spellings work natively.
        let inclusive = match statement.condition.as_ref() {
            Some(Expression::Binary {
                right,
                operator: BinaryOperator::Less,
                ..
            }) => {
                let _ = right;
                false
            }
            _ => true,
        };
        let end = match statement.condition.as_ref() {
            Some(Expression::Binary {
                right, operator, ..
            }) if matches!(
                operator,
                BinaryOperator::Less | BinaryOperator::LessEqual
            ) =>
            {
                self.lower_expression(right)?
            }
            _ => {
                return Err(error(
                    "native parallel for requires an exclusive `< end` condition",
                ));
            }
        };
        let end = if inclusive {
            let one = self.value(CirType::Int);
            self.emit(Instruction::ConstInt { result: one, value: 1 });
            let total = self.value(CirType::Int);
            self.emit(Instruction::Binary {
                result: total,
                operator: BinaryOperator::Add,
                left: end,
                right: one,
            });
            total
        } else {
            end
        };
        let plan = self
            .parallel_plans
            .loops
            .get(&parallel_plan_key(statement.span))
            .ok_or_else(|| error("parallel for task plan missing"))?
            .clone();
        // Loop fission: a body with N independent reductions becomes N runs,
        // each with its own worker-local fold and its own final combine.
        for run in &plan.runs {
            let reduction_local = run
                .reduction
                .as_ref()
                .map(|name| self.lookup(name))
                .transpose()?
                .map(|local| {
                    let ty = self.local_type(local)?;
                    if !matches!(ty, CirType::Int | CirType::Double) {
                        return Err(error("parallel reduction requires an int or double target"));
                    }
                    if run.is_double != (ty == CirType::Double) {
                        return Err(error("use an explicit int or double type for this parallel reduction"));
                    }
                    Ok(local)
                })
                .transpose()?;
            let id = self.next_parallel_run_id;
            self.next_parallel_run_id += 1;
            let closure = self.parallel_environment(&run.task)?;
            self.emit(Instruction::ParallelForRun {
                id,
                function: run.task.function.clone(),
                closure,
                start,
                end,
                reduction_local,
                reduction: run.reduction_op,
            });
            // A task that threw re-raised its exception onto the starter thread;
            // route it to an enclosing `try` or out of this frame.
            self.propagate_pending_exception_now()?;
        }
        Ok(())
    }

    fn lower_throw(&mut self, statement: &ThrowStatement) -> Result<(), LowerError> {
        let value = self.lower_expression(&statement.value)?;
        self.emit_active_generator_closes()?;
        if !is_reference_type(self.value_type(value)?) {
            return Err(error("native throw requires a reference value"));
        }
        self.route_exception_value(value)
    }

    /// The value is owned by this frame, outside the runtime pending slot.
    /// Inner finalizers run before delivery to any enclosing catch.
    fn route_exception_value(&mut self, value: ValueId) -> Result<(), LowerError> {
        if let Some((target, local, finalizer_depth)) = self.exception_targets.last().copied() {
            self.lower_active_finalizers_to(finalizer_depth)?;
            if self.current_block().terminator.is_none() {
                self.emit(Instruction::Store { local, value });
                self.terminate(Terminator::Jump(target));
            }
        } else {
            self.lower_active_finalizers()?;
            if self.current_block().terminator.is_some() {
                return Ok(());
            }
            if self.async_resume {
                let owner_local = self.async_owner.expect("async resume must have an owner");
                let owner = self.value(CirType::Ptr);
                self.emit(Instruction::Load {
                    result: owner,
                    local: owner_local,
                });
                if self.generator_resume {
                    self.terminate(Terminator::StreamFail {
                        owner,
                        error: value,
                    });
                } else {
                    self.terminate(Terminator::AsyncFail {
                        owner,
                        error: value,
                    });
                }
            } else {
                self.emit(Instruction::ExceptionSet { value });
                self.terminate(Terminator::ExceptionReturn);
            }
        }
        Ok(())
    }

    fn lower_try(&mut self, statement: &TryStatement) -> Result<(), LowerError> {
        if statement.catches.is_empty() {
            let finalizer = statement
                .finalizer
                .as_ref()
                .ok_or_else(|| error("try requires catch or final"))?;
            self.active_finalizers.push(finalizer.clone());
            self.lower_block(&statement.body)?;
            self.active_finalizers.pop();
            if self.current_block().terminator.is_none() {
                self.lower_block(finalizer)?;
            }
            return Ok(());
        }
        let catch_block = self.new_block();
        let final_block = statement.finalizer.as_ref().map(|_| self.new_block());
        let merge_block = self.new_block();
        let exception_local = self.declare("__exception", CirType::Ptr, true);

        if let Some(finalizer) = &statement.finalizer {
            self.active_finalizers.push(finalizer.clone());
        }
        let catch_finalizer_depth = self.active_finalizers.len();
        self.exception_targets
            .push((catch_block, exception_local, catch_finalizer_depth));
        self.lower_block(&statement.body)?;
        self.exception_targets.pop();
        if self.current_block().terminator.is_none() {
            self.terminate(Terminator::Jump(final_block.unwrap_or(merge_block)));
        }

        self.current = catch_block;
        let exception_value = self.value(CirType::Ptr);
        self.emit(Instruction::Load {
            result: exception_value,
            local: exception_local,
        });
        let unmatched_block = self.new_block();
        let mut test_block = catch_block;
        for (index, clause) in statement.catches.iter().enumerate() {
            self.current = test_block;
            let body_block = self.new_block();
            let next_block = if index + 1 == statement.catches.len() {
                unmatched_block
            } else {
                self.new_block()
            };
            if let Some(ty) = &clause.exception_type {
                // String exceptions have a fixed runtime ID (TYPE_STRING) and
                // no entry in the user-class table.
                let expected = if ty.name.text == "String" {
                    1
                } else {
                    *self.class_ids.get(&ty.name.text)
                        .ok_or_else(|| error(format!("unknown catch type `{}`", ty.name.text)))?
                };
                let result = self.value(CirType::Bool);
                self.emit(Instruction::ExceptionMatches {
                    result,
                    value: exception_value,
                    expected_type: expected,
                });
                self.terminate(Terminator::Branch {
                    condition: result,
                    then_block: body_block,
                    else_block: next_block,
                });
            } else {
                self.terminate(Terminator::Jump(body_block));
            }
            self.current = body_block;
            self.names.push(HashMap::new());
            self.constants.push(HashMap::new());
            let catch_type = clause
                .exception_type
                .as_ref()
                .map(|ty| lower_type_with_classes(ty, self.class_ids))
                .transpose()?
                .unwrap_or(CirType::Ptr);
            let catch_local = self.declare(&clause.name.text, catch_type, false);
            self.emit(Instruction::Store {
                local: catch_local,
                value: exception_value,
            });
            self.names
                .last_mut()
                .expect("scope")
                .insert(clause.name.text.clone(), catch_local);
            self.lower_block_contents(&clause.body)?;
            self.names.pop();
            self.constants.pop();
            if self.current_block().terminator.is_none() {
                self.terminate(Terminator::Jump(final_block.unwrap_or(merge_block)));
            }
            test_block = next_block;
        }
        self.current = unmatched_block;
        self.route_exception_value(exception_value)?;

        if statement.finalizer.is_some() {
            self.active_finalizers.pop();
        }
        if let (Some(finalizer), Some(block)) = (&statement.finalizer, final_block) {
            self.current = block;
            self.lower_block(finalizer)?;
            if self.current_block().terminator.is_none() {
                self.terminate(Terminator::Jump(merge_block));
            }
        }
        self.current = merge_block;
        Ok(())
    }

    fn lower_if(&mut self, statement: &IfStatement) -> Result<(), LowerError> {
        let condition = self.lower_expression_as(&statement.condition, CirType::Bool)?;
        let then_block = self.new_block();
        let else_block = self.new_block();
        let merge_block = self.new_block();
        self.terminate(Terminator::Branch {
            condition,
            then_block,
            else_block,
        });

        self.current = then_block;
        self.lower_block(&statement.then_branch)?;
        if self.current_block().terminator.is_none() {
            self.terminate(Terminator::Jump(merge_block));
        }

        self.current = else_block;
        if let Some(branch) = &statement.else_branch {
            self.lower_statement(branch)?;
        }
        if self.current_block().terminator.is_none() {
            self.terminate(Terminator::Jump(merge_block));
        }
        self.current = merge_block;
        Ok(())
    }

    fn lower_when(&mut self, statement: &WhenStatement) -> Result<(), LowerError> {
        let condition_block = self.new_block();
        let body_block = self.new_block();
        let exit_block = self.new_block();
        self.terminate(Terminator::Jump(condition_block));

        self.current = condition_block;
        let condition = self.lower_expression_as(&statement.condition, CirType::Bool)?;
        self.terminate(Terminator::Branch {
            condition,
            then_block: body_block,
            else_block: exit_block,
        });

        self.loop_exits.push(exit_block);
        self.loop_continues
            .push((condition_block, self.active_finalizers.len()));
        self.loop_generator_closers.push(None);
        self.current = body_block;
        self.lower_block(&statement.body)?;
        self.loop_generator_closers.pop();
        self.loop_continues.pop();
        self.loop_exits.pop();
        if self.current_block().terminator.is_none() {
            self.terminate(Terminator::Jump(condition_block));
        }
        self.current = exit_block;
        Ok(())
    }

    fn lower_for(&mut self, statement: &ForStatement) -> Result<(), LowerError> {
        self.names.push(HashMap::new());
        self.constants.push(HashMap::new());
        if let Some(initializer) = &statement.initializer {
            self.lower_statement(initializer)?;
        }
        let condition_block = self.new_block();
        let body_block = self.new_block();
        let increment_block = self.new_block();
        let exit_block = self.new_block();
        self.terminate(Terminator::Jump(condition_block));

        self.current = condition_block;
        if let Some(condition) = &statement.condition {
            let value = self.lower_expression_as(condition, CirType::Bool)?;
            self.terminate(Terminator::Branch {
                condition: value,
                then_block: body_block,
                else_block: exit_block,
            });
        } else {
            self.terminate(Terminator::Jump(body_block));
        }

        self.loop_exits.push(exit_block);
        self.loop_continues
            .push((increment_block, self.active_finalizers.len()));
        self.loop_generator_closers.push(None);
        self.current = body_block;
        self.lower_block(&statement.body)?;
        self.loop_generator_closers.pop();
        self.loop_continues.pop();
        self.loop_exits.pop();
        if self.current_block().terminator.is_none() {
            self.terminate(Terminator::Jump(increment_block));
        }

        self.current = increment_block;
        if let Some(increment) = &statement.increment {
            self.lower_discarded(increment)?;
        }
        if self.current_block().terminator.is_none() {
            self.terminate(Terminator::Jump(condition_block));
        }
        self.current = exit_block;
        self.names.pop();
        self.constants.pop();
        Ok(())
    }

    fn lower_await_for(&mut self, statement: &ForEachStatement) -> Result<(), LowerError> {
        if !self.async_resume {
            return Err(error("await-for requires async lowering"));
        }
        self.names.push(HashMap::new());
        self.constants.push(HashMap::new());
        let stream_type = self.expression_type(&statement.iterable)?;
        let CirType::Object(stream_id) = stream_type else {
            return Err(error("await-for source must be Stream<T>"));
        };
        let stream_class = self
            .classes
            .values()
            .find(|class| class.id == stream_id)
            .ok_or_else(|| error("stream layout missing"))?;
        if !stream_class.name.starts_with("Stream__") {
            return Err(error("await-for source must be Stream<T>"));
        }
        let stream = self.lower_expression(&statement.iterable)?;
        let stream_local = self.declare("__await_for_stream", stream_type, false);
        self.emit(Instruction::Store {
            local: stream_local,
            value: stream,
        });
        let future_bool = self
            .classes
            .get("Future__bool")
            .ok_or_else(|| error("missing Future__bool specialization"))?;
        let element_type = lower_type_with_classes(&statement.variable_type, self.class_ids)?;
        let condition = self.new_block();
        let body = self.new_block();
        let exit = self.new_block();
        self.terminate(Terminator::Jump(condition));
        self.current = condition;
        let loaded = self.value(stream_type);
        self.emit(Instruction::Load {
            result: loaded,
            local: stream_local,
        });
        let request = self.value(CirType::Object(future_bool.id));
        self.emit(Instruction::StreamRequestNext {
            result: request,
            stream: loaded,
            future_type_id: future_bool.id,
        });
        let owner_local = self
            .async_owner
            .ok_or_else(|| error("async owner missing"))?;
        let owner = self.value(CirType::Ptr);
        self.emit(Instruction::Load {
            result: owner,
            local: owner_local,
        });
        let resumed = self.new_block();
        self.terminate(Terminator::AsyncSuspend {
            owner,
            awaited: request,
            resume_block: resumed,
        });
        self.current = resumed;
        let resumed_owner = self.value(CirType::Ptr);
        self.emit(Instruction::Load {
            result: resumed_owner,
            local: owner_local,
        });
        let has_next = self.value(CirType::Bool);
        self.emit(Instruction::AsyncAwaitedValue {
            result: has_next,
            owner: resumed_owner,
        });
        self.propagate_pending_exception_now()?;
        self.terminate(Terminator::Branch {
            condition: has_next,
            then_block: body,
            else_block: exit,
        });
        self.current = body;
        let loaded = self.value(stream_type);
        self.emit(Instruction::Load {
            result: loaded,
            local: stream_local,
        });
        let current = self.value(element_type);
        self.emit(Instruction::StreamCurrent {
            result: current,
            stream: loaded,
        });
        let variable = self.declare(&statement.variable.text, element_type, false);
        self.emit(Instruction::Store {
            local: variable,
            value: current,
        });
        self.names
            .last_mut()
            .unwrap()
            .insert(statement.variable.text.clone(), variable);
        self.loop_exits.push(exit);
        self.loop_continues
            .push((condition, self.active_finalizers.len()));
        self.loop_generator_closers.push(Some(stream_local));
        self.lower_block(&statement.body)?;
        self.loop_generator_closers.pop();
        self.loop_continues.pop();
        self.loop_exits.pop();
        if self.current_block().terminator.is_none() {
            self.terminate(Terminator::Jump(condition));
        }
        self.current = exit;
        self.names.pop();
        self.constants.pop();
        Ok(())
    }

    fn lower_for_each(&mut self, statement: &ForEachStatement) -> Result<(), LowerError> {
        if statement.is_async {
            return self.lower_await_for(statement);
        }
        self.names.push(HashMap::new());
        self.constants.push(HashMap::new());
        let source_type = self.expression_type(&statement.iterable)?;
        let source = self.lower_expression(&statement.iterable)?;
        let element_type = lower_type_with_classes(&statement.variable_type, self.class_ids)?;
        let iterator = match source_type {
            CirType::String => {
                let layout = self
                    .classes
                    .get("Iterator__char")
                    .ok_or_else(|| error("missing Iterator__char"))?;
                let result = self.value(CirType::Object(layout.id));
                self.emit(Instruction::StringIteratorNew {
                    result,
                    type_id: layout.id,
                    string: source,
                });
                (result, 1u8)
            }
            CirType::Object(id) => {
                let class = self
                    .classes
                    .values()
                    .find(|class| class.id == id)
                    .ok_or_else(|| error("iterable class layout missing"))?;
                if class.name.starts_with("Iterable__") {
                    (source, 2u8)
                } else if class.name.starts_with("List__") {
                    let name = class.name.replacen("List__", "Iterator__", 1);
                    let layout = self
                        .classes
                        .get(&name)
                        .ok_or_else(|| error(format!("missing `{name}`")))?;
                    let result = self.value(CirType::Object(layout.id));
                    self.emit(Instruction::ListIteratorNew {
                        result,
                        type_id: layout.id,
                        list: source,
                    });
                    (result, 0u8)
                } else if class.name.starts_with("Set__") {
                    let list_name = class.name.replacen("Set__", "List__", 1);
                    let iterator_name = class.name.replacen("Set__", "Iterator__", 1);
                    let list = self
                        .classes
                        .get(&list_name)
                        .ok_or_else(|| error(format!("missing `{list_name}`")))?;
                    let iter = self
                        .classes
                        .get(&iterator_name)
                        .ok_or_else(|| error(format!("missing `{iterator_name}`")))?;
                    let snapshot = self.value(CirType::Object(list.id));
                    self.emit(Instruction::SetToList {
                        result: snapshot,
                        type_id: list.id,
                        object: source,
                    });
                    let result = self.value(CirType::Object(iter.id));
                    self.emit(Instruction::ListIteratorNew {
                        result,
                        type_id: iter.id,
                        list: snapshot,
                    });
                    (result, 0u8)
                } else {
                    return Err(error("for-in source is not a native iterable"));
                }
            }
            _ => return Err(error("for-in source is not iterable")),
        };
        let iterator_local =
            self.declare("__foreach_iterator", self.value_type(iterator.0)?, false);
        self.emit(Instruction::Store {
            local: iterator_local,
            value: iterator.0,
        });
        let condition_block = self.new_block();
        let body_block = self.new_block();
        let exit_block = self.new_block();
        self.terminate(Terminator::Jump(condition_block));
        self.current = condition_block;
        let loaded = self.value(self.local_type(iterator_local)?);
        self.emit(Instruction::Load {
            result: loaded,
            local: iterator_local,
        });
        let has_next = self.value(CirType::Bool);
        match iterator.1 {
            0 => self.emit(Instruction::ListIteratorMoveNext {
                result: has_next,
                iterator: loaded,
            }),
            1 => self.emit(Instruction::StringIteratorMoveNext {
                result: has_next,
                iterator: loaded,
            }),
            _ => self.emit(Instruction::GeneratorMoveNext {
                result: has_next,
                generator: loaded,
            }),
        }
        self.terminate(Terminator::Branch {
            condition: has_next,
            then_block: body_block,
            else_block: exit_block,
        });
        self.loop_exits.push(exit_block);
        self.loop_continues
            .push((condition_block, self.active_finalizers.len()));
        self.loop_generator_closers
            .push((iterator.1 == 2).then_some(iterator_local));
        self.current = body_block;
        let loaded = self.value(self.local_type(iterator_local)?);
        self.emit(Instruction::Load {
            result: loaded,
            local: iterator_local,
        });
        let current = self.value(element_type);
        match iterator.1 {
            0 => self.emit(Instruction::ListIteratorCurrent {
                result: current,
                iterator: loaded,
            }),
            1 => self.emit(Instruction::StringIteratorCurrent {
                result: current,
                iterator: loaded,
            }),
            _ => self.emit(Instruction::GeneratorCurrent {
                result: current,
                generator: loaded,
            }),
        }
        let variable = self.declare(&statement.variable.text, element_type, false);
        self.emit(Instruction::Store {
            local: variable,
            value: current,
        });
        self.lower_block(&statement.body)?;
        self.loop_generator_closers.pop();
        self.loop_continues.pop();
        self.loop_exits.pop();
        if self.current_block().terminator.is_none() {
            self.terminate(Terminator::Jump(condition_block));
        }
        self.current = exit_block;
        if iterator.1 == 2 {
            self.emit_generator_close_for_local(iterator_local)?;
        }
        self.names.pop();
        self.constants.pop();
        Ok(())
    }

    }

