impl<'a> FunctionBuilder<'a> {fn initialize_class_fields(
        &mut self,
        object: ValueId,
        class_name: &str,
        arguments: &[ValueId],
    ) -> Result<(), LowerError> {
        let class = self
            .classes
            .get(class_name)
            .cloned()
            .ok_or_else(|| error("constructor class missing"))?;
        let mut parameter_values = HashMap::new();
        for (index, value) in arguments.iter().enumerate() {
            parameter_values.insert(index, *value);
        }
        if let Some(parent) = class.parent.clone() {
            // If parent class is not loaded (e.g., Object from core library),
            // skip parent initialization
            let Some(parent_class) = self.classes.get(&parent).cloned() else {
                // Parent class not loaded, skip initialization
                // This happens when Object or other core classes are not imported
                for (index, field) in class.constructor_fields.iter().enumerate() {
                    if let Some(field) = field {
                        if let Some(value) = arguments.get(index) {
                            self.emit(Instruction::FieldSet {
                                object,
                                index: *field,
                                value: *value,
                            });
                        }
                    }
                }
                return Ok(());
            };
            let super_values = if let Some(expressions) = class.super_arguments.as_ref() {
                // Constructor initializer expressions currently support parameter names.
                expressions
                    .iter()
                    .map(|expression| match expression {
                        Expression::Name(name) => {
                            let declaration = class
                                .constructor_names
                                .iter()
                                .position(|value| value == &name.text);
                            declaration
                                .and_then(|index| parameter_values.get(&index).copied())
                                .ok_or_else(|| {
                                    error(format!(
                                        "unknown super constructor argument `{}`",
                                        name.text
                                    ))
                                })
                        }
                        _ => self.lower_expression(expression),
                    })
                    .collect::<Result<Vec<_>, _>>()?
            } else {
                Vec::new()
            };
            if super_values.len() != parent_class.constructor.len() {
                return Err(error("super constructor argument count mismatch"));
            }
            self.initialize_class_fields(object, &parent, &super_values)?;
        }
        for (index, field) in class.constructor_fields.iter().enumerate() {
            if let Some(field) = field {
                if let Some(value) = arguments.get(index) {
                    self.emit(Instruction::FieldSet {
                        object,
                        index: *field,
                        value: *value,
                    });
                }
            }
        }
        Ok(())
    }

