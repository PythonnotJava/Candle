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
        // Field default initializers (`int kind = 5;`). These run before the
        // constructor parameter fields so an explicit argument wins. They used
        // to be dropped entirely, which made every `= value` on a field a no-op.
        for (index, ty, expression) in class.field_defaults.clone() {
            let value = self.lower_expression_as(&expression, ty)?;
            self.emit(Instruction::FieldSet {
                object,
                index,
                value,
            });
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
                // A compound super argument must see the constructor's parameters,
                // not same-named locals in the code calling the constructor.
                let scoped = expressions.iter().any(|e| !matches!(e, Expression::Name(_)));
                if scoped {
                    self.names.push(HashMap::new());
                    self.constants.push(HashMap::new());
                    // A default null argument is a raw pointer in CIR. Preserve the
                    // declared object type for guarded calls such as x!.method().
                    for ((name, &ty), &value) in class.constructor_names.iter()
                        .zip(&class.constructor).zip(arguments)
                    {
                        let local = self.declare(name, ty, false);
                        self.emit(Instruction::Store { local, value });
                    }
                }
                let values = expressions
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
                    .collect::<Result<Vec<_>, _>>()?;
                if scoped {
                    self.names.pop();
                    self.constants.pop();
                }
                values
            } else {
                Vec::new()
            };
            if super_values.len() != parent_class.constructor.len() {
                return Err(error(format!("super constructor argument count mismatch in {class_name} calling {parent}")));
            }
            self.initialize_class_fields(object, &parent, &super_values)?;
            // The base constructor's *body* has to run too, not just its field
            // initialization. Without this a hierarchy like
            // `class Button inherit Widget` silently dropped everything the
            // base constructor did (`Widget() { this.id = next(); }`), which
            // made an object-oriented widget tree impossible.
            let parent_body = format!("{parent}____constructor_body");
            if self.signatures.contains_key(&parent_body) {
                let mut parent_arguments = vec![object];
                parent_arguments.extend(super_values.iter().copied());
                self.emit(Instruction::Call {
                    result: None,
                    function: parent_body,
                    arguments: parent_arguments,
                });
                self.propagate_pending_exception_now()?;
            }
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

    /// Lowers an operand of `String + x` to a String value: scalars go through
    /// the runtime `*_to_string` helpers, everything else is lowered as-is.
    fn string_operand(&mut self, operand: &Expression, ty: CirType) -> Result<ValueId, LowerError> {
        let value = self.lower_expression_as(operand, ty)?;
        self.scalar_text(value, ty)
    }

    fn scalar_text(&mut self, value: ValueId, ty: CirType) -> Result<ValueId, LowerError> {
        let function = match ty {
            CirType::Char => "candle_rt_char_to_string",
            CirType::Int => "candle_rt_int_to_string",
            CirType::Double => "candle_rt_double_to_string",
            CirType::Bool => "candle_rt_bool_to_string",
            CirType::String => return Ok(value),
            CirType::Nullable(_) => {
                return self.if_present(value, CirType::String, |builder| {
                    let unboxed = builder.unbox_scalar(value, ty.non_nullable())?;
                    builder.scalar_text(unboxed, ty.non_nullable())
                }, |builder| {
                    let result = builder.value(CirType::String);
                    builder.emit(Instruction::ConstString { result, value: "null".into() });
                    Ok(result)
                });
            }
            _ => return Err(error("expected scalar or String")),
        };
        let converted = self.value(CirType::String);
        self.emit(Instruction::Call {
            result: Some(converted),
            function: function.into(),
            arguments: vec![value],
        });
        Ok(converted)
    }

    fn lower_binary(
        &mut self,
        left: &Expression,
        operator: BinaryOperator,
        right: &Expression,
    ) -> Result<ValueId, LowerError> {
        let left_type = self.expression_type(left)?;
        let right_type = self.expression_type(right)?;
        if let Some(call) = self.resolve_binary_operator(left_type, operator, right_type, None) {
            let other = call.signature.parameters[1];
            // Reflection swaps arguments, never the source evaluation order.
            let left = self.lower_expression_as(left, if call.reflected { other } else { left_type })?;
            let right = self.lower_expression_as(right, if call.reflected { right_type } else { other })?;
            return self.binary_operator_call(operator, &call, left, right);
        }
        if matches!(operator, BinaryOperator::Equal | BinaryOperator::NotEqual)
            && left_type != CirType::Ptr && right_type != CirType::Ptr
            && (matches!(left_type, CirType::Nullable(_)) || matches!(right_type, CirType::Nullable(_)))
        {
            let left = self.lower_expression(left)?;
            let right = self.lower_expression(right)?;
            return self.nullable_equality(operator, left, right);
        }
        if operator == BinaryOperator::Add {
            let lt = left_type;
            let rt = right_type;
            // One side String, the other a scalar that formats to text:
            // `"count=" + n`, `n + " items"`, `true + "!"`. Both sides are
            // converted to String before the concat.
            let scalar_operand = |ty: CirType| {
                matches!(ty, CirType::Int | CirType::Double | CirType::Bool | CirType::Char)
            };
            let is_string_concat = (lt == CirType::String && rt == CirType::String)
                || (lt == CirType::String && scalar_operand(rt))
                || (rt == CirType::String && scalar_operand(lt));
            if is_string_concat {
                // Convert char operand to string via chr runtime call
                let left_val = self.string_operand(left, lt)?;
                let right_val = self.string_operand(right, rt)?;
                let result = self.value(CirType::String);
                self.emit(Instruction::StringConcat {
                    result,
                    left: left_val,
                    right: right_val,
                });
                return Ok(result);
            }
        }
        let operand_type = if left_type == CirType::Double || right_type == CirType::Double {
            CirType::Double
        } else {
            left_type
        };
        let left = self.lower_expression_as(left, operand_type)?;
        let right = self.lower_expression_as(right, operand_type)?;
        self.emit_builtin_binary(operator, left, right, operand_type)
    }

    fn emit_builtin_binary(
        &mut self,
        operator: BinaryOperator,
        left: ValueId,
        right: ValueId,
        operand_type: CirType,
    ) -> Result<ValueId, LowerError> {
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
            self.propagate_pending_exception_now()?;
        } else if operand_type == CirType::Int && operator == BinaryOperator::Remainder {
            self.emit(Instruction::CheckedIntRemainder {
                result,
                left,
                right,
            });
            self.propagate_pending_exception_now()?;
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
                self.propagate_pending_exception_now()?;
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

    fn unbox_scalar(&mut self, operand: ValueId, target_type: CirType) -> Result<ValueId, LowerError> {
        let result = self.value(target_type);
        self.emit(Instruction::TypeAssert { result, operand, target_type });
        self.propagate_pending_exception_now()?;
        Ok(result)
    }

    fn coalesce_type(&self, left: &Expression, right: &Expression) -> Result<CirType, LowerError> {
        match self.expression_type(left)? {
            nullable @ CirType::Nullable(_) => Ok(nullable.non_nullable()),
            _ => self.expression_type(right),
        }
    }

    fn lower_null_coalesce(
        &mut self,
        left: &Expression,
        right: &Expression,
    ) -> Result<ValueId, LowerError> {
        let ty = self.coalesce_type(left, right)?;
        let left_value = self.lower_expression(left)?;
        if !is_reference_type(self.value_type(left_value)?) {
            return Ok(left_value);
        }
        self.if_present(left_value, ty, |builder| {
            if matches!(builder.value_type(left_value)?, CirType::Ptr | CirType::Nullable(_))
                && !is_reference_type(ty) {
                builder.unbox_scalar(left_value, ty)
            } else {
                Ok(left_value)
            }
        }, |builder| builder.lower_expression_as(right, ty))
    }

    fn if_present(
        &mut self,
        value: ValueId,
        ty: CirType,
        present: impl FnOnce(&mut Self) -> Result<ValueId, LowerError>,
        missing: impl FnOnce(&mut Self) -> Result<ValueId, LowerError>,
    ) -> Result<ValueId, LowerError> {
        let null = self.value(CirType::Ptr);
        self.emit(Instruction::ConstNull { result: null });
        let condition = self.value(CirType::Bool);
        self.emit(Instruction::Binary {
            result: condition,
            operator: BinaryOperator::NotEqual,
            left: null,
            right: value,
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
        let left_result = present(self)?;
        let left_pred = self.current;
        self.terminate(Terminator::Jump(merge));
        self.current = right_block;
        let right_value = missing(self)?;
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

