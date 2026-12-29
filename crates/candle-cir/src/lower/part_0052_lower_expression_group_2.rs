impl<'a> FunctionBuilder<'a> {
    fn lower_list_items(
        &mut self, elements: &[Expression], type_id: u32, element_ty: CirType,
    ) -> Result<ValueId, LowerError> {
        let result = self.value(CirType::Object(type_id));
        self.emit(Instruction::ListNew {
            result,
            type_id,
            elements_are_references: is_gc_reference(element_ty),
        });
        for element in elements {
            let value = self.lower_expression_as(element, element_ty)?;
            self.emit(Instruction::ListAdd {
                object: result,
                value,
            });
        }
        Ok(result)
    }

    fn lower_map_entries(
        &mut self, entries: &[(Expression, Expression)], type_id: u32,
        key_type: CirType, value_type: CirType,
    ) -> Result<ValueId, LowerError> {
        let result = self.value(CirType::Object(type_id));
        self.emit(Instruction::MapNew {
            result,
            type_id,
            keys_are_references: is_gc_reference(key_type),
            values_are_references: is_gc_reference(value_type),
        });
        for (key, value) in entries {
            let key = self.lower_expression_as(key, key_type)?;
            let value = self.lower_expression_as(value, value_type)?;
            self.emit(Instruction::MapSet {
                object: result,
                key,
                value,
            });
        }
        Ok(result)
    }

    fn lower_expression_group_2(&mut self, expression: &Expression) -> Result<ValueId, LowerError> {
        match expression {

            Expression::Integer { value, .. } => {
                let result = self.value(CirType::Int);
                self.emit(Instruction::ConstInt {
                    result,
                    value: *value,
                });
                Ok(result)
            }
            Expression::Float { value, .. } => {
                let result = self.value(CirType::Double);
                self.emit(Instruction::ConstDouble {
                    result,
                    value: *value,
                });
                Ok(result)
            }
            Expression::Bool { value, .. } => {
                let result = self.value(CirType::Bool);
                self.emit(Instruction::ConstBool {
                    result,
                    value: *value,
                });
                Ok(result)
            }
            Expression::Character { value, .. } => {
                let result = self.value(CirType::Char);
                self.emit(Instruction::ConstChar {
                    result,
                    value: *value,
                });
                Ok(result)
            }
            Expression::FormattedString { parts, .. } => {
                let mut result = None;
                for part in parts {
                    let value = match part {
                        FormattedStringPart::Text(text) => {
                            let value = self.value(CirType::String);
                            self.emit(Instruction::ConstString {
                                result: value,
                                value: text.clone(),
                            });
                            value
                        }
                        FormattedStringPart::Expression(expression) => {
                            let value = self.lower_expression(expression)?;
                            let ty = self.value_type(value)?;
                            if ty == CirType::String {
                                value
                            } else {
                                // 非 String 插值：int/double/bool/char 走 runtime 转换。
                                // 解释器早就支持 `f"{n}"`，原生后端以前只能插 String，
                                // GTK 风格的调试输出（坐标、计数）根本用不了。
                                let runtime = match ty {
                                    CirType::Int => Some("candle_rt_int_to_string"),
                                    CirType::Double => Some("candle_rt_double_to_string"),
                                    CirType::Bool => Some("candle_rt_bool_to_string"),
                                    CirType::Char => Some("candle_rt_char_to_string"),
                                    _ => None,
                                };
                                match runtime {
                                    Some(function) => {
                                        let converted = self.value(CirType::String);
                                        self.emit(Instruction::Call {
                                            result: Some(converted),
                                            function: function.into(),
                                            arguments: vec![value],
                                        });
                                        converted
                                    }
                                    None => {
                                        return Err(error(
                                            "formatted string interpolation only supports int/double/bool/char/String",
                                        ))
                                    }
                                }
                            }
                        }
                    };
                    result = Some(match result {
                        None => value,
                        Some(left) => {
                            let combined = self.value(CirType::String);
                            self.emit(Instruction::StringConcat {
                                result: combined,
                                left,
                                right: value,
                            });
                            combined
                        }
                    });
                }
                if let Some(result) = result {
                    Ok(result)
                } else {
                    let result = self.value(CirType::String);
                    self.emit(Instruction::ConstString {
                        result,
                        value: String::new(),
                    });
                    Ok(result)
                }
            }
            Expression::String { value, .. } => {
                let result = self.value(CirType::String);
                self.emit(Instruction::ConstString {
                    result,
                    value: value.clone(),
                });
                Ok(result)
            }
            Expression::Null { .. } => {
                let result = self.value(CirType::Ptr);
                self.emit(Instruction::ConstNull { result });
                Ok(result)
            }
            Expression::ListLiteral { elements, .. } => {
                let element_ty = self.list_literal_element_type(elements)?;
                let class_name = format!("List__{}", cir_type_mangle(element_ty, self.classes));
                let class = self
                    .classes
                    .get(&class_name)
                    .ok_or_else(|| error(format!("missing specialized `{class_name}`")))?
                    .clone();
                self.lower_list_items(elements, class.id, element_ty)
            }
            Expression::MapLiteral {
                entries,
                key_type,
                value_type,
                ..
            } => {
                let (key_type, value_type) =
                    self.map_literal_types(entries, key_type.as_ref(), value_type.as_ref())?;
                let name = format!(
                    "Map__{}__{}",
                    cir_type_mangle(key_type, self.classes),
                    cir_type_mangle(value_type, self.classes)
                );
                let class = self
                    .classes
                    .get(&name)
                    .ok_or_else(|| error(format!("missing specialized `{name}`")))?
                    .clone();
                self.lower_map_entries(entries, class.id, key_type, value_type)
            }
            Expression::Member { object, member, .. } => {
                if matches!(self.expression_type(object).ok(), Some(CirType::Object(id)) if self.classes.values().any(|class| class.id == id && class.name == "HttpResponse"))
                {
                    let response = self.lower_expression(object)?;
                    if member.text == "statusCode" {
                        let result = self.value(CirType::Int);
                        self.emit(Instruction::HttpResponseStatus { result, response });
                        return Ok(result);
                    }
                    if member.text == "body" {
                        let result = self.value(CirType::String);
                        self.emit(Instruction::HttpResponseBody { result, response });
                        return Ok(result);
                    }
                }
                if let Expression::Name(class_name) = object.as_ref() {
                    let option_id = match (class_name.text.as_str(), member.text.as_str()) {
                        ("FileMode", "ReadOnly") | ("FileMode", "read") => Some(1),
                        ("FileMode", "WriteOnly") | ("FileMode", "write") => Some(2),
                        ("FileMode", "AppendOnly") | ("FileMode", "append") => Some(3),
                        ("FileMode", "CreateNew") => Some(4),
                        ("FileMode", "ReadWrite") => Some(5),
                        ("FileMode", "WriteRead") => Some(6),
                        ("FileMode", "AppendRead") => Some(7),
                        ("FileContentType", "text") => Some(1),
                        ("FileContentType", "binary") => Some(2),
                        ("Encoding", "utf8") => Some(1),
                        ("Encoding", "utf16Le") => Some(2),
                        ("Encoding", "utf16Be") => Some(3),
                        ("Encoding", "latin1") => Some(4),
                        ("Encoding", "ascii") => Some(5),
                        ("SeekOrigin", "start") => Some(1),
                        ("SeekOrigin", "current") => Some(2),
                        ("SeekOrigin", "end") => Some(3),
                        _ => None,
                    };
                    if let Some(value) = option_id {
                        let result = self.value(CirType::Int);
                        self.emit(Instruction::ConstInt { result, value });
                        return Ok(result);
                    }
                    if let Some(class) = self.classes.get(&class_name.text) {
                        if let Some((name, ty, is_getter)) =
                            class.static_fields.get(&member.text).cloned()
                        {
                            if is_getter {
                                let result = self.value(ty);
                                self.emit(Instruction::Call {
                                    result: Some(result),
                                    function: format!("{}__get__{}", class.name, member.text),
                                    arguments: vec![],
                                });
                                self.propagate_pending_exception_now()?;
                                return Ok(result);
                            }
                            let result = self.value(ty);
                            self.emit(Instruction::StaticLoad { result, name });
                            return Ok(result);
                        }
                    }
                }
                let object_type = self.expression_type(object)?;
                if object_type == CirType::String {
                    let object_expression = object;
                    let object = self.lower_expression(object_expression)?;
                    return match member.text.as_str() {
                        "length" => {
                            let result = self.value(CirType::Int);
                            self.emit(Instruction::StringLength { result, object });
                            Ok(result)
                        }
                        "isEmpty" => {
                            let length = self.value(CirType::Int);
                            self.emit(Instruction::StringLength {
                                result: length,
                                object,
                            });
                            let zero = self.value(CirType::Int);
                            self.emit(Instruction::ConstInt {
                                result: zero,
                                value: 0,
                            });
                            let result = self.value(CirType::Bool);
                            self.emit(Instruction::Binary {
                                result,
                                operator: BinaryOperator::Equal,
                                left: length,
                                right: zero,
                            });
                            Ok(result)
                        }
                        _ => {
                            let function = self
                                .extension_getter(object_type, &member.text)
                                .map(|value| value.0.clone())
                                .ok_or_else(|| {
                                    error(format!("unknown String member `{}`", member.text))
                                })?;
                            self.lower_extension_call(object_expression, object_type, function, &[])
                        }
                    };
                }
                let CirType::Object(class_id) = object_type else {
                    if let Some(function) = self
                        .extension_getter(object_type, &member.text)
                        .map(|value| value.0.clone())
                    {
                        return self.lower_extension_call(object, object_type, function, &[]);
                    }
                    return Err(error("field access requires an object"));
                };
                if class_id == 2 {
                    let object = self.lower_expression(object)?;
                    let (ty, instruction) = match member.text.as_str() {
                        "id" => {
                            let result = self.value(CirType::Int);
                            (CirType::Int, Instruction::TypeId { result, object })
                        }
                        "name" => {
                            let result = self.value(CirType::String);
                            (CirType::String, Instruction::TypeName { result, object })
                        }
                        "parent" => {
                            let result = self.value(CirType::Object(2));
                            (
                                CirType::Object(2),
                                Instruction::TypeParent { result, object },
                            )
                        }
                        _ => return Err(error(format!("unknown Type member `{}`", member.text))),
                    };
                    let result = match &instruction {
                        Instruction::TypeId { result, .. }
                        | Instruction::TypeName { result, .. }
                        | Instruction::TypeParent { result, .. } => *result,
                        _ => unreachable!(),
                    };
                    let _ = ty;
                    self.emit(instruction);
                    return Ok(result);
                }
                let class = self
                    .classes
                    .values()
                    .find(|class| class.id == class_id)
                    .ok_or_else(|| error("object class layout is missing"))?;
                if class.name.starts_with("Iterator__") && member.text == "current" {
                    let element = class
                        .element_type
                        .ok_or_else(|| error("Iterator element type missing"))?;
                    let iterator = self.lower_expression(object)?;
                    let result = self.value(element);
                    if element == CirType::Char {
                        self.emit(Instruction::StringIteratorCurrent { result, iterator });
                    } else {
                        self.emit(Instruction::ListIteratorCurrent { result, iterator });
                    }
                    return Ok(result);
                }
                if class.name.starts_with("Map__") {
                    let map = self.lower_expression(object)?;
                    return match member.text.as_str() {
                        "length" => {
                            let result = self.value(CirType::Int);
                            self.emit(Instruction::MapLength {
                                result,
                                object: map,
                            });
                            Ok(result)
                        }
                        "isEmpty" => {
                            let length = self.value(CirType::Int);
                            self.emit(Instruction::MapLength {
                                result: length,
                                object: map,
                            });
                            let zero = self.value(CirType::Int);
                            self.emit(Instruction::ConstInt {
                                result: zero,
                                value: 0,
                            });
                            let result = self.value(CirType::Bool);
                            self.emit(Instruction::Binary {
                                result,
                                operator: BinaryOperator::Equal,
                                left: length,
                                right: zero,
                            });
                            Ok(result)
                        }
                        "keys" | "values" => {
                            let target = if member.text == "keys" {
                                class.key_type
                            } else {
                                class.value_type
                            }
                            .ok_or_else(|| error("Map view type missing"))?;
                            let list_name =
                                format!("List__{}", cir_type_mangle(target, self.classes));
                            let list = self
                                .classes
                                .get(&list_name)
                                .ok_or_else(|| error(format!("missing `{list_name}`")))?;
                            let result = self.value(CirType::Object(list.id));
                            if member.text == "keys" {
                                self.emit(Instruction::MapKeys {
                                    result,
                                    type_id: list.id,
                                    object: map,
                                });
                            } else {
                                self.emit(Instruction::MapValues {
                                    result,
                                    type_id: list.id,
                                    object: map,
                                });
                            }
                            Ok(result)
                        }
                        _ => Err(error(format!("unknown Map member `{}`", member.text))),
                    };
                }
                if class.name.starts_with("Set__") {
                    let set_object = self.lower_expression(object)?;
                    return match member.text.as_str() {
                        "length" => {
                            let result = self.value(CirType::Int);
                            self.emit(Instruction::SetLength {
                                result,
                                object: set_object,
                            });
                            Ok(result)
                        }
                        "isEmpty" => {
                            let length = self.value(CirType::Int);
                            self.emit(Instruction::SetLength {
                                result: length,
                                object: set_object,
                            });
                            let zero = self.value(CirType::Int);
                            self.emit(Instruction::ConstInt {
                                result: zero,
                                value: 0,
                            });
                            let result = self.value(CirType::Bool);
                            self.emit(Instruction::Binary {
                                result,
                                operator: BinaryOperator::Equal,
                                left: length,
                                right: zero,
                            });
                            Ok(result)
                        }
                        _ => Err(error(format!("unknown Set member `{}`", member.text))),
                    };
                }
                if class.name.starts_with("Array__") {
                    // `size` / `ndim` / `dtype` / `shape` live in the runtime
                    // payload, not in the object's field slots, so they cannot be
                    // a plain FieldGet (that returned 0 in the native backend).
                    let array_object = self.lower_expression(object)?;
                    let result = match member.text.as_str() {
                        "size" => {
                            let result = self.value(CirType::Int);
                            self.emit(Instruction::ArraySize {
                                result,
                                array: array_object,
                            });
                            result
                        }
                        "ndim" => {
                            let result = self.value(CirType::Int);
                            self.emit(Instruction::ArrayNdim {
                                result,
                                array: array_object,
                            });
                            result
                        }
                        "dtype" => {
                            let result = self.value(CirType::Int);
                            self.emit(Instruction::ArrayDtype {
                                result,
                                array: array_object,
                            });
                            result
                        }
                        "shape" => {
                            let list = self
                                .classes
                                .get("List__int")
                                .ok_or_else(|| error("missing `List__int`"))?;
                            let result = self.value(CirType::Object(list.id));
                            self.emit(Instruction::ArrayShape {
                                result,
                                array: array_object,
                                list_type_id: list.id,
                            });
                            result
                        }
                        _ => return Err(error(format!("unknown Array member `{}`", member.text))),
                    };
                    self.propagate_pending_exception_now()?;
                    return Ok(result);
                }
                if class.name.starts_with("List__") {
                    let list_object = self.lower_expression(object)?;
                    return match member.text.as_str() {
                        "length" => {
                            let result = self.value(CirType::Int);
                            self.emit(Instruction::ListLength {
                                result,
                                object: list_object,
                            });
                            Ok(result)
                        }
                        "isEmpty" => {
                            let length = self.value(CirType::Int);
                            self.emit(Instruction::ListLength {
                                result: length,
                                object: list_object,
                            });
                            let zero = self.value(CirType::Int);
                            self.emit(Instruction::ConstInt {
                                result: zero,
                                value: 0,
                            });
                            let result = self.value(CirType::Bool);
                            self.emit(Instruction::Binary {
                                result,
                                operator: BinaryOperator::Equal,
                                left: length,
                                right: zero,
                            });
                            Ok(result)
                        }
                        _ => {
                            // `reflect List<T> { ... getter }` fields.
                            let receiver_type = CirType::Object(class_id);
                            if let Some((function, _)) =
                                self.extension_getter(receiver_type, &member.text)
                            {
                                return self.lower_extension_call(
                                    object,
                                    receiver_type,
                                    function,
                                    &[],
                                );
                            }
                            Err(error(format!("unknown List member `{}`", member.text)))
                        }
                    };
                }
                if class.name == "File"
                    && matches!(
                        member.text.as_str(),
                        "closed" | "readable" | "writable" | "seekable"
                    )
                {
                    let file = self.lower_expression(object)?;
                    let handle = self.value(CirType::Ptr);
                    self.emit(Instruction::FieldGet {
                        result: handle,
                        object: file,
                        index: 1,
                    });
                    let result = self.value(CirType::Bool);
                    let kind = if member.text == "closed" {
                        0
                    } else if member.text == "readable" {
                        1
                    } else if member.text == "writable" {
                        2
                    } else {
                        3
                    };
                    self.emit(Instruction::FileHandleState {
                        result,
                        handle,
                        kind,
                    });
                    return Ok(result);
                }
                if class.name == "HttpResponse" && member.text == "statusCode" {
                    let response = self.lower_expression(object)?;
                    let result = self.value(CirType::Int);
                    self.emit(Instruction::HttpResponseStatus { result, response });
                    return Ok(result);
                }
                if class.name == "HttpResponse" && member.text == "body" {
                    let response = self.lower_expression(object)?;
                    let result = self.value(CirType::String);
                    self.emit(Instruction::HttpResponseBody { result, response });
                    return Ok(result);
                }
                if class.name == "File"
                    && matches!(member.text.as_str(), "exists" | "length" | "lastModified")
                {
                    let file = self.lower_expression(object)?;
                    let path = self.value(CirType::String);
                    self.emit(Instruction::FieldGet {
                        result: path,
                        object: file,
                        index: 0,
                    });
                    if member.text == "exists" {
                        let result = self.value(CirType::Bool);
                        self.emit(Instruction::FileExists { result, path });
                        return Ok(result);
                    }
                    let result = self.value(CirType::Int);
                    if member.text == "length" {
                        self.emit(Instruction::FileLength { result, path });
                    } else {
                        self.emit(Instruction::FileLastModified { result, path });
                    }
                    self.propagate_pending_exception_now()?;
                    return Ok(result);
                }
                if member.text == "hashCode" {
                    let object = self.lower_expression(object)?;
                    let result = self.value(CirType::Int);
                    self.emit(Instruction::ObjectHash { result, object });
                    return Ok(result);
                }
                if member.text == "runtimeType" {
                    let object = self.lower_expression(object)?;
                    let result = self.value(CirType::Object(2));
                    self.emit(Instruction::ObjectRuntimeType { result, object });
                    return Ok(result);
                }
                let Some((index, ty)) = class.fields.get(&member.text).copied() else {
                    if let Some(function) = self
                        .extension_getter(object_type, &member.text)
                        .map(|value| value.0.clone())
                    {
                        return self.lower_extension_call(object, object_type, function, &[]);
                    }
                    return Err(error(format!("unknown field `{}`", member.text)));
                };
                let object = self.lower_expression(object)?;
                let result = self.value(ty);
                self.emit(Instruction::FieldGet {
                    result,
                    object,
                    index,
                });
                Ok(result)
            }
            Expression::Name(name) => {
                if let Some(expression) = self
                    .constants
                    .iter()
                    .rev()
                    .find_map(|scope| scope.get(&name.text))
                    .cloned()
                {
                    return self.lower_expression(&expression);
                }
                // Locals win over static fields: a parameter (or local) named
                // like a static field used to resolve to the *static field*,
                // so `static void prepare(List<String> names) { C.names = names; }`
                // assigned the empty static field back to itself.
                if name.text == "super" {
                    let local = self.lookup("this")?;
                    let result = self.value(self.local_type(local)?);
                    self.emit(Instruction::Load { result, local });
                    return Ok(result);
                }
                if let Ok(local) = self.lookup(&name.text) {
                    let result = self.value(self.local_type(local)?);
                    self.emit(Instruction::Load { result, local });
                    return Ok(result);
                }
                if let Some((static_name, ty, is_getter)) = self
                    .current_class
                    .as_ref()
                    .and_then(|class| self.classes.get(class))
                    .and_then(|class| class.static_fields.get(&name.text))
                    .cloned()
                {
                    let result = self.value(ty);
                    if is_getter {
                        self.emit(Instruction::Call {
                            result: Some(result),
                            function: format!(
                                "{}__get__{}",
                                self.current_class.as_ref().unwrap(),
                                name.text
                            ),
                            arguments: vec![],
                        });
                        self.propagate_pending_exception_now()?;
                    } else {
                        self.emit(Instruction::StaticLoad {
                            result,
                            name: static_name,
                        });
                    }
                    return Ok(result);
                }
                if self.signatures.contains_key(&name.text) {
                    let result = self.value(CirType::Function);
                    self.emit(Instruction::ConstFunction {
                        result,
                        function: name.text.clone(),
                    });
                    Ok(result)
                } else {
                    if self.source.name.text.starts_with("__parallel_task_")
                        || self.source.name.text.starts_with("__parallel_for_task_")
                    {
                        Err(error(format!(
                            "native parallel task cannot capture outer local `{}`",
                            name.text
                        )))
                    } else {
                        Err(error(format!("unknown name `{}`", name.text)))
                    }
                }
            }
            Expression::SafeIndex { object, index, .. } => {
                let CirType::Object(class_id) = self.expression_type(object)? else {
                    return Err(error("safe index requires object"));
                };
                let class = self
                    .classes
                    .values()
                    .find(|class| class.id == class_id)
                    .ok_or_else(|| error("safe index class missing"))?;
                let getter = if class.name.starts_with("List__") || class.name.starts_with("Map__") {
                    None
                } else {
                    self.operator_method(CirType::Object(class_id), "__get__")
                };
                let result_type = class.value_type.or(class.element_type)
                    .or_else(|| getter.as_ref().map(|call| call.signature.return_type))
                    .ok_or_else(|| error("safe indexed object missing element type"))?;
                let is_map = class.name.starts_with("Map__");
                let key_type = class.key_type;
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
                let index_block = self.new_block();
                let merge = self.new_block();
                self.terminate(Terminator::Branch {
                    condition: is_null,
                    then_block: null_block,
                    else_block: index_block,
                });
                self.current = null_block;
                let null_result = self.value(CirType::Ptr);
                self.emit(Instruction::ConstNull {
                    result: null_result,
                });
                let null_pred = self.current;
                self.terminate(Terminator::Jump(merge));
                self.current = index_block;
                let raw_value = if let Some(call) = getter {
                    let index = self.lower_expression_as(index, call.signature.parameters[1])?;
                    self.operator_value(&call, vec![object_value, index])?
                } else {
                    let result = self.value(result_type);
                    if is_map {
                        let key = self.lower_expression_as(index, key_type.ok_or_else(|| error("Map key type missing"))?)?;
                        self.emit(Instruction::MapGet { result, object: object_value, key });
                    } else {
                        let index = self.lower_expression_as(index, CirType::Int)?;
                        self.emit(Instruction::ListGet { result, object: object_value, index });
                    }
                    self.propagate_pending_exception_now()?;
                    result
                };
                let value_result = self.coerce_value(raw_value, result_type.nullable())?;
                let value_pred = self.current;
                self.terminate(Terminator::Jump(merge));
                self.current = merge;
                let result = self.value(result_type.nullable());
                self.emit(Instruction::Phi {
                    result,
                    incoming: vec![(null_result, null_pred), (value_result, value_pred)],
                });
                Ok(result)
            }
            Expression::Index { object, index, .. } => {
                if self.expression_type(object)? == CirType::String {
                    let object = self.lower_expression(object)?;
                    let index = self.lower_expression_as(index, CirType::Int)?;
                    let result = self.value(CirType::Char);
                    self.emit(Instruction::StringCodePointAt {
                        result,
                        object,
                        index,
                    });
                    self.propagate_pending_exception_now()?;
                    return Ok(result);
                }
                let CirType::Object(class_id) = self.expression_type(object)? else {
                    return Err(error("indexing requires List, Map or String"));
                };
                let class = self
                    .classes
                    .values()
                    .find(|class| class.id == class_id)
                    .ok_or_else(|| error("indexed object layout missing"))?;
                if !class.name.starts_with("List__") && !class.name.starts_with("Map__") {
                    let call = self.operator_method(CirType::Object(class_id), "__get__")
                        .ok_or_else(|| error("indexed object has no @operator __get__ method"))?;
                    let object = self.lower_expression(object)?;
                    let index = self.lower_expression_as(index, call.signature.parameters[1])?;
                    return self.operator_value(&call, vec![object, index]);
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
                    let result = self.value(value_type);
                    self.emit(Instruction::MapGet {
                        result,
                        object,
                        key,
                    });
                    self.propagate_pending_exception_now()?;
                    return Ok(result);
                }
                let element = class
                    .element_type
                    .ok_or_else(|| error("indexed object is not List"))?;
                let object = self.lower_expression(object)?;
                let index = self.lower_expression_as(index, CirType::Int)?;
                let result = self.value(element);
                self.emit(Instruction::ListGet {
                    result,
                    object,
                    index,
                });
                self.propagate_pending_exception_now()?;
                Ok(result)
            }
            Expression::TypeAssert {
                expression, target, ..
            } => {
                let operand = self.lower_expression(expression)?;
                let target_type = lower_type_with_classes(target, self.class_ids)?;
                let source_type = self.value_type(operand)?;
                if matches!(target_type, CirType::Nullable(_)) {
                    if source_type == target_type || !is_reference_type(source_type) {
                        return self.coerce_value(operand, target_type);
                    }
                    return self.if_present(operand, target_type, |builder| {
                        builder.unbox_scalar(operand, target_type.non_nullable())?;
                        Ok(operand)
                    }, |_| Ok(operand));
                }
                // Checked casts take an object pointer at the ABI. A scalar is
                // already in its native representation, e.g. `x assert double`
                // inside a numeric callback.
                let operand = if matches!(
                    source_type,
                    CirType::Int | CirType::Double | CirType::Bool | CirType::Char
                ) {
                    if source_type == target_type {
                        return Ok(operand);
                    }
                    let boxed = self.value(CirType::Object(3));
                    self.emit(Instruction::BoxValue {
                        result: boxed,
                        operand,
                        source_type,
                    });
                    if target_type == CirType::Object(3) {
                        return Ok(boxed);
                    }
                    boxed
                } else {
                    operand
                };
                let result = self.value(target_type);
                self.emit(Instruction::TypeAssert {
                    result,
                    operand,
                    target_type,
                });
                self.propagate_pending_exception_now()?;
                Ok(result)
            }
            Expression::SafeMember { object, member, .. } => {
                let object_type = self.expression_type(object)?;
                let CirType::Object(class_id) = object_type else {
                    return Err(error("safe member requires object"));
                };
                let class = self
                    .classes
                    .values()
                    .find(|class| class.id == class_id)
                    .ok_or_else(|| error("class layout missing"))?;
                let (index, field_type) = *class
                    .fields
                    .get(&member.text)
                    .ok_or_else(|| error(format!("unknown field `{}`", member.text)))?;
                let object_value = self.lower_expression(object)?;
                let null = self.value(CirType::Ptr);
                self.emit(Instruction::ConstNull { result: null });
                let condition = self.value(CirType::Bool);
                self.emit(Instruction::Binary {
                    result: condition,
                    operator: BinaryOperator::Equal,
                    left: object_value,
                    right: null,
                });
                let null_block = self.new_block();
                let value_block = self.new_block();
                let merge_block = self.new_block();
                self.terminate(Terminator::Branch {
                    condition,
                    then_block: null_block,
                    else_block: value_block,
                });
                self.current = null_block;
                let null_result = self.value(field_type.nullable());
                self.emit(Instruction::ConstNull {
                    result: null_result,
                });
                let null_pred = self.current;
                self.terminate(Terminator::Jump(merge_block));
                self.current = value_block;
                let value_result = self.value(field_type);
                self.emit(Instruction::FieldGet {
                    result: value_result,
                    object: object_value,
                    index,
                });
                let value_result = self.coerce_value(value_result, field_type.nullable())?;
                let value_pred = self.current;
                self.terminate(Terminator::Jump(merge_block));
                self.current = merge_block;
                let result = self.value(field_type.nullable());
                self.emit(Instruction::Phi {
                    result,
                    incoming: vec![(null_result, null_pred), (value_result, value_pred)],
                });
                Ok(result)
            }
            Expression::NullCoalesce { left, right, .. } => self.lower_null_coalesce(left, right),

            Expression::Conditional {
                condition,
                then_expression,
                else_expression,
                ..
            } => self.lower_conditional(condition, then_expression, else_expression),

            Expression::Group { expression, .. } => self.lower_expression(expression),

            Expression::Unary {
                operator, operand, ..
            } => {
                if matches!(
                    operator,
                    UnaryOperator::PreIncrement | UnaryOperator::PreDecrement
                ) {
                    return self.lower_mutation(
                        operand,
                        matches!(operator, UnaryOperator::PreIncrement),
                        false,
                    );
                }
                let operand = self.lower_expression(operand)?;
                if let Some(call) = self.operator_method(self.value_type(operand)?, magic::unary(*operator)) {
                    return self.operator_value(&call, vec![operand]);
                }
                let result_type = if *operator == UnaryOperator::Not {
                    CirType::Bool
                } else {
                    self.value_type(operand)?
                };
                let result = self.value(result_type);
                self.emit(Instruction::Unary {
                    result,
                    operator: *operator,
                    operand,
                });
                Ok(result)
            }
            Expression::Binary {
                left,
                operator,
                right,
                ..
            } if matches!(
                operator,
                BinaryOperator::LogicalAnd | BinaryOperator::LogicalOr
            ) =>
            {
                self.lower_short_circuit(left, *operator, right)
            }
            Expression::Binary {
                left,
                operator,
                right,
                ..
            } => self.lower_binary(left, *operator, right),

            Expression::Assignment {
                target,
                operator,
                value,
                ..
            } => self.lower_assignment(target, *operator, value),
            _ => unreachable!("expression routed to wrong lowering group"),
        }
    }
}
