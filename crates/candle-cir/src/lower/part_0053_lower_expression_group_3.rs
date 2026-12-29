impl<'a> FunctionBuilder<'a> {
    fn lower_expression_group_3(&mut self, expression: &Expression) -> Result<ValueId, LowerError> {
        match expression {

            Expression::Call {
                callee, arguments, ..
            } => {
                if let Expression::Name(name) = callee.as_ref() {
                    if name.text == "unimplemented" {
                        // Option B: "not implemented yet" is a library builtin, not syntax.
                        self.emit(Instruction::Call {
                            result: None,
                            function: "unimplemented".into(),
                            arguments: vec![],
                        });
                        self.propagate_pending_exception_now()?;
                        return Ok(self.value(CirType::Void));
                    }
                    if name.text == "httpPost" {
                        let future = self
                            .classes
                            .get("Future__HttpResponse")
                            .ok_or_else(|| error("missing Future__HttpResponse specialization"))?;
                        let url = self.lower_expression_as(&arguments[0], CirType::String)?;
                        let body = self.lower_expression_as(&arguments[1], CirType::String)?;
                        let content_type =
                            self.lower_expression_as(&arguments[2], CirType::String)?;
                        let result = self.value(CirType::Object(future.id));
                        self.emit(Instruction::HttpPost {
                            result,
                            url,
                            body,
                            content_type,
                            future_type_id: future.id,
                        });
                        return Ok(result);
                    }
                    if name.text == "httpGetResponse" {
                        let url = arguments
                            .first()
                            .ok_or_else(|| error("httpGetResponse requires one URL"))?;
                        let url = self.lower_expression_as(url, CirType::String)?;
                        let future = self
                            .classes
                            .get("Future__HttpResponse")
                            .ok_or_else(|| error("missing Future__HttpResponse specialization"))?;
                        let result = self.value(CirType::Object(future.id));
                        self.emit(Instruction::HttpGetResponse {
                            result,
                            url,
                            future_type_id: future.id,
                        });
                        return Ok(result);
                    }
                    if name.text == "listDir" || name.text == "argv" {
                        let list = self
                            .classes
                            .get("List__String")
                            .ok_or_else(|| error("missing specialized `List__String`"))?;
                        let list_type_id = list.id;
                        let result = self.value(CirType::Ptr);
                        if name.text == "argv" {
                            self.emit(Instruction::Argv {
                                result,
                                list_type_id,
                            });
                        } else {
                            let path = arguments
                                .first()
                                .ok_or_else(|| error("listDir requires one path"))?;
                            let path = self.lower_expression_as(path, CirType::String)?;
                            self.emit(Instruction::ListDir {
                                result,
                                path,
                                list_type_id,
                            });
                        }
                        return Ok(result);
                    }
                    if name.text == "httpGet" {
                        let url = arguments
                            .first()
                            .ok_or_else(|| error("httpGet requires one URL"))?;
                        let url = self.lower_expression_as(url, CirType::String)?;
                        let future = self
                            .classes
                            .get("Future__String")
                            .ok_or_else(|| error("missing Future__String specialization"))?;
                        let result = self.value(CirType::Object(future.id));
                        self.emit(Instruction::HttpGet {
                            result,
                            url,
                            future_type_id: future.id,
                        });
                        return Ok(result);
                    }
                }
                if let Expression::Member { object, member, .. } = callee.as_ref() {
                    if matches!(object.as_ref(), Expression::Name(name) if name.text == "Future")
                        && member.text == "delayed"
                    {
                        let duration = self.lower_expression(&arguments[0])?;
                        let microseconds = self.value(CirType::Int);
                        self.emit(Instruction::FieldGet {
                            result: microseconds,
                            object: duration,
                            index: 0,
                        });
                        let future = self
                            .classes
                            .get("Future__int")
                            .ok_or_else(|| error("missing Future__int"))?;
                        let result = self.value(CirType::Object(future.id));
                        self.emit(Instruction::FutureDelayed {
                            result,
                            microseconds,
                            future_type_id: future.id,
                        });
                        return Ok(result);
                    }
                    if matches!(self.expression_type(object).ok(), Some(CirType::Object(id)) if self.classes.values().any(|class| class.id == id && class.name == "HttpResponse"))
                    {
                        let response = self.lower_expression(object)?;
                        if member.text == "text" {
                            let result = self.value(CirType::String);
                            self.emit(Instruction::HttpResponseBody { result, response });
                            return Ok(result);
                        }
                        if member.text == "header" {
                            let name = self.lower_expression_as(&arguments[0], CirType::String)?;
                            let result = self.value(CirType::String);
                            self.emit(Instruction::HttpResponseHeader {
                                result,
                                response,
                                name,
                            });
                            return Ok(result);
                        }
                    }
                    if matches!(self.expression_type(object).ok(), Some(CirType::Object(id)) if self.classes.values().any(|class| class.id == id && class.name == "AtomicInt"))
                    {
                        let object_val = self.lower_expression(object)?;
                        match member.text.as_str() {
                            "load" => {
                                let result = self.value(CirType::Int);
                                self.emit(Instruction::AtomicIntLoad {
                                    result,
                                    object: object_val,
                                });
                                return Ok(result);
                            }
                            "fetchAdd" => {
                                let delta =
                                    self.lower_expression_as(&arguments[0], CirType::Int)?;
                                let result = self.value(CirType::Int);
                                self.emit(Instruction::AtomicIntAdd {
                                    result,
                                    object: object_val,
                                    delta,
                                });
                                return Ok(result);
                            }
                            "compareAndSwap" => {
                                let expected =
                                    self.lower_expression_as(&arguments[0], CirType::Int)?;
                                let desired =
                                    self.lower_expression_as(&arguments[1], CirType::Int)?;
                                let result = self.value(CirType::Bool);
                                self.emit(Instruction::AtomicIntCompareAndSwap {
                                    result,
                                    object: object_val,
                                    expected,
                                    desired,
                                });
                                return Ok(result);
                            }
                            _ => {}
                        }
                    }
                }
                if let Expression::SafeMember { object, member, .. } = callee.as_ref() {
                    let CirType::Object(class_id) = self.expression_type(object)? else {
                        return Err(error("safe method call requires object"));
                    };
                    let class = self
                        .classes
                        .values()
                        .find(|class| class.id == class_id)
                        .ok_or_else(|| error("safe call class layout missing"))?;
                    let hidden = class
                        .methods
                        .get(&member.text)
                        .cloned()
                        .ok_or_else(|| error(format!("unknown method `{}`", member.text)))?;
                    let signature = self
                        .signatures
                        .get(&hidden)
                        .cloned()
                        .ok_or_else(|| error("safe call signature missing"))?;
                    if signature.return_type == CirType::Void {
                        return Err(error("safe call to void method is not an expression"));
                    }
                    let object_value = self.lower_expression(object)?;
                    let null = self.value(CirType::Ptr);
                    self.emit(Instruction::ConstNull { result: null });
                    let is_null = self.value(CirType::Bool);
                    self.emit(Instruction::Binary {
                        result: is_null,
                        operator: BinaryOperator::Equal,
                        left: object_value,
                        right: null,
                    });
                    let null_block = self.new_block();
                    let call_block = self.new_block();
                    let merge = self.new_block();
                    self.terminate(Terminator::Branch {
                        condition: is_null,
                        then_block: null_block,
                        else_block: call_block,
                    });
                    self.current = null_block;
                    let null_result = self.value(signature.return_type.nullable());
                    self.emit(Instruction::ConstNull {
                        result: null_result,
                    });
                    let null_pred = self.current;
                    self.terminate(Terminator::Jump(merge));
                    self.current = call_block;
                    let mut values = vec![object_value];
                    for (argument, ty) in arguments.iter().zip(signature.parameters.iter().skip(1))
                    {
                        values.push(self.lower_expression_as(argument, *ty)?);
                    }
                    let call_result = self.value(signature.return_type);
                    self.emit(Instruction::Call {
                        result: Some(call_result),
                        function: hidden,
                        arguments: values,
                    });
                    self.propagate_pending_exception_now()?;
                    let call_result = self.coerce_value(call_result, signature.return_type.nullable())?;
                    let call_pred = self.current;
                    self.terminate(Terminator::Jump(merge));
                    self.current = merge;
                    let result = self.value(signature.return_type.nullable());
                    self.emit(Instruction::Phi {
                        result,
                        incoming: vec![(null_result, null_pred), (call_result, call_pred)],
                    });
                    return Ok(result);
                }
                if let Expression::Name(name) = callee.as_ref() {
                    if let Some(class) = self.classes.get(&name.text).cloned() {
                        let result = self.value(CirType::Object(class.id));
                        if class.name.starts_with("Map__") {
                            if !arguments.is_empty() {
                                return Err(error("Map constructor takes no arguments"));
                            }
                            let key_type = class
                                .key_type
                                .ok_or_else(|| error("Map key type missing"))?;
                            let value_type = class
                                .value_type
                                .ok_or_else(|| error("Map value type missing"))?;
                            self.emit(Instruction::MapNew {
                                result,
                                type_id: class.id,
                                keys_are_references: is_gc_reference(key_type),
                                values_are_references: is_gc_reference(value_type),
                            });
                            return Ok(result);
                        }
                        if class.name.starts_with("Set__") {
                            if !arguments.is_empty() {
                                return Err(error("Set constructor takes no arguments"));
                            }
                            self.emit(Instruction::SetNew {
                                result,
                                type_id: class.id,
                                elements_are_references: class
                                    .element_type
                                    .is_some_and(is_gc_reference),
                            });
                            return Ok(result);
                        }
                        if class.name.starts_with("List__") {
                            if !arguments.is_empty() {
                                return Err(error("List constructor takes no arguments"));
                            }
                            self.emit(Instruction::ListNew {
                                result,
                                type_id: class.id,
                                elements_are_references: class
                                    .element_type
                                    .is_some_and(is_gc_reference),
                            });
                            return Ok(result);
                        }
                        self.emit(Instruction::ObjectNew {
                            result,
                            type_id: class.id,
                            field_count: class.field_count,
                            reference_mask: class.reference_mask,
                        });
                        if arguments.len() != class.constructor.len() {
                            return Err(error("constructor argument count mismatch"));
                        }
                        let values = arguments
                            .iter()
                            .zip(&class.constructor)
                            .map(|(argument, ty)| self.lower_expression_as(argument, *ty))
                            .collect::<Result<Vec<_>, _>>()?;
                        if class.name == "Duration" {
                            let factors = [
                                86_400_000_000i64,
                                3_600_000_000,
                                60_000_000,
                                1_000_000,
                                1_000,
                                1,
                            ];
                            let mut total = None;
                            for (component, factor) in values.iter().zip(factors) {
                                let factor_value = self.value(CirType::Int);
                                self.emit(Instruction::ConstInt {
                                    result: factor_value,
                                    value: factor,
                                });
                                let part = self.value(CirType::Int);
                                self.emit(Instruction::Binary {
                                    result: part,
                                    operator: BinaryOperator::Multiply,
                                    left: *component,
                                    right: factor_value,
                                });
                                total = Some(if let Some(previous) = total {
                                    let sum = self.value(CirType::Int);
                                    self.emit(Instruction::Binary {
                                        result: sum,
                                        operator: BinaryOperator::Add,
                                        left: previous,
                                        right: part,
                                    });
                                    sum
                                } else {
                                    part
                                });
                            }
                            self.emit(Instruction::FieldSet {
                                object: result,
                                index: 0,
                                value: total.expect("duration total"),
                            });
                            return Ok(result);
                        }
                        if class.name == "AtomicInt" {
                            let initial = values[0];
                            let atom = self.value(CirType::Object(class.id));
                            self.emit(Instruction::AtomicIntNew {
                                result: atom,
                                initial,
                            });
                            return Ok(atom);
                        }
                        self.initialize_class_fields(result, &class.name, &values)?;
                        let constructor_body = format!("{}____constructor_body", class.name);
                        if self.signatures.contains_key(&constructor_body) {
                            let mut constructor_arguments = vec![result];
                            constructor_arguments.extend(values.iter().copied());
                            self.emit(Instruction::Call {
                                result: None,
                                function: constructor_body,
                                arguments: constructor_arguments,
                            });
                            self.propagate_pending_exception_now()?;
                        }
                        if class.name == "File" {
                            let handle = self.value(CirType::Ptr);
                            self.emit(Instruction::FileOpen {
                                result: handle,
                                path: values[0],
                                mode: values[1],
                                content_type: values[2],
                                encoding: values[3],
                            });
                            // A failed open returns null. Propagate before storing the handle.
                            self.propagate_pending_exception_now()?;
                            self.emit(Instruction::FieldSet {
                                object: result,
                                index: 1,
                                value: handle,
                            });
                        }
                        return Ok(result);
                    }
                }
                if let Expression::Member { object, member, .. } = callee.as_ref() {
                    if self.is_stdin_read_line(object, member) {
                        if !arguments.is_empty() {
                            return Err(error("stdin.readLine takes no arguments"));
                        }
                        let result = self.value(CirType::String);
                        self.emit(Instruction::StdCall {
                            result: Some(result),
                            symbol: "candle_rt_stdin_read_line".into(),
                            arguments: Vec::new(),
                            list_type_id: 0,
                        });
                        self.propagate_pending_exception_now()?;
                        return Ok(result);
                    }
                    if let Expression::Name(class_name) = object.as_ref() {
                        if let Some(class) = self.classes.get(&class_name.text) {
                            if class.name.starts_with("Array__") {
                                if let Some(result) = self.lower_array_builtin(
                                    class, None, &member.text, arguments,
                                )? {
                                    return Ok(result);
                                }
                            }
                            let hidden = format!("{}__{}", class.name, member.text);
                            if let Some(signature) = self.signatures.get(&hidden).cloned() {
                                if signature.parameters.len() == arguments.len() {
                                    let values = arguments
                                        .iter()
                                        .zip(&signature.parameters)
                                        .map(|(argument, ty)| {
                                            self.lower_expression_as(argument, *ty)
                                        })
                                        .collect::<Result<Vec<_>, _>>()?;
                                    let result = if signature.return_type == CirType::Void {
                                        None
                                    } else {
                                        Some(self.value(signature.return_type))
                                    };
                                    self.emit(Instruction::Call {
                                        result,
                                        function: hidden,
                                        arguments: values,
                                    });
                                    self.propagate_pending_exception_now()?;
                                    return result
                                        .ok_or_else(|| error("void expression used as a value"));
                                }
                            }
                        }
                    }
                    if matches!(object.as_ref(), Expression::Name(name) if name.text == "super") {
                        let current = self
                            .current_class
                            .as_ref()
                            .ok_or_else(|| error("super outside method"))?;
                        let parent = self
                            .classes
                            .get(current)
                            .and_then(|class| class.parent.as_ref())
                            .ok_or_else(|| error("class has no superclass"))?;
                        let parent_layout = &self.classes[parent];
                        let hidden = parent_layout
                            .methods
                            .get(&member.text)
                            .cloned()
                            .ok_or_else(|| {
                                error(format!("unknown super method `{}`", member.text))
                            })?;
                        let signature = self
                            .signatures
                            .get(&hidden)
                            .cloned()
                            .ok_or_else(|| error("super method signature missing"))?;
                        let mut values = vec![self.lower_expression(object)?];
                        for (argument, ty) in
                            arguments.iter().zip(signature.parameters.iter().skip(1))
                        {
                            values.push(self.lower_expression_as(argument, *ty)?);
                        }
                        let result = if signature.return_type == CirType::Void {
                            None
                        } else {
                            Some(self.value(signature.return_type))
                        };
                        self.emit(Instruction::Call {
                            result,
                            function: hidden,
                            arguments: values,
                        });
                        self.propagate_pending_exception_now()?;
                        return result.ok_or_else(|| error("void expression used as a value"));
                    }
                    let receiver_type = self.expression_type(object)?;
                    if receiver_type == CirType::String {
                        let receiver = self.lower_expression(object)?;
                        return match member.text.as_str() {
                            "codePointAt" if arguments.len() == 1 => {
                                let index =
                                    self.lower_expression_as(&arguments[0], CirType::Int)?;
                                let result = self.value(CirType::Char);
                                self.emit(Instruction::StringCodePointAt {
                                    result,
                                    object: receiver,
                                    index,
                                });
                                self.propagate_pending_exception_now()?;
                                Ok(result)
                            }
                            "substring" if arguments.len() == 2 => {
                                let start =
                                    self.lower_expression_as(&arguments[0], CirType::Int)?;
                                let end = self.lower_expression_as(&arguments[1], CirType::Int)?;
                                let result = self.value(CirType::String);
                                self.emit(Instruction::StringSubstring {
                                    result,
                                    object: receiver,
                                    start,
                                    end,
                                });
                                self.propagate_pending_exception_now()?;
                                Ok(result)
                            }
                            "contains" if arguments.len() == 1 => {
                                let needle =
                                    self.lower_expression_as(&arguments[0], CirType::String)?;
                                let result = self.value(CirType::Bool);
                                self.emit(Instruction::StringContains {
                                    result,
                                    object: receiver,
                                    needle,
                                });
                                Ok(result)
                            }
                            "startsWith" if arguments.len() == 1 => {
                                let prefix =
                                    self.lower_expression_as(&arguments[0], CirType::String)?;
                                let result = self.value(CirType::Bool);
                                self.emit(Instruction::StringStartsWith {
                                    result,
                                    object: receiver,
                                    prefix,
                                });
                                Ok(result)
                            }
                            "endsWith" if arguments.len() == 1 => {
                                let suffix =
                                    self.lower_expression_as(&arguments[0], CirType::String)?;
                                let result = self.value(CirType::Bool);
                                self.emit(Instruction::StringEndsWith {
                                    result,
                                    object: receiver,
                                    suffix,
                                });
                                Ok(result)
                            }
                            "iterator" if arguments.is_empty() => {
                                let iterator = self
                                    .classes
                                    .get("Iterator__char")
                                    .ok_or_else(|| error("missing Iterator__char"))?;
                                let result = self.value(CirType::Object(iterator.id));
                                self.emit(Instruction::StringIteratorNew {
                                    result,
                                    type_id: iterator.id,
                                    string: receiver,
                                });
                                Ok(result)
                            }
                            _ => {
                                let function = self
                                    .extension_method(receiver_type, &member.text)
                                    .ok_or_else(|| {
                                        error(format!("unknown String method `{}`", member.text))
                                    })?;
                                self.lower_extension_call(
                                    object,
                                    receiver_type,
                                    function,
                                    arguments,
                                )
                            }
                        };
                    }
                    // AtomicInt method calls
                    if let CirType::Object(id) = receiver_type {
                        if self
                            .classes
                            .values()
                            .any(|class| class.id == id && class.name == "AtomicInt")
                        {
                            let object_val = self.lower_expression(object)?;
                            return match member.text.as_str() {
                                "load" => {
                                    let result = self.value(CirType::Int);
                                    self.emit(Instruction::AtomicIntLoad {
                                        result,
                                        object: object_val,
                                    });
                                    Ok(result)
                                }
                                "fetchAdd" => {
                                    let delta =
                                        self.lower_expression_as(&arguments[0], CirType::Int)?;
                                    let result = self.value(CirType::Int);
                                    self.emit(Instruction::AtomicIntAdd {
                                        result,
                                        object: object_val,
                                        delta,
                                    });
                                    Ok(result)
                                }
                                "compareAndSwap" => {
                                    let expected =
                                        self.lower_expression_as(&arguments[0], CirType::Int)?;
                                    let desired =
                                        self.lower_expression_as(&arguments[1], CirType::Int)?;
                                    let result = self.value(CirType::Bool);
                                    self.emit(Instruction::AtomicIntCompareAndSwap {
                                        result,
                                        object: object_val,
                                        expected,
                                        desired,
                                    });
                                    Ok(result)
                                }
                                _ => Err(error(format!(
                                    "unknown AtomicInt method `{}`",
                                    member.text
                                ))),
                            };
                        }
                    }
                    let CirType::Object(class_id) = receiver_type else {
                        if let Some(function) = self
                            .extension_method(receiver_type, &member.text)
                        {
                            return self.lower_extension_call(
                                object,
                                receiver_type,
                                function,
                                arguments,
                            );
                        }
                        return Err(error("method call requires an object"));
                    };
                    let class = self
                        .classes
                        .values()
                        .find(|class| class.id == class_id)
                        .ok_or_else(|| error("method class layout missing"))?;
                    if class.name == "File"
                        && matches!(
                            member.text.as_str(),
                            "read" | "readLine" | "readLines" | "readBytes" | "tell" | "seek"
                        )
                    {
                        let file = self.lower_expression(object)?;
                        let handle = self.value(CirType::Ptr);
                        self.emit(Instruction::FieldGet {
                            result: handle,
                            object: file,
                            index: 1,
                        });
                        match member.text.as_str() {
                            "read" => {
                                let result = self.value(CirType::String);
                                self.emit(Instruction::FileHandleRead { result, handle });
                                self.propagate_pending_exception_now()?;
                                return Ok(result);
                            }
                            "readLine" => {
                                let result = self.value(CirType::String);
                                self.emit(Instruction::FileHandleReadLine { result, handle });
                                self.propagate_pending_exception_now()?;
                                return Ok(result);
                            }
                            "readLines" => {
                                let list = self
                                    .classes
                                    .get("List__String")
                                    .ok_or_else(|| error("missing specialized `List__String`"))?;
                                let result = self.value(CirType::Object(list.id));
                                self.emit(Instruction::FileHandleReadLines {
                                    result,
                                    handle,
                                    list_type_id: list.id,
                                });
                                self.propagate_pending_exception_now()?;
                                return Ok(result);
                            }
                            "readBytes" => {
                                let count =
                                    self.lower_expression_as(&arguments[0], CirType::Int)?;
                                let list = self
                                    .classes
                                    .get("List__int")
                                    .ok_or_else(|| error("missing specialized `List__int`"))?;
                                let result = self.value(CirType::Object(list.id));
                                self.emit(Instruction::FileHandleReadBytes {
                                    result,
                                    handle,
                                    count,
                                    list_type_id: list.id,
                                });
                                self.propagate_pending_exception_now()?;
                                return Ok(result);
                            }
                            "tell" => {
                                let result = self.value(CirType::Int);
                                self.emit(Instruction::FileHandleTell { result, handle });
                                self.propagate_pending_exception_now()?;
                                return Ok(result);
                            }
                            "seek" => {
                                let offset =
                                    self.lower_expression_as(&arguments[0], CirType::Int)?;
                                let origin =
                                    self.lower_expression_as(&arguments[1], CirType::Int)?;
                                let result = self.value(CirType::Int);
                                self.emit(Instruction::FileHandleSeek {
                                    result,
                                    handle,
                                    offset,
                                    origin,
                                });
                                self.propagate_pending_exception_now()?;
                                return Ok(result);
                            }
                            _ => unreachable!(),
                        }
                    }
                    if class.name == "File" && member.text == "readText" && arguments.is_empty() {
                        let file = self.lower_expression(object)?;
                        let path = self.value(CirType::String);
                        self.emit(Instruction::FieldGet {
                            result: path,
                            object: file,
                            index: 0,
                        });
                        let result = self.value(CirType::String);
                        self.emit(Instruction::FileReadText { result, path });
                        self.propagate_pending_exception_now()?;
                        return Ok(result);
                    }
                    if class.name.starts_with("List__") {
                        let list_object = self.lower_expression(object)?;
                        let element_ty = class
                            .element_type
                            .ok_or_else(|| error("List element type missing"))?;
                        return match member.text.as_str() {
                            "iterator" if arguments.is_empty() => {
                                let iterator_name = class.name.replacen("List__", "Iterator__", 1);
                                let iterator = self
                                    .classes
                                    .get(&iterator_name)
                                    .ok_or_else(|| error(format!("missing `{iterator_name}`")))?;
                                let result = self.value(CirType::Object(iterator.id));
                                self.emit(Instruction::ListIteratorNew {
                                    result,
                                    type_id: iterator.id,
                                    list: list_object,
                                });
                                Ok(result)
                            }
                            "add" if arguments.len() == 1 => {
                                let value = self.lower_expression_as(&arguments[0], element_ty)?;
                                self.emit(Instruction::ListAdd {
                                    object: list_object,
                                    value,
                                });
                                Err(error("void expression used as a value"))
                            }
                            "remove" if arguments.len() == 1 => {
                                let value = self.lower_expression_as(&arguments[0], element_ty)?;
                                let result = self.value(CirType::Bool);
                                self.emit(Instruction::ListRemove {
                                    result,
                                    object: list_object,
                                    value,
                                });
                                Ok(result)
                            }
                            "contains" if arguments.len() == 1 => {
                                let value = self.lower_expression_as(&arguments[0], element_ty)?;
                                let result = self.value(CirType::Bool);
                                self.emit(Instruction::ListContains {
                                    result,
                                    object: list_object,
                                    value,
                                });
                                Ok(result)
                            }
                            _ => {
                                // Fall back to `reflect List<T> { ... }` methods.
                                // Monomorphization rewrote the extension target to
                                // the concrete class name (`List__int`), so it is
                                // found by the receiver's own object type id.
                                if let Some(function) =
                                    self.extension_method(receiver_type, &member.text)
                                {
                                    return self.lower_extension_call(
                                        object,
                                        receiver_type,
                                        function,
                                        arguments,
                                    );
                                }
                                Err(error(format!(
                                    "unknown List method `{}` or invalid arguments",
                                    member.text
                                )))
                            }
                        };
                    }
                    if class.name.starts_with("Map__") {
                        let map = self.lower_expression(object)?;
                        let key_type = class
                            .key_type
                            .ok_or_else(|| error("Map key type missing"))?;
                        if arguments.len() != 1 {
                            return Err(error("Map operation requires one key"));
                        }
                        let key = self.lower_expression_as(&arguments[0], key_type)?;
                        let result = self.value(CirType::Bool);
                        match member.text.as_str() {
                            "containsKey" => self.emit(Instruction::MapContainsKey {
                                result,
                                object: map,
                                key,
                            }),
                            "remove" => self.emit(Instruction::MapRemove {
                                result,
                                object: map,
                                key,
                            }),
                            _ => {
                                return Err(error(format!("unknown Map method `{}`", member.text)));
                            }
                        }
                        return Ok(result);
                    }
                    if class.name.starts_with("Set__") {
                        let set_object = self.lower_expression(object)?;
                        let element_ty = class
                            .element_type
                            .ok_or_else(|| error("Set element type missing"))?;
                        if member.text == "iterator" && arguments.is_empty() {
                            let list_name = class.name.replacen("Set__", "List__", 1);
                            let iterator_name = class.name.replacen("Set__", "Iterator__", 1);
                            let list = self
                                .classes
                                .get(&list_name)
                                .ok_or_else(|| error(format!("missing `{list_name}`")))?;
                            let iterator = self
                                .classes
                                .get(&iterator_name)
                                .ok_or_else(|| error(format!("missing `{iterator_name}`")))?;
                            let snapshot = self.value(CirType::Object(list.id));
                            self.emit(Instruction::SetToList {
                                result: snapshot,
                                type_id: list.id,
                                object: set_object,
                            });
                            let result = self.value(CirType::Object(iterator.id));
                            self.emit(Instruction::ListIteratorNew {
                                result,
                                type_id: iterator.id,
                                list: snapshot,
                            });
                            return Ok(result);
                        }
                        if arguments.len() != 1 {
                            return Err(error("Set operation requires one argument"));
                        }
                        let value = self.lower_expression_as(&arguments[0], element_ty)?;
                        let result = self.value(CirType::Bool);
                        match member.text.as_str() {
                            "add" => self.emit(Instruction::SetAdd {
                                result,
                                object: set_object,
                                value,
                            }),
                            "contains" => self.emit(Instruction::SetContains {
                                result,
                                object: set_object,
                                value,
                            }),
                            "remove" => self.emit(Instruction::SetRemove {
                                result,
                                object: set_object,
                                value,
                            }),
                            _ => {
                                return Err(error(format!("unknown Set method `{}`", member.text)));
                            }
                        }
                        return Ok(result);
                    }
                    if class.name.starts_with("Array__") {
                        if let Some(result) = self.lower_array_builtin(
                            class, Some(object), &member.text, arguments,
                        )? {
                            return Ok(result);
                        }
                    }
                    if class.name.starts_with("Iterator__") {
                        let iterator = self.lower_expression(object)?;
                        return match member.text.as_str() {
                            "moveNext" if arguments.is_empty() => {
                                let result = self.value(CirType::Bool);
                                if class.element_type == Some(CirType::Char) {
                                    self.emit(Instruction::StringIteratorMoveNext {
                                        result,
                                        iterator,
                                    });
                                } else {
                                    self.emit(Instruction::ListIteratorMoveNext {
                                        result,
                                        iterator,
                                    });
                                }
                                Ok(result)
                            }
                            _ => Err(error(format!("unknown Iterator method `{}`", member.text))),
                        };
                    }
                    // Search for method in class hierarchy
                    let mut current_class_name = Some(class.name.as_str());
                    let mut hidden = None;

                    while let Some(name) = current_class_name {
                        if let Some(current_class) = self.classes.get(name) {
                            if let Some(method) = current_class.methods.get(&member.text) {
                                hidden = Some(method.clone());
                                break;
                            }
                            current_class_name = current_class.parent.as_deref();
                        } else {
                            break;
                        }
                    }

                    let Some(hidden) = hidden else {
                        if let Some(function) = self
                            .extension_method(receiver_type, &member.text)
                        {
                            return self.lower_extension_call(
                                object,
                                receiver_type,
                                function,
                                arguments,
                            );
                        }
                        // 字段里存着函数值：`this.cb();` / `c.cb();`。
                        // 这种调用按「读字段 → 间接调用」lower，不要求存在同名方法。
                        if let Some((field_index, field_ty)) =
                            self.class_field(receiver_type, &member.text)
                        {
                            if field_ty == CirType::Function {
                                let function_types = self
                                    .class_field_function_types(receiver_type, &member.text)
                                    .ok_or_else(|| {
                                        error("function value signature requires an explicit Function type")
                                    })?;
                                if function_types.is_empty() {
                                    return Err(error("Function type requires return type"));
                                }
                                let return_type =
                                    lower_type_with_classes(&function_types[0], self.class_ids)?;
                                let parameter_types = function_types[1..]
                                    .iter()
                                    .map(|t| lower_type_with_classes(t, self.class_ids))
                                    .collect::<Result<Vec<_>, _>>()?;
                                let object_value = self.lower_expression(object)?;
                                let field_value = self.value(CirType::Function);
                                self.emit(Instruction::FieldGet {
                                    result: field_value,
                                    object: object_value,
                                    index: field_index,
                                });
                                let values = arguments
                                    .iter()
                                    .zip(&parameter_types)
                                    .map(|(a, t)| self.lower_expression_as(a, *t))
                                    .collect::<Result<Vec<_>, _>>()?;
                                let result = if return_type == CirType::Void {
                                    None
                                } else {
                                    Some(self.value(return_type))
                                };
                                // 间接调用 ABI 以环境 ptr 为首参：字段里存的
                                // closure 是闭包值（无捕获时 env 为 null）。
                                let mut parameter_types = parameter_types;
                                parameter_types.insert(0, CirType::Ptr);
                                self.emit(Instruction::CallIndirect {
                                    result,
                                    callee: field_value,
                                    return_type,
                                    parameter_types,
                                    arguments: values,
                                });
                                self.propagate_pending_exception_now()?;
                                return result.ok_or_else(|| {
                                    error("void expression used as a value")
                                });
                            }
                        }
                        return Err(error(format!("unknown method `{}`", member.text)));
                    };
                    let signature = self
                        .signatures
                        .get(&hidden)
                        .cloned()
                        .ok_or_else(|| error("method signature missing"))?;
                    let mut values = vec![self.lower_expression(object)?];
                    for (argument, ty) in arguments.iter().zip(signature.parameters.iter().skip(1))
                    {
                        values.push(self.lower_expression_as(argument, *ty)?);
                    }
                    let result = if signature.return_type == CirType::Void {
                        None
                    } else {
                        Some(self.value(signature.return_type))
                    };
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
                        if !derives {
                            let mut stack = candidate.interfaces.clone();
                            while let Some(interface) = stack.pop() {
                                if interface == class.name {
                                    derives = true;
                                    break;
                                }
                                if let Some(layout) = self.classes.get(&interface) {
                                    stack.extend(layout.interfaces.clone());
                                }
                            }
                        }
                        if derives {
                            // 运行期类型是本派生类但**没有自己覆写**该方法时，仍然要能派到
                            // 最近祖先的实现 —— 所以沿父链找。
                            // 只登记「自己定义了该方法」的类会让 select 链里缺这一项，
                            // 运行期 type id 不匹配任何一项时被 select 链落到最后一个候选，
                            // 调到错误的实现（parallel_gc_stress 一度就是这样崩的）。
                            let mut lookup = Some(candidate.name.as_str());
                            while let Some(name) = lookup {
                                let Some(layout) = self.classes.get(name) else {
                                    break;
                                };
                                if let Some(target) = layout.methods.get(&member.text) {
                                    candidates.push((candidate.id, target.clone()));
                                    break;
                                }
                                lookup = layout.parent.as_deref();
                            }
                        }
                    }
                    candidates.sort_by_key(|value| value.0);
                    if std::env::var_os("CANDLE_TRACE_VCALL").is_some() {
                        eprintln!(
                            "vcall `{}` candidates={:?} signature={:?}",
                            member.text,
                            candidates.iter().map(|c| c.0).collect::<Vec<_>>(),
                            signature.return_type
                        );
                    }
                    self.emit(Instruction::VirtualCall {
                        result,
                        object: values[0],
                        candidates,
                        return_type: signature.return_type,
                        parameter_types: signature.parameters.clone(),
                        arguments: values,
                    });
                    self.propagate_pending_exception_now()?;
                    return result.ok_or_else(|| error("void expression used as a value"));
                }
                if let Expression::ClosureSelf { ty, .. } = callee.as_ref() {
                    let function_types = &ty.arguments;
                    if function_types.is_empty() {
                        return Err(error("Function type requires return type"));
                    }
                    let return_type = lower_type_with_classes(&function_types[0], self.class_ids)?;
                    let mut parameter_types = function_types[1..]
                        .iter()
                        .map(|ty| lower_type_with_classes(ty, self.class_ids))
                        .collect::<Result<Vec<_>, _>>()?;
                    // 同上：补上间接调用的 env 首参。
                    parameter_types.insert(0, CirType::Ptr);
                    let callee_value = self.lower_expression(callee)?;
                    let values = arguments
                        .iter()
                        .zip(parameter_types.iter().skip(1))
                        .map(|(argument, ty)| self.lower_expression_as(argument, *ty))
                        .collect::<Result<Vec<_>, _>>()?;
                    let result = if return_type == CirType::Void {
                        None
                    } else {
                        Some(self.value(return_type))
                    };
                    self.emit(Instruction::CallIndirect {
                        result,
                        callee: callee_value,
                        return_type,
                        parameter_types,
                        arguments: values,
                    });
                    self.propagate_pending_exception_now()?;
                    return result.ok_or_else(|| error("void expression used as a value"));
                }
                if let CirType::Object(class_id) = self.expression_type(callee)? {
                    let class = self
                        .classes
                        .values()
                        .find(|class| class.id == class_id)
                        .ok_or_else(|| error("callable class layout missing"))?;
                    let hidden = class.methods.get("call").cloned().ok_or_else(|| {
                        error(format!("object of type `{}` is not callable", class.name))
                    })?;
                    let signature = self
                        .signatures
                        .get(&hidden)
                        .cloned()
                        .ok_or_else(|| error("call method signature missing"))?;
                    let object = self.lower_expression(callee)?;
                    let mut values = vec![object];
                    for (argument, ty) in arguments.iter().zip(signature.parameters.iter().skip(1))
                    {
                        values.push(self.lower_expression_as(argument, *ty)?);
                    }
                    let result = if signature.return_type == CirType::Void {
                        None
                    } else {
                        Some(self.value(signature.return_type))
                    };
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
                            // 同 method 的候选表：派生类没自己覆写 `call` 时，
                            // 也要沿父链找到最近的实现（否则运行期 type id 不匹配）。
                            let mut lookup = Some(candidate.name.as_str());
                            while let Some(name) = lookup {
                                let Some(layout) = self.classes.get(name) else {
                                    break;
                                };
                                if let Some(target) = layout.methods.get("call") {
                                    candidates.push((candidate.id, target.clone()));
                                    break;
                                }
                                lookup = layout.parent.as_deref();
                            }
                        }
                    }
                    candidates.sort_by_key(|value| value.0);
                    self.emit(Instruction::VirtualCall {
                        result,
                        object,
                        candidates,
                        return_type: signature.return_type,
                        parameter_types: signature.parameters.clone(),
                        arguments: values,
                    });
                    self.propagate_pending_exception_now()?;
                    return result.ok_or_else(|| error("void expression used as a value"));
                }
                let Expression::Name(name) = callee.as_ref() else {
                    return Err(error("CIR call target is not callable"));
                };
                if let Ok(local) = self.lookup(&name.text) {
                    if let CirType::Object(class_id) = self.local_type(local)? {
                        let class = self
                            .classes
                            .values()
                            .find(|class| class.id == class_id)
                            .ok_or_else(|| error("callable local class layout missing"))?;
                        let hidden = class.methods.get("call").cloned().ok_or_else(|| {
                            error(format!("object of type `{}` is not callable", class.name))
                        })?;
                        let signature = self
                            .signatures
                            .get(&hidden)
                            .cloned()
                            .ok_or_else(|| error("call method signature missing"))?;
                        let object = self.lower_expression(callee)?;
                        let mut values = vec![object];
                        for (argument, ty) in
                            arguments.iter().zip(signature.parameters.iter().skip(1))
                        {
                            values.push(self.lower_expression_as(argument, *ty)?);
                        }
                        let result = if signature.return_type == CirType::Void {
                            None
                        } else {
                            Some(self.value(signature.return_type))
                        };
                        let mut candidates = Vec::new();
                        for candidate in self.classes.values() {
                            let mut current = Some(candidate.name.as_str());
                            let mut derives = false;
                            while let Some(current_name) = current {
                                if current_name == class.name {
                                    derives = true;
                                    break;
                                }
                                current = self
                                    .classes
                                    .get(current_name)
                                    .and_then(|value| value.parent.as_deref());
                            }
                            if derives {
                                // 同上：派生类没有自己的 `call` 时沿父链找。
                                let mut lookup = Some(candidate.name.as_str());
                                while let Some(name) = lookup {
                                    let Some(layout) = self.classes.get(name) else {
                                        break;
                                    };
                                    if let Some(target) = layout.methods.get("call") {
                                        candidates.push((candidate.id, target.clone()));
                                        break;
                                    }
                                    lookup = layout.parent.as_deref();
                                }
                            }
                        }
                        candidates.sort_by_key(|value| value.0);
                        self.emit(Instruction::VirtualCall {
                            result,
                            object,
                            candidates,
                            return_type: signature.return_type,
                            parameter_types: signature.parameters.clone(),
                            arguments: values,
                        });
                        self.propagate_pending_exception_now()?;
                        return result.ok_or_else(|| error("void expression used as a value"));
                    }
                    if self.local_type(local)? == CirType::Function {
                        let inferred = self.function_value_signatures.get(&name.text).cloned();
                        let (return_type, parameter_types) = if let Some(signature) = inferred {
                            (signature.return_type, signature.parameters)
                        } else {
                            let TypeRef {
                                arguments: function_types,
                                ..
                            } = self
                                .source
                                .parameters
                                .iter()
                                .find(|p| p.name.text == name.text)
                                .map(|p| &p.ty)
                                .or_else(|| self.function_value_types.get(&name.text))
                                .ok_or_else(|| {
                                    error("function value signature requires an explicit Function type")
                                })?;
                            if function_types.is_empty() {
                                return Err(error("Function type requires return type"));
                            }
                            let mut parameter_types = function_types[1..]
                                .iter()
                                .map(|t| lower_type_with_classes(t, self.class_ids))
                                .collect::<Result<Vec<_>, _>>()?;
                            // 间接调用的 ABI 统一带 env 首参（见 CallIndirect 的 codegen）。
                            // 签名字符串来源的 parameter_types 已含 env；这个
                            // （函数类型 TypeRef）来源的不含，补上以免参数错位。
                            parameter_types.insert(0, CirType::Ptr);
                            (
                                lower_type_with_classes(&function_types[0], self.class_ids)?,
                                parameter_types,
                            )
                        };
                        // 统一 ABI：间接调用的 parameter_types 首项永远是 env 的 Ptr。
                        // 函数签名来源的（`alias f = bump`）没有 env，要补上；
                        // lambda 来源的（签名里带 __closure）已经有了。
                        let mut parameter_types = parameter_types;
                        if parameter_types.first() != Some(&CirType::Ptr) {
                            parameter_types.insert(0, CirType::Ptr);
                        }
                        let callee_value = self.lower_expression(callee)?;
                        let values = arguments
                            .iter()
                            .zip(parameter_types.iter().skip(1))
                            .map(|(a, t)| self.lower_expression_as(a, *t))
                            .collect::<Result<Vec<_>, _>>()?;
                        let result = if return_type == CirType::Void {
                            None
                        } else {
                            Some(self.value(return_type))
                        };
                        self.emit(Instruction::CallIndirect {
                            result,
                            callee: callee_value,
                            return_type,
                            parameter_types,
                            arguments: values,
                        });
                        self.propagate_pending_exception_now()?;
                        return result.ok_or_else(|| error("void expression used as a value"));
                    }
                }
                // ---- standard library primitives (candle-stdlib) ----
                // They are lowered before the generic path: the table knows the
                // runtime symbol and whether a specialized list id is needed.
                if let Some(entry) = candle_stdlib::primitives::primitive(&name.text) {
                    let signature = self
                        .signatures
                        .get(&name.text)
                        .cloned()
                        .ok_or_else(|| error(format!("unknown function `{}`", name.text)))?;
                    let values = arguments
                        .iter()
                        .zip(&signature.parameters)
                        .map(|(argument, ty)| self.lower_expression_as(argument, *ty))
                        .collect::<Result<Vec<_>, _>>()?;
                    let list_type_id = match entry.ret {
                        candle_stdlib::primitives::Ret::StringList => self
                            .classes
                            .get("List__String")
                            .map(|class| class.id)
                            .ok_or_else(|| error("missing specialized `List__String`"))?,
                        candle_stdlib::primitives::Ret::IntList => self
                            .classes
                            .get("List__int")
                            .map(|class| class.id)
                            .unwrap_or(0),
                        candle_stdlib::primitives::Ret::DoubleList => self
                            .classes
                            .get("List__double")
                            .map(|class| class.id)
                            .unwrap_or(0),
                        _ => 0,
                    };
                    let result = if signature.return_type == CirType::Void {
                        None
                    } else {
                        Some(self.value(signature.return_type))
                    };
                    self.emit(Instruction::StdCall {
                        result,
                        symbol: entry.symbol.to_string(),
                        arguments: values,
                        list_type_id,
                    });
                    self.propagate_pending_exception_now()?;
                    return result.ok_or_else(|| error("void expression used as a value"));
                }
                let signature = self
                    .signatures
                    .get(&name.text)
                    .cloned()
                    .ok_or_else(|| error(format!("unknown function `{}`", name.text)))?;
                let values = arguments
                    .iter()
                    .zip(&signature.parameters)
                    .map(|(argument, ty)| self.lower_expression_as(argument, *ty))
                    .collect::<Result<Vec<_>, _>>()?;
                let result = if signature.return_type == CirType::Void {
                    None
                } else {
                    Some(self.value(signature.return_type))
                };
                self.emit(Instruction::Call {
                    result,
                    function: name.text.clone(),
                    arguments: values,
                });
                // A callee may leave an exception in `pending_exception` without an
                // enclosing `try`; that must escape this frame, not be ignored.
                self.propagate_pending_exception_now()?;
                result.ok_or_else(|| error("void expression used as a value"))
            }
            Expression::Postfix {
                operand,
                operator: PostfixOperator::NullAssert,
                ..
            } => {
                let value = self.lower_expression(operand)?;
                let ty = self.value_type(value)?;
                if is_reference_type(ty) {
                    let result = self.value(ty);
                    self.emit(Instruction::NullAssert {
                        result,
                        operand: value,
                    });
                    self.propagate_pending_exception_now()?;
                    if matches!(ty, CirType::Nullable(_)) {
                        self.unbox_scalar(result, ty.non_nullable())
                    } else {
                        Ok(result)
                    }
                } else {
                    Ok(value)
                }
            }
            Expression::Postfix {
                operand, operator, ..
            } => self.lower_mutation(
                operand,
                matches!(operator, PostfixOperator::Increment),
                true,
            ),
            _ => unreachable!("expression routed to wrong lowering group"),
        }
    }
}
