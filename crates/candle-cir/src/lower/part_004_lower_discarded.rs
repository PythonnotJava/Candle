impl<'a> FunctionBuilder<'a> {fn lower_discarded(&mut self, expression: &Expression) -> Result<(), LowerError> {
        if let Expression::Call {
            callee, arguments, ..
        } = expression
        {
            if let Expression::Member { object, member, .. } = callee.as_ref() {
                // Static method call as a statement: `Class.method(args);`
                if let Expression::Name(class_name) = object.as_ref() {
                    if let Some(class) = self.classes.get(&class_name.text).cloned() {
                        if let Some(hidden) = class.methods.get(&member.text).cloned() {
                            if let Some(signature) = self.signatures.get(&hidden).cloned() {
                                // A static method has no implicit `this` parameter, so
                                // its arity matches the written arguments exactly.
                                if signature.parameters.len() == arguments.len() {
                                    let values = arguments
                                        .iter()
                                        .zip(&signature.parameters)
                                        .map(|(argument, ty)| {
                                            self.lower_expression_as(argument, *ty)
                                        })
                                        .collect::<Result<Vec<_>, _>>()?;
                                    self.emit(Instruction::Call {
                                        result: None,
                                        function: hidden,
                                        arguments: values,
                                    });
                                    self.propagate_pending_exception_now()?;
                                    return Ok(());
                                }
                            }
                        }
                    }
                }
                // AtomicInt void methods: store, add, subtract
                if matches!(self.expression_type(object).ok(), Some(CirType::Object(id)) if self.classes.values().any(|class| class.id == id && class.name == "AtomicInt"))
                {
                    let object_val = self.lower_expression(object)?;
                    match member.text.as_str() {
                        "store" => {
                            let value = self.lower_expression_as(&arguments[0], CirType::Int)?;
                            self.emit(Instruction::AtomicIntStore {
                                object: object_val,
                                value,
                            });
                            return Ok(());
                        }
                        "add" => {
                            let delta = self.lower_expression_as(&arguments[0], CirType::Int)?;
                            let result = self.value(CirType::Int);
                            self.emit(Instruction::AtomicIntAdd {
                                result,
                                object: object_val,
                                delta,
                            });
                            return Ok(());
                        }
                        "subtract" => {
                            let neg_one = self.value(CirType::Int);
                            self.emit(Instruction::ConstInt {
                                result: neg_one,
                                value: -1,
                            });
                            let raw_delta =
                                self.lower_expression_as(&arguments[0], CirType::Int)?;
                            let delta = self.value(CirType::Int);
                            self.emit(Instruction::Binary {
                                result: delta,
                                operator: BinaryOperator::Multiply,
                                left: raw_delta,
                                right: neg_one,
                            });
                            let discard = self.value(CirType::Int);
                            self.emit(Instruction::AtomicIntAdd {
                                result: discard,
                                object: object_val,
                                delta,
                            });
                            return Ok(());
                        }
                        "fetchAdd" | "load" | "compareAndSwap" => {
                            // These return values but are called as statements; still execute
                            let _ = self.lower_expression(expression)?;
                            return Ok(());
                        }
                        _ => {}
                    }
                }
                if let Expression::Name(stream) = object.as_ref() {
                    if matches!(stream.text.as_str(), "stdout" | "stderr")
                        && matches!(member.text.as_str(), "write" | "writeLine")
                        && arguments.len() == 1
                    {
                        let value = self.lower_expression_as(&arguments[0], CirType::String)?;
                        self.emit(Instruction::StdWrite {
                            value,
                            stderr: stream.text == "stderr",
                            newline: member.text == "writeLine",
                        });
                        return Ok(());
                    }
                }
                if self.expression_type(object).ok() == Some(CirType::Object(30))
                    && matches!(
                        member.text.as_str(),
                        "write" | "writeLine" | "writeBytes" | "flush" | "close" | "truncate"
                    )
                {
                    let file = self.lower_expression(object)?;
                    let handle = self.value(CirType::Ptr);
                    self.emit(Instruction::FieldGet {
                        result: handle,
                        object: file,
                        index: 1,
                    });
                    if matches!(member.text.as_str(), "write" | "writeLine") {
                        let value = self.lower_expression_as(&arguments[0], CirType::String)?;
                        self.emit(Instruction::FileHandleWrite {
                            handle,
                            value,
                            newline: member.text == "writeLine",
                        });
                    } else if member.text == "writeBytes" {
                        let bytes = self.lower_expression(&arguments[0])?;
                        self.emit(Instruction::FileHandleWriteBytes { handle, bytes });
                    } else if member.text == "flush" {
                        self.emit(Instruction::FileHandleFlush { handle });
                    } else if member.text == "truncate" {
                        let length = self.lower_expression_as(&arguments[0], CirType::Int)?;
                        self.emit(Instruction::FileHandleTruncate { handle, length });
                    } else {
                        self.emit(Instruction::FileHandleClose { handle });
                    }
                    self.check_pending_exception_now();
                    return Ok(());
                }
                if self.expression_type(object).ok() == Some(CirType::Object(30))
                    && matches!(
                        member.text.as_str(),
                        "writeText" | "appendText" | "delete" | "copy" | "rename"
                    )
                {
                    let file = self.lower_expression(object)?;
                    let path = self.value(CirType::String);
                    self.emit(Instruction::FieldGet {
                        result: path,
                        object: file,
                        index: 0,
                    });
                    if member.text == "delete" {
                        self.emit(Instruction::FileDelete { path });
                    } else if matches!(member.text.as_str(), "copy" | "rename") {
                        let destination =
                            self.lower_expression_as(&arguments[0], CirType::String)?;
                        if member.text == "copy" {
                            self.emit(Instruction::FileCopy { path, destination });
                        } else {
                            self.emit(Instruction::FileRename { path, destination });
                        }
                    } else {
                        let value = self.lower_expression_as(&arguments[0], CirType::String)?;
                        self.emit(Instruction::FileWriteText {
                            path,
                            value,
                            append: member.text == "appendText",
                        });
                    }
                    return Ok(());
                }
                // Panum Array void方法特殊处理
                if let CirType::Object(class_id) = self.expression_type(object)? {
                    if let Some(class) = self.classes.values().find(|class| class.id == class_id) {
                        if (class.name.starts_with("Array__") || class.name.starts_with("Array"))
                            && member.text == "_set_flat" && arguments.len() == 2 {
                            let array_object = self.lower_expression(object)?;
                            let index = self.lower_expression(&arguments[0])?;
                            let value = self.lower_expression(&arguments[1])?;
                            self.emit(Instruction::ArraySetFlat {
                                array: array_object,
                                index,
                                value,
                            });
                            return Ok(());
                        }
                    }
                }
                if let CirType::Object(class_id) = self.expression_type(object)? {
                    if let Some(class) = self.classes.values().find(|class| class.id == class_id) {
                        if let Some(hidden) = class.methods.get(&member.text).cloned() {
                            if let Some(signature) = self.signatures.get(&hidden).cloned() {
                                if signature.return_type == CirType::Void {
                                    let mut values = vec![self.lower_expression(object)?];
                                    for (argument, ty) in
                                        arguments.iter().zip(signature.parameters.iter().skip(1))
                                    {
                                        values.push(self.lower_expression_as(argument, *ty)?);
                                    }
                                    let mut candidates = Vec::new();
                                    for candidate in self.classes.values() {
                                        let mut current = Some(candidate.name.as_str());
                                        let mut derives = false;
                                        while let Some(name) = current {
                                            if name == class.name {
                                                derives = true;
                                                break;
                                            }
                                            current = self
                                                .classes
                                                .get(name)
                                                .and_then(|value| value.parent.as_deref());
                                        }
                                        if derives {
                                            if let Some(target) =
                                                candidate.methods.get(&member.text)
                                            {
                                                candidates.push((candidate.id, target.clone()));
                                            }
                                        }
                                    }
                                    candidates.sort_by_key(|value| value.0);
                                    self.emit(Instruction::VirtualCall {
                                        result: None,
                                        object: values[0],
                                        candidates,
                                        return_type: CirType::Void,
                                        parameter_types: signature.parameters.clone(),
                                        arguments: values,
                                    });
                                    return Ok(());
                                }
                            }
                        }
                    }
                }
                if member.text == "add" && arguments.len() == 1 {
                    if let CirType::Object(class_id) = self.expression_type(object)? {
                        if let Some(class) =
                            self.classes.values().find(|class| class.id == class_id)
                        {
                            if class.name.starts_with("List__") {
                                let list_object = self.lower_expression(object)?;
                                let element_ty = class
                                    .element_type
                                    .ok_or_else(|| error("List element type missing"))?;
                                let value = self.lower_expression_as(&arguments[0], element_ty)?;
                                self.emit(Instruction::ListAdd {
                                    object: list_object,
                                    value,
                                });
                                return Ok(());
                            }
                        }
                    }
                }
            }
            if let Expression::Name(name) = callee.as_ref() {
                if let Some(signature) = self.signatures.get(&name.text).cloned() {
                    if signature.return_type == CirType::Void && name.text != "print" {
                        let values = arguments
                            .iter()
                            .zip(&signature.parameters)
                            .map(|(argument, ty)| self.lower_expression_as(argument, *ty))
                            .collect::<Result<Vec<_>, _>>()?;
                        self.emit(Instruction::Call {
                            result: None,
                            function: name.text.clone(),
                            arguments: values,
                        });
                        // A void call may raise (runtime error / unimplemented());
                        // check it right away so the exception escapes this frame.
                        self.propagate_pending_exception_now()?;
                        return Ok(());
                    }
                }
                if name.text == "print" {
                    let argument = arguments
                        .first()
                        .ok_or_else(|| error("print requires one argument"))?;
                    let argument_type = self.expression_type(argument)?;
                    if let CirType::Object(class_id) = argument_type {
                        if let Some(class) =
                            self.classes.values().find(|class| class.id == class_id)
                        {
                            // Search for toString in the class hierarchy
                            let mut current_class_name = Some(class.name.as_str());
                            let mut found_method = None;

                            while let Some(name) = current_class_name {
                                if let Some(current_class) = self.classes.get(name) {
                                    if let Some(hidden) = current_class.methods.get("toString") {
                                        found_method = Some(hidden.clone());
                                        break;
                                    }
                                    current_class_name = current_class.parent.as_deref();
                                } else {
                                    break;
                                }
                            }

                            if let Some(hidden) = found_method {
                                let object = self.lower_expression(argument)?;
                                let text = self.value(CirType::String);
                                self.emit(Instruction::Call {
                                    result: Some(text),
                                    function: hidden,
                                    arguments: vec![object],
                                });
                                self.emit(Instruction::Call {
                                    result: None,
                                    function: "print".into(),
                                    arguments: vec![text],
                                });
                                return Ok(());
                            }
                        }
                    }
                    let value = self.lower_expression(argument)?;
                    self.emit(Instruction::Call {
                        result: None,
                        function: "print".into(),
                        arguments: vec![value],
                    });
                    return Ok(());
                }
            }
        }
        // A void `reflect` extension method called as a statement:
        // `values.sortAscending();` — the value is discarded, but the call must run.
        if let Expression::Call {
            callee, arguments, ..
        } = expression
        {
            if let Expression::Member { object, member, .. } = callee.as_ref() {
                if let Ok(CirType::Object(class_id)) = self.expression_type(object) {
                    let class_name = self
                        .classes
                        .values()
                        .find(|class| class.id == class_id)
                        .map(|class| class.name.clone());
                    let mut candidates = vec![CirType::String];
                    if let Some(name) = class_name {
                        if name.starts_with("List__") {
                            candidates.push(CirType::Object(class_id));
                            candidates.push(CirType::Int);
                        }
                    }
                    for receiver_type in candidates {
                        if let Some(function) = self.extension_method(receiver_type, &member.text) {
                            if self
                                .signatures
                                .get(&function)
                                .map(|signature| signature.return_type == CirType::Void)
                                .unwrap_or(false)
                            {
                                self.lower_extension_call_discarded(
                                    object,
                                    receiver_type,
                                    function,
                                    arguments,
                                )?;
                                self.propagate_pending_exception_now()?;
                                return Ok(());
                            }
                        }
                    }
                }
            }
        }
        self.lower_expression(expression)?;
        Ok(())
    }

    fn extension_for(&self, receiver: CirType) -> Option<&ExtensionLayout<'a>> {
        self.extensions
            .iter()
            .find(|extension| extension.target == receiver)
    }

    /// Multiple `reflect T { ... }` blocks may target the same type (e.g. the
    /// prelude ships one for `String#toString` and the stdlib another for
    /// `String#split`), so method/getter lookup has to scan every extension
    /// for the receiver instead of stopping at the first one.
    fn extension_method(&self, receiver: CirType, name: &str) -> Option<String> {
        self.extensions
            .iter()
            .filter(|extension| extension.target == receiver)
            .find_map(|extension| extension.methods.get(name).cloned())
    }

    fn extension_getter(&self, receiver: CirType, name: &str) -> Option<(String, CirType)> {
        self.extensions
            .iter()
            .filter(|extension| extension.target == receiver)
            .find_map(|extension| extension.getters.get(name).cloned())
    }

    fn lower_extension_call(
        &mut self,
        receiver_expression: &Expression,
        receiver_type: CirType,
        function: String,
        arguments: &[Expression],
    ) -> Result<ValueId, LowerError> {
        let signature = self
            .signatures
            .get(&function)
            .cloned()
            .ok_or_else(|| error("reflect function signature missing"))?;
        let mut values = vec![self.lower_expression_as(receiver_expression, receiver_type)?];
        if signature.parameters.len() != arguments.len() + 1 {
            return Err(error("reflect argument count mismatch"));
        }
        for (argument, ty) in arguments.iter().zip(signature.parameters.iter().skip(1)) {
            values.push(self.lower_expression_as(argument, *ty)?);
        }
        let result = if signature.return_type == CirType::Void {
            None
        } else {
            Some(self.value(signature.return_type))
        };
        self.emit(Instruction::Call {
            result,
            function,
            arguments: values,
        });
        result.ok_or_else(|| error("void expression used as a value"))
    }

    /// Same as `lower_extension_call` but tolerates a `void` return type,
    /// which is what `values.sortAscending();` (statement position) needs.
    fn lower_extension_call_discarded(
        &mut self,
        receiver_expression: &Expression,
        receiver_type: CirType,
        function: String,
        arguments: &[Expression],
    ) -> Result<(), LowerError> {
        let signature = self
            .signatures
            .get(&function)
            .cloned()
            .ok_or_else(|| error("reflect function signature missing"))?;
        if signature.parameters.len() != arguments.len() + 1 {
            return Err(error("reflect argument count mismatch"));
        }
        let mut values = vec![self.lower_expression_as(receiver_expression, receiver_type)?];
        for (argument, ty) in arguments.iter().zip(signature.parameters.iter().skip(1)) {
            values.push(self.lower_expression_as(argument, *ty)?);
        }
        let result = if signature.return_type == CirType::Void {
            None
        } else {
            Some(self.value(signature.return_type))
        };
        self.emit(Instruction::Call {
            result,
            function,
            arguments: values,
        });
        Ok(())
    }

    fn lower_expression_as(
        &mut self,
        expression: &Expression,
        expected: CirType,
    ) -> Result<ValueId, LowerError> {
        let value = self.lower_expression(expression)?;
        let actual = self.value_type(value)?;
        if actual == expected {
            Ok(value)
        } else if matches!(expected, CirType::Object(3) | CirType::Ptr)
            && matches!(
                actual,
                CirType::Int | CirType::Double | CirType::Bool | CirType::Char
            )
        {
            let result = self.value(CirType::Object(3));
            self.emit(Instruction::BoxValue {
                result,
                operand: value,
                source_type: actual,
            });
            Ok(result)
        } else if is_reference_type(actual)
            && (is_reference_type(expected)
                || matches!(expected, CirType::Ptr | CirType::Object(3)))
        {
            Ok(value)
        } else if actual == CirType::Int && expected == CirType::Double {
            let result = self.value(CirType::Double);
            self.emit(Instruction::IntToDouble {
                result,
                operand: value,
            });
            Ok(result)
        } else if actual == CirType::Int && expected == CirType::Char {
            // Bootstrap: int (i64) to char (i32) truncation
            let result = self.value(CirType::Char);
            self.emit(Instruction::IntToChar {
                result,
                operand: value,
            });
            Ok(result)
        } else if actual == CirType::Char && expected == CirType::Int {
            // Bootstrap: char (i32) to int (i64) extension
            let result = self.value(CirType::Int);
            self.emit(Instruction::CharToInt {
                result,
                operand: value,
            });
            Ok(result)
        } else {
            Err(error(format!(
                "cannot lower conversion from {actual:?} to {expected:?}"
            )))
        }
    }

    }