    fn lower_binary(
        &mut self,
        left: &Expression,
        operator: BinaryOperator,
        right: &Expression,
    ) -> Result<ValueId, LowerError> {
        let left_type = self.expression_type(left)?;
        if let CirType::Object(class_id) = left_type {
            if let Some(method_name) = operator_method_name(operator) {
                let class = self
                    .classes
                    .values()
                    .find(|class| class.id == class_id)
                    .ok_or_else(|| error("operator class layout missing"))?;
                if let Some(hidden) = class.methods.get(method_name).cloned() {
                    let signature = self
                        .signatures
                        .get(&hidden)
                        .cloned()
                        .ok_or_else(|| error("operator signature missing"))?;
                    let mut values = vec![self.lower_expression_as(left, left_type)?];
                    let parameter_type = *signature
                        .parameters
                        .get(1)
                        .ok_or_else(|| error("operator parameter missing"))?;
                    values.push(self.lower_expression_as(right, parameter_type)?);
                    let result = self.value(signature.return_type);
                    self.emit(Instruction::Call {
                        result: Some(result),
                        function: hidden,
                        arguments: values,
                    });
                    return Ok(result);
                }
            }
        }
        if operator == BinaryOperator::Add {
            let lt = self.expression_type(left)?;
            let rt = self.expression_type(right)?;
            let is_string_concat = (lt == CirType::String && rt == CirType::String)
                || (lt == CirType::String && rt == CirType::Char)
                || (lt == CirType::Char && rt == CirType::String);
            if is_string_concat {
                // Convert char operand to string via chr runtime call
                let left_val = if lt == CirType::Char {
                    let char_val = self.lower_expression(left)?;
                    let str_val = self.value(CirType::String);
                    self.emit(Instruction::Call {
                        result: Some(str_val),
                        function: "candle_rt_char_to_string".into(),
                        arguments: vec![char_val],
                    });
                    str_val
                } else {
                    self.lower_expression_as(left, CirType::String)?
                };
                let right_val = if rt == CirType::Char {
                    let char_val = self.lower_expression(right)?;
                    let str_val = self.value(CirType::String);
                    self.emit(Instruction::Call {
                        result: Some(str_val),
                        function: "candle_rt_char_to_string".into(),
                        arguments: vec![char_val],
                    });
                    str_val
                } else {
                    self.lower_expression_as(right, CirType::String)?
                };
                let result = self.value(CirType::String);
                self.emit(Instruction::StringConcat {
                    result,
                    left: left_val,
                    right: right_val,
                });
                return Ok(result);
            }
        }
        let right_type = self.expression_type(right)?;
        let operand_type = if left_type == CirType::Double || right_type == CirType::Double {
            CirType::Double
        } else {
            left_type
        };
        let left = self.lower_expression_as(left, operand_type)?;
        let right = self.lower_expression_as(right, operand_type)?;
        let result_type = match operator {
            BinaryOperator::Equal
            | BinaryOperator::NotEqual
            | BinaryOperator::Less
            | BinaryOperator::LessEqual
            | BinaryOperator::Greater
            | BinaryOperator::GreaterEqual => CirType::Bool,
            _ => operand_type,
        };
        let result = self.value(result_type);
        if operand_type == CirType::Int && operator == BinaryOperator::Divide {
            self.emit(Instruction::CheckedIntDivide {
                result,
                left,
                right,
            });
            self.check_pending_exception_now();
        } else if operand_type == CirType::Int && operator == BinaryOperator::Remainder {
            self.emit(Instruction::CheckedIntRemainder {
                result,
                left,
                right,
            });
            self.check_pending_exception_now();
        } else {
            self.emit(Instruction::Binary {
                result,
                operator,
                left,
                right,
            });
            // `**` and `~/` are lowered to runtime calls that may raise a Candle
            // exception (overflow / divide-by-zero). Check it right away so the
            // exception surfaces before any surrounding expression uses the value.
            if matches!(operator, BinaryOperator::Power | BinaryOperator::FloorDivide) {
                self.check_pending_exception_now();
            }
        }
        Ok(result)
    }

    fn lower_short_circuit(
        &mut self,
        left: &Expression,
        operator: BinaryOperator,
        right: &Expression,
    ) -> Result<ValueId, LowerError> {
        let left_value = self.lower_expression_as(left, CirType::Bool)?;
        let rhs_block = self.new_block();
        let short_block = self.new_block();
        let merge_block = self.new_block();
        let (then_block, else_block, short_value) = if operator == BinaryOperator::LogicalAnd {
            (rhs_block, short_block, false)
        } else {
            (short_block, rhs_block, true)
        };
        self.terminate(Terminator::Branch {
            condition: left_value,
            then_block,
            else_block,
        });

        self.current = short_block;
        let short_result = self.value(CirType::Bool);
        self.emit(Instruction::ConstBool {
            result: short_result,
            value: short_value,
        });
        let short_predecessor = self.current;
        self.terminate(Terminator::Jump(merge_block));

        self.current = rhs_block;
        let rhs_result = self.lower_expression_as(right, CirType::Bool)?;
        let rhs_predecessor = self.current;
        self.terminate(Terminator::Jump(merge_block));

        self.current = merge_block;
        let result = self.value(CirType::Bool);
        self.emit(Instruction::Phi {
            result,
            incoming: vec![
                (short_result, short_predecessor),
                (rhs_result, rhs_predecessor),
            ],
        });
        Ok(result)
    }

    fn lower_null_coalesce(
        &mut self,
        left: &Expression,
        right: &Expression,
    ) -> Result<ValueId, LowerError> {
        let ty = self.expression_type(right)?;
        let left_value = self.lower_expression(left)?;
        let null = self.value(CirType::Ptr);
        self.emit(Instruction::ConstNull { result: null });
        let condition = self.value(CirType::Bool);
        self.emit(Instruction::Binary {
            result: condition,
            operator: BinaryOperator::NotEqual,
            left: left_value,
            right: null,
        });
        let left_block = self.new_block();
        let right_block = self.new_block();
        let merge = self.new_block();
        self.terminate(Terminator::Branch {
            condition,
            then_block: left_block,
            else_block: right_block,
        });
        self.current = left_block;
        let left_result = if self.value_type(left_value)? == CirType::Ptr && !is_reference_type(ty)
        {
            let unboxed = self.value(ty);
            self.emit(Instruction::TypeAssert {
                result: unboxed,
                operand: left_value,
                target_type: ty,
            });
            unboxed
        } else {
            left_value
        };
        let left_pred = self.current;
        self.terminate(Terminator::Jump(merge));
        self.current = right_block;
        let right_value = self.lower_expression_as(right, ty)?;
        let right_pred = self.current;
        self.terminate(Terminator::Jump(merge));
        self.current = merge;
        let result = self.value(ty);
        self.emit(Instruction::Phi {
            result,
            incoming: vec![(left_result, left_pred), (right_value, right_pred)],
        });
        Ok(result)
    }

