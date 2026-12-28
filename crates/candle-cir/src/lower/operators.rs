// Resolve a method once for type inference and use the same selection rules
// when emitting code. Ordinary methods with a dunder spelling are callable
// explicitly but never implement an operator.
struct OperatorCall {
    name: &'static str,
    target: String,
    signature: Signature,
    reflected: bool,
    negate: bool,
}

impl FunctionBuilder<'_> {
    fn operator_class(&self, ty: CirType) -> Option<&ClassLayout> {
        let CirType::Object(id) = ty else {
            return None;
        };
        self.classes.values().find(|class| class.id == id)
    }

    fn operator_method(&self, receiver: CirType, name: &'static str) -> Option<OperatorCall> {
        let class = self.operator_class(receiver)?;
        if !class.operators.contains(name) {
            return None;
        }
        let target = class.methods.get(name)?;
        Some(OperatorCall {
            name,
            target: target.clone(),
            signature: self.signatures.get(target)?.clone(),
            reflected: false,
            negate: false,
        })
    }

    fn derives_from(&self, class: &ClassLayout, base: u32) -> bool {
        if class.id == base {
            return true;
        }
        if class.parent.is_none() && class.interfaces.is_empty() {
            return false;
        }
        let mut stack = vec![class];
        let mut seen = std::collections::HashSet::new();
        while let Some(current) = stack.pop() {
            if current.id == base {
                return true;
            }
            if seen.insert(current.id) {
                for name in current.parent.iter().chain(&current.interfaces) {
                    if let Some(parent) = self.classes.get(name) {
                        stack.push(parent);
                    }
                }
            }
        }
        false
    }

    fn operator_accepts(&self, expected: CirType, actual: CirType) -> bool {
        use CirType::*;
        if expected == actual {
            return true;
        }
        match (expected, actual) {
            (Nullable(_), Ptr) => true,
            (Nullable(_), value) => self.operator_accepts(expected.non_nullable(), value),
            (Object(3), _) | (Object(_), Ptr) | (Double, Int) | (Int, Char) | (Char, Int) => true,
            (Object(base), Object(_)) => self.operator_class(actual).is_some_and(|class| {
                (class.name == "List__Object"
                    && self
                        .operator_class(expected)
                        .is_some_and(|layout| layout.name.starts_with("List__")))
                    || self.derives_from(class, base)
            }),
            _ => false,
        }
    }

    fn resolve_binary_operator(
        &self,
        lhs: CirType,
        op: BinaryOperator,
        rhs: CirType,
        inplace: Option<&'static str>,
    ) -> Option<OperatorCall> {
        // null literals are identity checks. Never invoke a method on null.
        if matches!(op, BinaryOperator::Equal | BinaryOperator::NotEqual)
            && (lhs == CirType::Ptr || rhs == CirType::Ptr)
        {
            return None;
        }
        if !matches!(lhs, CirType::Object(_)) && !matches!(rhs, CirType::Object(_)) {
            return None;
        }
        for (name, reflected, negate) in [
            (inplace, false, false),
            (magic::binary(op), false, false),
            (magic::reflected(op), true, false),
            (magic::complement(op), false, true),
            (magic::complement(op), true, true),
        ] {
            let Some(name) = name else { continue };
            let (receiver, operand) = if reflected { (rhs, lhs) } else { (lhs, rhs) };
            let Some(mut call) = self.operator_method(receiver, name) else {
                continue;
            };
            if negate && call.signature.return_type != CirType::Bool {
                continue;
            }
            if let [_, expected] = call.signature.parameters.as_slice() {
                if self.operator_accepts(*expected, operand) {
                    call.reflected = reflected;
                    call.negate = negate;
                    return Some(call);
                }
            }
        }
        None
    }

    fn emit_operator_call(
        &mut self,
        call: &OperatorCall,
        arguments: Vec<ValueId>,
    ) -> Result<Option<ValueId>, LowerError> {
        let signature = &call.signature;
        let Some(CirType::Object(receiver)) = signature.parameters.first() else {
            return Err(error("operator is not an instance method"));
        };
        if arguments.len() != signature.parameters.len() {
            return Err(error(format!("invalid arity for operator {}", call.name)));
        }
        let result =
            (signature.return_type != CirType::Void).then(|| self.value(signature.return_type));
        // Skip the virtual dispatch table when there are no annotated
        // overrides. An inherited implementation remains visible to children.
        let mut overrides = Vec::new();
        for class in self.classes.values() {
            if !class.operators.contains(call.name) {
                continue;
            }
            let Some(target) = class.methods.get(call.name) else {
                continue;
            };
            if target != &call.target && self.derives_from(class, *receiver) {
                overrides.push((class.id, target.clone()));
            }
        }
        if overrides.is_empty() {
            self.emit(Instruction::Call {
                result,
                function: call.target.clone(),
                arguments,
            });
        } else {
            overrides.sort_by_key(|v| v.0);
            overrides.insert(0, (*receiver, call.target.clone()));
            self.emit(Instruction::VirtualCall {
                result,
                object: arguments[0],
                candidates: overrides,
                return_type: signature.return_type,
                parameter_types: signature.parameters.clone(),
                arguments,
            });
        }
        self.propagate_pending_exception_now()?;
        if let Some(value) = result {
            if call.negate {
                let inverted = self.value(CirType::Bool);
                self.emit(Instruction::Unary {
                    result: inverted,
                    operator: UnaryOperator::Not,
                    operand: value,
                });
                return Ok(Some(inverted));
            }
        }
        Ok(result)
    }

    fn operator_value(
        &mut self,
        call: &OperatorCall,
        args: Vec<ValueId>,
    ) -> Result<ValueId, LowerError> {
        self.emit_operator_call(call, args)?
            .ok_or_else(|| error("operator must return a value"))
    }

    fn binary_operator_call(
        &mut self,
        op: BinaryOperator,
        call: &OperatorCall,
        lhs: ValueId,
        rhs: ValueId,
    ) -> Result<ValueId, LowerError> {
        let (receiver, argument) = if call.reflected {
            (rhs, lhs)
        } else {
            (lhs, rhs)
        };
        let args = vec![receiver, argument];
        if call.signature.return_type.non_nullable() != CirType::Bool
            || !matches!(op, BinaryOperator::Equal | BinaryOperator::NotEqual)
        {
            return self.operator_value(call, args);
        }
        self.compare_present(
            op,
            receiver,
            argument,
            call.signature.return_type,
            |builder| builder.operator_value(call, args),
        )
    }

    fn nullable_equality(
        &mut self,
        op: BinaryOperator,
        lhs: ValueId,
        rhs: ValueId,
    ) -> Result<ValueId, LowerError> {
        self.compare_present(op, lhs, rhs, CirType::Bool, |builder| {
            let mut values = [lhs, rhs];
            for value in &mut values {
                let ty = builder.value_type(*value)?;
                if matches!(ty, CirType::Nullable(_)) {
                    *value = builder.unbox_scalar(*value, ty.non_nullable())?;
                }
            }
            let [left, right] = values;
            let lhs = builder.value_type(left)?;
            let rhs = builder.value_type(right)?;
            let ty = if lhs == CirType::Double || rhs == CirType::Double {
                CirType::Double
            } else if lhs == CirType::Int || rhs == CirType::Int {
                CirType::Int
            } else {
                lhs
            };
            let left = builder.coerce_value(left, ty)?;
            let right = builder.coerce_value(right, ty)?;
            builder.emit_builtin_binary(op, left, right, ty)
        })
    }

    fn compare_present(
        &mut self,
        op: BinaryOperator,
        lhs: ValueId,
        rhs: ValueId,
        result_ty: CirType,
        compare: impl FnOnce(&mut Self) -> Result<ValueId, LowerError>,
    ) -> Result<ValueId, LowerError> {
        // A reference may be null at runtime. Either null means identity
        // comparison. A scalar is always distinct from a null receiver.
        let left_ref = is_reference_type(self.value_type(lhs)?);
        let right_ref = is_reference_type(self.value_type(rhs)?);
        let null = self.value(CirType::Ptr);
        self.emit(Instruction::ConstNull { result: null });
        let identity = self.new_block();
        let exit = self.new_block();
        for value in [left_ref.then_some(lhs), right_ref.then_some(rhs)]
            .into_iter()
            .flatten()
        {
            let next = self.new_block();
            let test = self.value(CirType::Bool);
            self.emit(Instruction::Binary {
                result: test,
                operator: BinaryOperator::Equal,
                left: null,
                right: value,
            });
            self.terminate(Terminator::Branch {
                condition: test,
                then_block: identity,
                else_block: next,
            });
            self.current = next;
        }
        let compared = compare(self)?;
        let pred = self.current;
        self.terminate(Terminator::Jump(exit));
        self.current = identity;
        let same = self.value(CirType::Bool);
        if left_ref && right_ref {
            self.emit(Instruction::Binary {
                result: same,
                operator: op,
                left: lhs,
                right: rhs,
            });
        } else {
            self.emit(Instruction::ConstBool {
                result: same,
                value: op == BinaryOperator::NotEqual,
            });
        }
        let same = self.coerce_value(same, result_ty)?;
        self.terminate(Terminator::Jump(exit));
        self.current = exit;
        let result = self.value(result_ty);
        self.emit(Instruction::Phi {
            result,
            incoming: vec![(same, identity), (compared, pred)],
        });
        Ok(result)
    }
}

