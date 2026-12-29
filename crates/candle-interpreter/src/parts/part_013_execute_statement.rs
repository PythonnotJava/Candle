impl<'a> Interpreter<'a, '_> {fn execute_statement(&mut self, statement: &Statement) -> Result<Flow, RuntimeError> {
        match statement {
            Statement::Block(block) => self.execute_block(block),
            Statement::Variable(variable) => {
                let value = match &variable.initializer {
                    Some(expression) => self.evaluate(expression)?,
                    None => Value::Null,
                };
                let mutable = matches!(
                    variable.binding,
                    BindingKind::Mutable | BindingKind::Inferred
                );
                let value = self.widen_declared(&variable.ty, value);
                let ty = match (&variable.ty, &variable.initializer, &value) {
                    (Some(ty), _, _) => self.operand_type(ty),
                    (None, Some(expr), Value::Object(_) | Value::List(_) | Value::Map(_) | Value::Set(_)) => {
                        self.operand_hint(expr)
                    }
                    _ => OperandType::default(),
                };
                self.define_slot(&variable.name.text, value, mutable, ty)?;
                Ok(Flow::Continue)
            }
            Statement::Expression(statement) => {
                self.evaluate(&statement.expression)?;
                Ok(Flow::Continue)
            }
            Statement::If(statement) => {
                if self.evaluate_bool(&statement.condition)? {
                    self.execute_block(&statement.then_branch)
                } else if let Some(branch) = &statement.else_branch {
                    self.execute_statement(branch)
                } else {
                    Ok(Flow::Continue)
                }
            }
            Statement::When(statement) => {
                loop {
                    if !self.evaluate_bool(&statement.condition)? {
                        break;
                    }
                    match self.execute_block(&statement.body)? {
                        Flow::Continue | Flow::LoopContinue => {}
                        Flow::Break => break,
                        flow @ Flow::Return(_) => return Ok(flow),
                    }
                }
                Ok(Flow::Continue)
            }
            Statement::For(statement) => {
                self.push_scope();
                let result = (|| {
                    if let Some(initializer) = &statement.initializer {
                        if !matches!(self.execute_statement(initializer)?, Flow::Continue) {
                            return Err(RuntimeError::new(
                                "invalid control flow in for initializer",
                            ));
                        }
                    }
                    loop {
                        if let Some(condition) = &statement.condition {
                            if !self.evaluate_bool(condition)? {
                                break;
                            }
                        }
                        match self.execute_block(&statement.body)? {
                            Flow::Continue | Flow::LoopContinue => {}
                            Flow::Break => break,
                            flow @ Flow::Return(_) => return Ok(flow),
                        }
                        if let Some(increment) = &statement.increment {
                            self.evaluate(increment)?;
                        }
                    }
                    Ok(Flow::Continue)
                })();
                self.pop_scope();
                result
            }
            Statement::ForEach(statement) => self.execute_for_each(statement),
            Statement::Yield(_) => Err(RuntimeError::new("yield escaped generator execution")),
            Statement::Break(_) => Ok(Flow::Break),
            Statement::Continue(_) => Ok(Flow::LoopContinue),
            Statement::Throw(statement) => {
                let value = self.evaluate(&statement.value)?;
                Err(RuntimeError {
                    message: value.to_string(),
                    value: Some(value),
                })
            }
            Statement::Parallel(statement) => self.execute_parallel(statement),
            Statement::ParallelFor(statement) => {
                self.push_scope();
                let result = (|| {
                    if let Some(initializer) = &statement.initializer {
                        self.execute_statement(initializer)?;
                    }
                    loop {
                        if let Some(condition) = &statement.condition {
                            let value = self.evaluate(condition)?;
                            if !matches!(value, Value::Bool(true)) {
                                break;
                            }
                        }
                        match self.execute_block(&statement.body)? {
                            Flow::Continue | Flow::LoopContinue => {}
                            Flow::Break => break,
                            flow @ Flow::Return(_) => return Ok(flow),
                        }
                        if let Some(increment) = &statement.increment {
                            self.evaluate(increment)?;
                        }
                    }
                    Ok(Flow::Continue)
                })();
                self.pop_scope();
                result
            }
            Statement::Signal(statement) => self.execute_block(&statement.body),
            Statement::Try(statement) => {
                let attempted = self.execute_block(&statement.body);
                let result =
                    match attempted {
                        Ok(flow) => Ok(flow),
                        Err(error) if !statement.catches.is_empty() => {
                            let value = error
                                .value
                                .clone()
                                .unwrap_or_else(|| Value::String(error.message.clone()));
                            let clause = statement.catches.iter().find(|clause| {
                                match &clause.exception_type {
                                    None => true,
                                    Some(ty) => match &value {
                                        Value::TypedException { class, .. } => {
                                            self.is_runtime_subclass(class, &ty.name.text)
                                        }
                                        Value::Object(id) => {
                                            self.world.objects.get(*id).is_some_and(|object| {
                                                self.is_runtime_subclass(
                                                    &object.class,
                                                    &ty.name.text,
                                                )
                                            })
                                        }
                                        Value::String(_) => ty.name.text == "String",
                                        _ => false,
                                    },
                                }
                            });
                            if let Some(clause) = clause {
                                self.push_scope();
                                self.define(&clause.name.text, value, false)?;
                                let flow = self.execute_block_contents(&clause.body);
                                self.pop_scope();
                                flow
                            } else {
                                Err(error)
                            }
                        }
                        Err(error) => Err(error),
                    };
                if let Some(finalizer) = &statement.finalizer {
                    let final_flow = self.execute_block(finalizer)?;
                    if !matches!(final_flow, Flow::Continue) {
                        return Ok(final_flow);
                    }
                }
                result
            }
            Statement::Return(statement) => {
                let value = match &statement.value {
                    Some(value) => self.evaluate(value)?,
                    None => Value::Void,
                };
                Ok(Flow::Return(value))
            }
        }
    }

    }