    fn lower_conditional(
        &mut self,
        condition: &Expression,
        then_expression: &Expression,
        else_expression: &Expression,
    ) -> Result<ValueId, LowerError> {
        let ty = self.expression_type(then_expression)?;
        let condition = self.lower_expression_as(condition, CirType::Bool)?;
        let then_block = self.new_block();
        let else_block = self.new_block();
        let merge = self.new_block();
        self.terminate(Terminator::Branch {
            condition,
            then_block,
            else_block,
        });
        self.current = then_block;
        let then_value = self.lower_expression_as(then_expression, ty)?;
        let then_pred = self.current;
        self.terminate(Terminator::Jump(merge));
        self.current = else_block;
        let else_value = self.lower_expression_as(else_expression, ty)?;
        let else_pred = self.current;
        self.terminate(Terminator::Jump(merge));
        self.current = merge;
        let result = self.value(ty);
        self.emit(Instruction::Phi {
            result,
            incoming: vec![(then_value, then_pred), (else_value, else_pred)],
        });
        Ok(result)
    }

    fn lower_assignment(
        &mut self,
        target: &Expression,
        operator: AssignmentOperator,
        value: &Expression,
    ) -> Result<ValueId, LowerError> {
        if let Expression::Index { object, index, .. } = target {
            if operator != AssignmentOperator::Assign {
                return Err(error("compound indexed assignment is not implemented"));
            }
            let CirType::Object(class_id) = self.expression_type(object)? else {
                return Err(error("indexed assignment requires List"));
            };
            let class = self
                .classes
                .values()
                .find(|class| class.id == class_id)
                .ok_or_else(|| error("indexed object layout missing"))?;
            if !class.name.starts_with("List__") && !class.name.starts_with("Map__") {
                let hidden = class
                    .methods
                    .get("__set__")
                    .cloned()
                    .ok_or_else(|| error("indexed object has no @operator __set__ method"))?;
                let signature = self
                    .signatures
                    .get(&hidden)
                    .cloned()
                    .ok_or_else(|| error("__set__ signature missing"))?;
                let object = self.lower_expression_as(object, CirType::Object(class_id))?;
                let index_type = *signature
                    .parameters
                    .get(1)
                    .ok_or_else(|| error("__set__ index parameter missing"))?;
                let value_type = *signature
                    .parameters
                    .get(2)
                    .ok_or_else(|| error("__set__ value parameter missing"))?;
                let index = self.lower_expression_as(index, index_type)?;
                let assigned = self.lower_expression_as(value, value_type)?;
                self.emit(Instruction::Call {
                    result: None,
                    function: hidden,
                    arguments: vec![object, index, assigned],
                });
                return Ok(assigned);
            }
            if class.name.starts_with("Map__") {
                let key_type = class
                    .key_type
                    .ok_or_else(|| error("Map key type missing"))?;
                let value_type = class
                    .value_type
                    .ok_or_else(|| error("Map value type missing"))?;
                let object = self.lower_expression(object)?;
                let key = self.lower_expression_as(index, key_type)?;
                let value = self.lower_expression_as(value, value_type)?;
                self.emit(Instruction::MapSet { object, key, value });
                return Ok(value);
            }
            let element = class
                .element_type
                .ok_or_else(|| error("indexed assignment requires List"))?;
            let object = self.lower_expression(object)?;
            let index = self.lower_expression_as(index, CirType::Int)?;
            let value = self.lower_expression_as(value, element)?;
            self.emit(Instruction::ListSet {
                object,
                index,
                value,
            });
            return Ok(value);
        }
        if let Expression::Member { object, member, .. } = target {
            // `Class.staticField = value` -> StaticStore
            if let Expression::Name(class_name) = object.as_ref() {
                if let Some((static_name, ty, is_getter)) = self
                    .classes
                    .get(&class_name.text)
                    .and_then(|class| class.static_fields.get(&member.text))
                    .cloned()
                {
                    if is_getter {
                        return Err(error("cannot assign to a static getter"));
                    }
                    let right = self.lower_expression_as(value, ty)?;
                    let result = if operator == AssignmentOperator::Assign {
                        right
                    } else {
                        let left = self.value(ty);
                        self.emit(Instruction::StaticLoad {
                            result: left,
                            name: static_name.clone(),
                        });
                        let result = self.value(ty);
                        self.emit(Instruction::Binary {
                            result,
                            operator: assignment_binary(operator),
                            left,
                            right,
                        });
                        result
                    };
                    self.emit(Instruction::StaticStore {
                        name: static_name,
                        value: result,
                    });
                    return Ok(result);
                }
            }
            if operator != AssignmentOperator::Assign {
                return Err(error("compound field assignment is not implemented"));
            }
            let CirType::Object(class_id) = self.expression_type(object)? else {
                return Err(error("field assignment requires object"));
            };
            let class = self
                .classes
                .values()
                .find(|class| class.id == class_id)
                .ok_or_else(|| error("class layout missing"))?;
            let (index, ty) = *class
                .fields
                .get(&member.text)
                .ok_or_else(|| error(format!("unknown field `{}`", member.text)))?;
            let object = self.lower_expression(object)?;
            let value = self.lower_expression_as(value, ty)?;
            self.emit(Instruction::FieldSet {
                object,
                index,
                value,
            });
            return Ok(value);
        }
        let Expression::Name(name) = target else {
            return Err(error("CIR assignment target is not a variable"));
        };
        // Bare static field name inside a static method of the enclosing class.
        if let Some((static_name, ty, is_getter)) = self
            .current_class
            .as_ref()
            .and_then(|class| self.classes.get(class))
            .and_then(|class| class.static_fields.get(&name.text))
            .cloned()
        {
            if is_getter {
                return Err(error("cannot assign to a static getter"));
            }
            let right = self.lower_expression_as(value, ty)?;
            let result = if operator == AssignmentOperator::Assign {
                right
            } else {
                let left = self.value(ty);
                self.emit(Instruction::StaticLoad {
                    result: left,
                    name: static_name.clone(),
                });
                let result = self.value(ty);
                self.emit(Instruction::Binary {
                    result,
                    operator: assignment_binary(operator),
                    left,
                    right,
                });
                result
            };
            self.emit(Instruction::StaticStore {
                name: static_name,
                value: result,
            });
            return Ok(result);
        }
        // Bootstrap: bare field name in constructor body -> FieldSet on this
        let local = match self.lookup(&name.text) {
            Ok(id) => id,
            Err(_) if operator == AssignmentOperator::Assign => {
                // Try to resolve as implicit this.field
                if let Some((_, this_type)) = &self.implicit_this {
                    if let CirType::Object(class_id) = *this_type {
                        let class = self.classes.values().find(|c| c.id == class_id);
                        if let Some(class) = class {
                            if let Some(&(index, ty)) = class.fields.get(&name.text) {
                                let this_local = self.lookup("this")?;
                                let this_val = self.value(CirType::Object(class_id));
                                self.emit(Instruction::Load {
                                    result: this_val,
                                    local: this_local,
                                });
                                let value = self.lower_expression_as(value, ty)?;
                                self.emit(Instruction::FieldSet {
                                    object: this_val,
                                    index,
                                    value,
                                });
                                return Ok(value);
                            }
                        }
                    }
                }
                return Err(error(format!(
                    "unknown local `{}` during CIR lowering",
                    name.text
                )));
            }
            Err(e) => return Err(e),
        };
        let ty = self.local_type(local)?;
        if operator == AssignmentOperator::NullCoalesce {
            let left = self.value(ty);
            self.emit(Instruction::Load {
                result: left,
                local,
            });
            let null = self.value(CirType::Ptr);
            self.emit(Instruction::ConstNull { result: null });
            let condition = self.value(CirType::Bool);
            self.emit(Instruction::Binary {
                result: condition,
                operator: BinaryOperator::NotEqual,
                left,
                right: null,
            });
            let keep = self.new_block();
            let assign = self.new_block();
            let merge = self.new_block();
            self.terminate(Terminator::Branch {
                condition,
                then_block: keep,
                else_block: assign,
            });
            self.current = keep;
            let keep_pred = self.current;
            self.terminate(Terminator::Jump(merge));
            self.current = assign;
            let right = self.lower_expression_as(value, ty)?;
            self.emit(Instruction::Store {
                local,
                value: right,
            });
            let assign_pred = self.current;
            self.terminate(Terminator::Jump(merge));
            self.current = merge;
            let result = self.value(ty);
            self.emit(Instruction::Phi {
                result,
                incoming: vec![(left, keep_pred), (right, assign_pred)],
            });
            return Ok(result);
        }
        let right = self.lower_expression_as(value, ty)?;
        let result = if operator == AssignmentOperator::Assign {
            right
        } else {
            let left = self.value(ty);
            self.emit(Instruction::Load {
                result: left,
                local,
            });
            let result = self.value(ty);
            let binary = assignment_binary(operator);
            if ty == CirType::Int && binary == BinaryOperator::Divide {
                self.emit(Instruction::CheckedIntDivide {
                    result,
                    left,
                    right,
                });
                self.check_pending_exception_now();
            } else if ty == CirType::Int && binary == BinaryOperator::Remainder {
                self.emit(Instruction::CheckedIntRemainder {
                    result,
                    left,
                    right,
                });
                self.check_pending_exception_now();
            } else {
                self.emit(Instruction::Binary {
                    result,
                    operator: binary,
                    left,
                    right,
                });
                if matches!(binary, BinaryOperator::Power | BinaryOperator::FloorDivide) {
                    self.check_pending_exception_now();
                }
            }
            result
        };
        self.emit(Instruction::Store {
            local,
            value: result,
        });
        Ok(result)
    }