// A place captures its receiver and index exactly once. Reading it before
// the RHS and reusing it at writeback also handles throwing getters and
// overloaded operators without partially storing the result.
enum Place {
    Local(LocalId),
    Static(String),
    Field {
        object: ValueId,
        index: usize,
    },
    Cell(ValueId),
    List {
        object: ValueId,
        index: ValueId,
    },
    Map {
        object: ValueId,
        key: ValueId,
    },
    Indexed {
        object: ValueId,
        index: ValueId,
        receiver: CirType,
        setter: OperatorCall,
    },
}

impl FunctionBuilder<'_> {
    fn lower_place(&mut self, expr: &Expression) -> Result<(Place, CirType), LowerError> {
        let static_field = |(name, ty, getter): &(String, CirType, bool)| {
            if *getter {
                Err(error("cannot assign to a static getter"))
            } else {
                Ok((Place::Static(name.clone()), *ty))
            }
        };
        match expr {
            Expression::Group { expression, .. } => self.lower_place(expression),
            Expression::Name(name) => {
                if let Ok(local) = self.lookup(&name.text) {
                    return Ok((Place::Local(local), self.local_type(local)?));
                }
                if let Some(field) = self
                    .current_class
                    .as_ref()
                    .and_then(|name| self.classes.get(name))
                    .and_then(|class| class.static_fields.get(&name.text))
                {
                    return static_field(field);
                }
                let local = self.lookup("this")?;
                let receiver = self.local_type(local)?;
                let (index, ty) = self
                    .class_field(receiver, &name.text)
                    .ok_or_else(|| error(format!("unknown assignment target {}", name.text)))?;
                let object = self.value(receiver);
                self.emit(Instruction::Load {
                    result: object,
                    local,
                });
                Ok((Place::Field { object, index }, ty))
            }
            Expression::Member { object, member, .. } => {
                if let Expression::Name(name) = object.as_ref() {
                    if let Some(field) = self
                        .classes
                        .get(&name.text)
                        .and_then(|class| class.static_fields.get(&member.text))
                    {
                        return static_field(field);
                    }
                }
                let receiver = self.expression_type(object)?;
                let (index, ty) = self
                    .class_field(receiver, &member.text)
                    .ok_or_else(|| error(format!("unknown field {}", member.text)))?;
                let object = self.lower_expression(object)?;
                Ok((Place::Field { object, index }, ty))
            }
            Expression::CellGet {
                cell, value_type, ..
            } => {
                let ty = lower_type_with_classes(value_type, self.class_ids)?;
                Ok((Place::Cell(self.lower_expression(cell)?), ty))
            }
            Expression::Index { object, index, .. } => {
                let receiver = self.expression_type(object)?;
                let object = self.lower_expression(object)?;
                let class = self
                    .operator_class(receiver)
                    .ok_or_else(|| error("invalid index receiver"))?;
                if class.name.starts_with("List__") {
                    let ty = class
                        .element_type
                        .ok_or_else(|| error("missing list element type"))?;
                    let index = self.lower_expression_as(index, CirType::Int)?;
                    Ok((Place::List { object, index }, ty))
                } else if class.name.starts_with("Map__") {
                    let ty = class
                        .value_type
                        .ok_or_else(|| error("missing map value type"))?;
                    let key_ty = class
                        .key_type
                        .ok_or_else(|| error("missing map key type"))?;
                    let key = self.lower_expression_as(index, key_ty)?;
                    Ok((Place::Map { object, key }, ty))
                } else {
                    let setter = self
                        .operator_method(receiver, "__set__")
                        .ok_or_else(|| error("missing @operator __set__"))?;
                    let &[_, key_ty, ty] = setter.signature.parameters.as_slice() else {
                        return Err(error("bad __set__ signature"));
                    };
                    let index = self.lower_expression_as(index, key_ty)?;
                    Ok((
                        Place::Indexed {
                            object,
                            index,
                            receiver,
                            setter,
                        },
                        ty,
                    ))
                }
            }
            _ => Err(error("CIR assignment requires a writable target")),
        }
    }

    fn read_place(&mut self, place: &Place, ty: CirType) -> Result<ValueId, LowerError> {
        if let Place::Indexed {
            object,
            index,
            receiver,
            ref setter,
        } = *place
        {
            let getter = self
                .operator_method(receiver, "__get__")
                .ok_or_else(|| error("compound indexed assignment requires @operator __get__"))?;
            if getter.signature.parameters.get(1) != setter.signature.parameters.get(1)
                || getter.signature.return_type != ty
            {
                return Err(error("mismatched __get__ and __set__ signatures"));
            }
            return self.operator_value(&getter, vec![object, index]);
        }
        let result = self.value(ty);
        match *place {
            Place::Local(local) => self.emit(Instruction::Load { result, local }),
            Place::Static(ref name) => self.emit(Instruction::StaticLoad {
                result,
                name: name.clone(),
            }),
            Place::Field { object, index } => self.emit(Instruction::FieldGet {
                result,
                object,
                index,
            }),
            Place::Cell(cell) => self.emit(Instruction::CellGet { result, cell }),
            Place::List { object, index } => {
                self.emit(Instruction::ListGet {
                    result,
                    object,
                    index,
                });
                self.propagate_pending_exception_now()?;
            }
            Place::Map { object, key } => {
                self.emit(Instruction::MapGet {
                    result,
                    object,
                    key,
                });
                self.propagate_pending_exception_now()?;
            }
            Place::Indexed { .. } => unreachable!(),
        }
        Ok(result)
    }

    fn write_place(&mut self, place: Place, value: ValueId) -> Result<(), LowerError> {
        match place {
            Place::Local(local) => self.emit(Instruction::Store { local, value }),
            Place::Static(name) => self.emit(Instruction::StaticStore { name, value }),
            Place::Field { object, index } => self.emit(Instruction::FieldSet {
                object,
                index,
                value,
            }),
            Place::Cell(cell) => {
                let result = self.value(self.value_type(value)?);
                self.emit(Instruction::CellSet {
                    result,
                    cell,
                    value,
                });
            }
            Place::List { object, index } => {
                self.emit(Instruction::ListSet {
                    object,
                    index,
                    value,
                });
                self.propagate_pending_exception_now()?;
            }
            Place::Map { object, key } => {
                self.emit(Instruction::MapSet { object, key, value });
                self.propagate_pending_exception_now()?;
            }
            Place::Indexed {
                object,
                index,
                setter,
                ..
            } => {
                self.emit_operator_call(&setter, vec![object, index, value])?;
            }
        }
        Ok(())
    }

    fn lower_assignment(
        &mut self,
        target: &Expression,
        operator: AssignmentOperator,
        value: &Expression,
    ) -> Result<ValueId, LowerError> {
        let (place, ty) = self.lower_place(target)?;
        if operator == AssignmentOperator::Assign {
            let right = self.lower_expression_as(value, ty)?;
            self.write_place(place, right)?;
            return Ok(right);
        }
        let old = self.read_place(&place, ty)?;
        if operator == AssignmentOperator::NullCoalesce {
            if !is_reference_type(ty) && ty != CirType::Function {
                return Ok(old);
            }
            let null = self.value(CirType::Ptr);
            self.emit(Instruction::ConstNull { result: null });
            let condition = self.value(CirType::Bool);
            self.emit(Instruction::Binary {
                result: condition,
                operator: BinaryOperator::NotEqual,
                left: old,
                right: null,
            });
            let keep = self.current;
            let assign = self.new_block();
            let merge = self.new_block();
            self.terminate(Terminator::Branch {
                condition,
                then_block: merge,
                else_block: assign,
            });
            self.current = assign;
            let right = self.lower_expression_as(value, ty)?;
            self.write_place(place, right)?;
            let assign_pred = self.current;
            self.terminate(Terminator::Jump(merge));
            self.current = merge;
            let result = self.value(ty);
            self.emit(Instruction::Phi {
                result,
                incoming: vec![(old, keep), (right, assign_pred)],
            });
            return Ok(result);
        }
        let binary =
            magic::assignment(operator).ok_or_else(|| error("invalid compound assignment"))?;
        let lhs = self.value_type(old)?;
        let rhs = self.expression_type(value)?;
        let result = if let Some(call) =
            self.resolve_binary_operator(lhs, binary, rhs, magic::inplace(operator))
        {
            let expected = call.signature.parameters[1];
            let left = if call.reflected {
                self.coerce_value(old, expected)?
            } else {
                old
            };
            let right =
                self.lower_expression_as(value, if call.reflected { rhs } else { expected })?;
            self.binary_operator_call(binary, &call, left, right)?
        } else {
            let right = self.lower_expression_as(value, lhs)?;
            self.emit_builtin_binary(binary, old, right, lhs)?
        };
        let assigned = self.coerce_value(result, ty)?;
        self.write_place(place, assigned)?;
        Ok(assigned)
    }

    fn lower_mutation(
        &mut self,
        operand: &Expression,
        increment: bool,
        return_old: bool,
    ) -> Result<ValueId, LowerError> {
        let (place, ty) = self.lower_place(operand)?;
        let old = self.read_place(&place, ty)?;
        let old_ty = self.value_type(old)?;
        let op = if increment {
            UnaryOperator::PreIncrement
        } else {
            UnaryOperator::PreDecrement
        };
        let new = if let Some(call) = self.operator_method(old_ty, magic::unary(op)) {
            self.operator_value(&call, vec![old])?
        } else {
            let one = self.value(old_ty);
            match old_ty {
                CirType::Double => self.emit(Instruction::ConstDouble {
                    result: one,
                    value: 1.0,
                }),
                CirType::Int => self.emit(Instruction::ConstInt {
                    result: one,
                    value: 1,
                }),
                _ => return Err(error("missing increment/decrement operator")),
            }
            let binary = if increment {
                BinaryOperator::Add
            } else {
                BinaryOperator::Subtract
            };
            self.emit_builtin_binary(binary, old, one, old_ty)?
        };
        let assigned = self.coerce_value(new, ty)?;
        self.write_place(place, assigned)?;
        Ok(if return_old { old } else { assigned })
    }
}