    fn lower_mutation(
        &mut self,
        operand: &Expression,
        increment: bool,
        return_old: bool,
    ) -> Result<ValueId, LowerError> {
        let Expression::Name(name) = operand else {
            return Err(error("CIR mutation target is not a variable"));
        };
        let local = self.lookup(&name.text)?;
        let ty = self.local_type(local)?;
        let old = self.value(ty);
        self.emit(Instruction::Load { result: old, local });
        let one = self.value(ty);
        if ty == CirType::Double {
            self.emit(Instruction::ConstDouble {
                result: one,
                value: 1.0,
            });
        } else {
            self.emit(Instruction::ConstInt {
                result: one,
                value: 1,
            });
        }
        let new = self.value(ty);
        self.emit(Instruction::Binary {
            result: new,
            operator: if increment {
                BinaryOperator::Add
            } else {
                BinaryOperator::Subtract
            },
            left: old,
            right: one,
        });
        self.emit(Instruction::Store { local, value: new });
        Ok(if return_old { old } else { new })
    }

    fn map_literal_types(
        &self,
        entries: &[(Expression, Expression)],
        key_type: Option<&TypeRef>,
        value_type: Option<&TypeRef>,
    ) -> Result<(CirType, CirType), LowerError> {
        if entries.is_empty() {
            if let (Some(key_type), Some(value_type)) = (key_type, value_type) {
                return Ok((
                    lower_type_with_classes(key_type, self.class_ids)?,
                    lower_type_with_classes(value_type, self.class_ids)?,
                ));
            }
        }
        let keys = entries
            .iter()
            .map(|(key, _)| key.clone())
            .collect::<Vec<_>>();
        let values = entries
            .iter()
            .map(|(_, value)| value.clone())
            .collect::<Vec<_>>();
        Ok((
            self.list_literal_element_type(&keys)?,
            self.list_literal_element_type(&values)?,
        ))
    }

    fn list_literal_element_type(&self, elements: &[Expression]) -> Result<CirType, LowerError> {
        let mut current: Option<CirType> = None;
        for element in elements {
            let next = self.expression_type(element)?;
            current = Some(match current {
                None => next,
                Some(previous) if previous == next => previous,
                Some(CirType::Int) if next == CirType::Double => CirType::Double,
                Some(CirType::Double) if next == CirType::Int => CirType::Double,
                Some(_) => CirType::Object(3),
            });
        }
        Ok(current.unwrap_or(CirType::Object(3)))
    }

    }

