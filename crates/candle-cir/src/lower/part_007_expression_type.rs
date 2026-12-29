impl<'a> FunctionBuilder<'a> {fn expression_type(&self, expression: &Expression) -> Result<CirType, LowerError> {
        match expression {
            Expression::Const { expression, .. } => self.expression_type(expression),
            Expression::Await { expression, .. } => {
                let future = self.expression_type(expression)?;
                if let CirType::Object(id) = future {
                    self.classes
                        .values()
                        .find(|class| class.id == id)
                        .and_then(|class| class.element_type)
                        .ok_or_else(|| error("await requires Future<T>"))
                } else {
                    Err(error("await requires Future<T>"))
                }
            }
            Expression::Lambda { .. } => Err(error("lambda type lowering is not implemented yet")),
            Expression::Closure { .. } => Ok(CirType::Function),
            Expression::CellNew { .. } => Ok(CirType::Ptr),
            Expression::CellGet { value_type, .. } | Expression::CellSet { value_type, .. } => {
                lower_type_with_classes(value_type, self.class_ids)
            }
            Expression::ClosureSelf { .. } => Ok(CirType::Function),
            Expression::ClosureCapture { ty, .. } => lower_type_with_classes(ty, self.class_ids),
            Expression::NamedArgument { value, .. } => self.expression_type(value),
            Expression::TypeApply { callee, .. } => self.expression_type(callee),
            Expression::Integer { .. } => Ok(CirType::Int),
            Expression::Float { .. } => Ok(CirType::Double),
            Expression::Bool { .. } => Ok(CirType::Bool),
            Expression::Character { .. } => Ok(CirType::Char),
            Expression::String { .. } | Expression::FormattedString { .. } => Ok(CirType::String),
            Expression::Null { .. } => Ok(CirType::Ptr),
            Expression::ListLiteral { elements, .. } => {
                let element = self.list_literal_element_type(elements)?;
                let name = format!("List__{}", cir_type_mangle(element, self.classes));
                self.classes
                    .get(&name)
                    .map(|class| CirType::Object(class.id))
                    .ok_or_else(|| error(format!("missing specialized `{name}`")))
            }
            Expression::MapLiteral {
                entries,
                key_type,
                value_type,
                ..
            } => {
                let (key, value) =
                    self.map_literal_types(entries, key_type.as_ref(), value_type.as_ref())?;
                let name = format!(
                    "Map__{}__{}",
                    cir_type_mangle(key, self.classes),
                    cir_type_mangle(value, self.classes)
                );
                self.classes
                    .get(&name)
                    .map(|class| CirType::Object(class.id))
                    .ok_or_else(|| error(format!("missing specialized `{name}`")))
            }
            Expression::Name(name) => {
                if let Some(expression) = self
                    .constants
                    .iter()
                    .rev()
                    .find_map(|scope| scope.get(&name.text))
                {
                    return self.expression_type(expression);
                }
                if matches!(name.text.as_str(), "stdout" | "stderr" | "stdin")
                    && self.lookup(&name.text).is_err()
                {
                    return Ok(CirType::Ptr);
                }
                if let Some(class) = self.classes.get(&name.text) {
                    // A class name used as a value: only meaningful for static
                    // member access (`Class.staticField` / `Class.staticMethod()`).
                    return Ok(CirType::Object(class.id));
                }
                if name.text == "super" {
                    let current = self
                        .current_class
                        .as_ref()
                        .ok_or_else(|| error("super outside method"))?;
                    let parent = self
                        .classes
                        .get(current)
                        .and_then(|class| class.parent.as_ref())
                        .ok_or_else(|| error("class has no superclass"))?;
                    return Ok(CirType::Object(self.classes[parent].id));
                }
                if let Ok(local) = self.lookup(&name.text) {
                    self.local_type(local)
                } else if let Some((_, ty, _)) = self
                    .current_class
                    .as_ref()
                    .and_then(|class| self.classes.get(class))
                    .and_then(|class| class.static_fields.get(&name.text))
                {
                    Ok(*ty)
                } else if self.signatures.contains_key(&name.text) {
                    Ok(CirType::Function)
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
            Expression::Member { object, member, .. } => {
                if let Expression::Name(class_name) = object.as_ref() {
                    if matches!(
                        class_name.text.as_str(),
                        "FileMode" | "FileContentType" | "Encoding"
                    ) {
                        return Ok(CirType::Int);
                    }
                    if let Some(class) = self.classes.get(&class_name.text) {
                        if let Some((_, ty, _)) = class.static_fields.get(&member.text) {
                            return Ok(*ty);
                        }
                    }
                }
                let receiver = self.expression_type(object)?;
                if receiver == CirType::String {
                    return match member.text.as_str() {
                        "length" => Ok(CirType::Int),
                        "isEmpty" => Ok(CirType::Bool),
                        _ => self
                            .extension_getter(receiver, &member.text)
                            .map(|value| value.1)
                            .ok_or_else(|| {
                                error(format!("unknown String member `{}`", member.text))
                            }),
                    };
                }
                let CirType::Object(class_id) = receiver else {
                    return self
                        .extension_getter(receiver, &member.text)
                        .map(|value| value.1)
                        .ok_or_else(|| error("field access requires an object"));
                };
                if class_id == 2 {
                    return match member.text.as_str() {
                        "id" => Ok(CirType::Int),
                        "name" => Ok(CirType::String),
                        "parent" => Ok(CirType::Object(2)),
                        _ => Err(error(format!("unknown Type member `{}`", member.text))),
                    };
                }
                let class = self
                    .classes
                    .values()
                    .find(|class| class.id == class_id)
                    .ok_or_else(|| error("class layout missing"))?;
                if class.name.starts_with("Iterator__") && member.text == "current" {
                    return class
                        .element_type
                        .ok_or_else(|| error("Iterator element type missing"));
                }
                if class.name == "File" {
                    return match member.text.as_str() {
                        "exists" | "closed" | "readable" | "writable" | "seekable" => {
                            Ok(CirType::Bool)
                        }
                        "length" | "lastModified" => Ok(CirType::Int),
                        "path" => Ok(CirType::String),
                        _ => Err(error(format!("unknown File member `{}`", member.text))),
                    };
                }
                if class.name.starts_with("Map__") {
                    return match member.text.as_str() {
                        "length" => Ok(CirType::Int),
                        "isEmpty" => Ok(CirType::Bool),
                        "keys" | "values" => {
                            let target = if member.text == "keys" {
                                class.key_type
                            } else {
                                class.value_type
                            }
                            .ok_or_else(|| error("Map view type missing"))?;
                            let list_name =
                                format!("List__{}", cir_type_mangle(target, self.classes));
                            self.classes
                                .get(&list_name)
                                .map(|list| CirType::Object(list.id))
                                .ok_or_else(|| error(format!("missing `{list_name}`")))
                        }
                        _ => Err(error(format!("unknown Map member `{}`", member.text))),
                    };
                }
                if class.name.starts_with("Set__") {
                    return match member.text.as_str() {
                        "length" => Ok(CirType::Int),
                        "isEmpty" => Ok(CirType::Bool),
                        _ => Err(error(format!("unknown Set member `{}`", member.text))),
                    };
                }
                if class.name.starts_with("Map__")
                    && matches!(member.text.as_str(), "keys" | "values")
                {
                    let target = if member.text == "keys" {
                        class.key_type
                    } else {
                        class.value_type
                    }
                    .ok_or_else(|| error("Map view type missing"))?;
                    let list_name = format!("List__{}", cir_type_mangle(target, self.classes));
                    return self
                        .classes
                        .get(&list_name)
                        .map(|list| CirType::Object(list.id))
                        .ok_or_else(|| error(format!("missing `{list_name}`")));
                }
                if class.name == "HttpResponse" {
                    return match member.text.as_str() {
                        "statusCode" => Ok(CirType::Int),
                        "body" => Ok(CirType::String),
                        _ => Err(error(format!(
                            "unknown HttpResponse member `{}`",
                            member.text
                        ))),
                    };
                }
                if class.name.starts_with("List__") {
                    return match member.text.as_str() {
                        "length" => Ok(CirType::Int),
                        "isEmpty" => Ok(CirType::Bool),
                        _ => self
                            .extension_getter(CirType::Object(class_id), &member.text)
                            .map(|(_, ty)| ty)
                            .ok_or_else(|| {
                                error(format!("unknown List member `{}`", member.text))
                            }),
                    };
                }
                if member.text == "hashCode" {
                    return Ok(CirType::Int);
                }
                if member.text == "runtimeType" {
                    return Ok(CirType::Object(2));
                }
                class
                    .fields
                    .get(&member.text)
                    .map(|(_, ty)| *ty)
                    .or_else(|| {
                        self.extension_getter(receiver, &member.text)
                            .map(|value| value.1)
                    })
                    .ok_or_else(|| error(format!("unknown field `{}`", member.text)))
            }
            Expression::SafeIndex { object, .. } => {
                let CirType::Object(class_id) = self.expression_type(object)? else {
                    return Err(error("safe index requires object"));
                };
                let class = self
                    .classes
                    .values()
                    .find(|class| class.id == class_id)
                    .ok_or_else(|| error("safe index class missing"))?;
                class.value_type.or(class.element_type)
                    .or_else(|| self.operator_method(CirType::Object(class_id), "__get__")
                        .map(|call| call.signature.return_type))
                    .map(CirType::nullable)
                    .ok_or_else(|| error("safe indexed object missing element type"))
            }
            Expression::Index { object, .. } => {
                if self.expression_type(object)? == CirType::String {
                    return Ok(CirType::Char);
                }
                let CirType::Object(class_id) = self.expression_type(object)? else {
                    return Err(error("indexing requires List, Map or String"));
                };
                let class = self
                    .classes
                    .values()
                    .find(|class| class.id == class_id)
                    .ok_or_else(|| error("indexed object layout missing"))?;
                if let Some(ty) = class.value_type.or(class.element_type) {
                    return Ok(ty);
                }
                self.operator_method(CirType::Object(class_id), "__get__")
                    .map(|call| call.signature.return_type)
                    .ok_or_else(|| error("object is not indexable"))
            }
            Expression::TypeAssert { target, .. } => {
                lower_type_with_classes(target, self.class_ids)
            }
            Expression::SafeMember { object, member, .. } => {
                let CirType::Object(class_id) = self.expression_type(object)? else {
                    return Err(error("safe member requires object"));
                };
                let class = self
                    .classes
                    .values()
                    .find(|class| class.id == class_id)
                    .ok_or_else(|| error("class layout missing"))?;
                class
                    .fields
                    .get(&member.text)
                    .map(|(_, ty)| ty.nullable())
                    .ok_or_else(|| error(format!("unknown field `{}`", member.text)))
            }
            Expression::NullCoalesce { left, right, .. } => self.coalesce_type(left, right),
            Expression::Conditional {
                then_expression, ..
            } => self.expression_type(then_expression),
            Expression::Group { expression, .. } => self.expression_type(expression),
            Expression::Unary {
                operator, operand, ..
            } => {
                let ty = self.expression_type(operand)?;
                if let Some(call) = self.operator_method(ty, magic::unary(*operator)) {
                    return Ok(call.signature.return_type);
                }
                Ok(if *operator == UnaryOperator::Not { CirType::Bool } else { ty })
            }
            Expression::Binary {
                left, operator, right, ..
            } => {
                let left_type = self.expression_type(left)?;
                let right_type = self.expression_type(right)?;
                if let Some(call) = self.resolve_binary_operator(left_type, *operator, right_type, None) {
                    return Ok(call.signature.return_type);
                }
                Ok(match operator {
                    BinaryOperator::Equal
                    | BinaryOperator::NotEqual
                    | BinaryOperator::Less
                    | BinaryOperator::LessEqual
                    | BinaryOperator::Greater
                    | BinaryOperator::GreaterEqual
                    | BinaryOperator::LogicalAnd
                    | BinaryOperator::LogicalOr => CirType::Bool,
                    BinaryOperator::Add if left_type == CirType::String || right_type == CirType::String => CirType::String,
                    _ if left_type == CirType::Double || right_type == CirType::Double => CirType::Double,
                    _ => left_type,
                })
            }
            Expression::Assignment { target, .. } => self.expression_type(target),
            Expression::Call { callee, .. } => match callee.as_ref() {
                Expression::SafeMember { object, member, .. } => {
                    let CirType::Object(class_id) = self.expression_type(object)? else {
                        return Err(error("safe method call requires object"));
                    };
                    let class = self
                        .classes
                        .values()
                        .find(|class| class.id == class_id)
                        .ok_or_else(|| error("class layout missing"))?;
                    let hidden = class
                        .methods
                        .get(&member.text)
                        .ok_or_else(|| error(format!("unknown method `{}`", member.text)))?;
                    self.signatures
                        .get(hidden)
                        .map(|signature| signature.return_type.nullable())
                        .ok_or_else(|| error("method signature missing"))
                }
                Expression::Name(name) if self.classes.contains_key(&name.text) => {
                    Ok(CirType::Object(self.classes[&name.text].id))
                }
                Expression::Name(name) => {
                    if let Ok(local) = self.lookup(&name.text) {
                        if let CirType::Object(class_id) = self.local_type(local)? {
                            let class = self
                                .classes
                                .values()
                                .find(|class| class.id == class_id)
                                .ok_or_else(|| error("callable class layout missing"))?;
                            let hidden = class.methods.get("call").ok_or_else(|| {
                                error(format!("object of type `{}` is not callable", class.name))
                            })?;
                            return self
                                .signatures
                                .get(hidden)
                                .map(|signature| signature.return_type)
                                .ok_or_else(|| error("call method signature missing"));
                        }
                        if self.local_type(local)? == CirType::Function {
                            if let Some(signature) = self.function_value_signatures.get(&name.text)
                            {
                                return Ok(signature.return_type);
                            }
                            if let Some(ty) =
                                self.function_value_types.get(&name.text).or_else(|| {
                                    self.source
                                        .parameters
                                        .iter()
                                        .find(|parameter| parameter.name.text == name.text)
                                        .map(|parameter| &parameter.ty)
                                })
                            {
                                return ty
                                    .arguments
                                    .first()
                                    .ok_or_else(|| error("Function type requires return type"))
                                    .and_then(|ty| lower_type_with_classes(ty, self.class_ids));
                            }
                        }
                    }
                    self.signatures
                        .get(&name.text)
                        .map(|signature| signature.return_type)
                        .ok_or_else(|| error(format!("unknown function `{}`", name.text)))
                }
                Expression::ClosureSelf { ty, .. } => ty
                    .arguments
                    .first()
                    .ok_or_else(|| error("Function type requires return type"))
                    .and_then(|ty| lower_type_with_classes(ty, self.class_ids)),
                Expression::Member { object, member, .. } => {
                    if self.is_stdin_read_line(object, member) {
                        return Ok(CirType::String);
                    }
                    if matches!(object.as_ref(), Expression::Name(name) if name.text == "Future")
                        && member.text == "delayed"
                    {
                        return self
                            .classes
                            .get("Future__int")
                            .map(|future| CirType::Object(future.id))
                            .ok_or_else(|| error("missing Future__int"));
                    }
                    if let Expression::Name(class_name) = object.as_ref() {
                        if let Some(class) = self.classes.get(&class_name.text) {
                            let hidden = format!("{}__{}", class.name, member.text);
                            if let Some(signature) = self.signatures.get(&hidden) {
                                return Ok(signature.return_type);
                            }
                        }
                    }
                    let receiver = self.expression_type(object)?;
                    if receiver == CirType::String {
                        return match member.text.as_str() {
                            "codePointAt" => Ok(CirType::Char),
                            "substring" => Ok(CirType::String),
                            "contains" | "startsWith" | "endsWith" => Ok(CirType::Bool),
                            "iterator" => self
                                .classes
                                .get("Iterator__char")
                                .map(|class| CirType::Object(class.id))
                                .ok_or_else(|| error("missing Iterator__char")),
                            _ => self
                                .extension_method(receiver, &member.text)
                                .and_then(|hidden| self.signatures.get(&hidden).cloned())
                                .map(|signature| signature.return_type)
                                .ok_or_else(|| {
                                    error(format!("unknown String method `{}`", member.text))
                                }),
                        };
                    }
                    let CirType::Object(class_id) = receiver else {
                        return self
                            .extension_method(receiver, &member.text)
                            .and_then(|hidden| self.signatures.get(&hidden).cloned())
                            .map(|signature| signature.return_type)
                            .ok_or_else(|| error("method call requires object"));
                    };
                    let class = self
                        .classes
                        .values()
                        .find(|class| class.id == class_id)
                        .ok_or_else(|| error("class layout missing"))?;
                    if class.name == "AtomicInt" {
                        return match member.text.as_str() {
                            "load" | "fetchAdd" => Ok(CirType::Int),
                            "compareAndSwap" => Ok(CirType::Bool),
                            "store" | "add" | "subtract" => Ok(CirType::Void),
                            _ => Err(error(format!("unknown AtomicInt method `{}`", member.text))),
                        };
                    }
                    if class.name.starts_with("Map__") {
                        return match member.text.as_str() {
                            "containsKey" | "remove" => Ok(CirType::Bool),
                            _ => Err(error(format!("unknown Map method `{}`", member.text))),
                        };
                    }
                    if class.name.starts_with("Set__") {
                        return match member.text.as_str() {
                            "iterator" => {
                                let name = class.name.replacen("Set__", "Iterator__", 1);
                                self.classes
                                    .get(&name)
                                    .map(|iterator| CirType::Object(iterator.id))
                                    .ok_or_else(|| error(format!("missing `{name}`")))
                            }
                            "add" | "contains" | "remove" => Ok(CirType::Bool),
                            _ => Err(error(format!("unknown Set method `{}`", member.text))),
                        };
                    }
                    if class.name.starts_with("Iterator__") {
                        return match member.text.as_str() {
                            "moveNext" => Ok(CirType::Bool),
                            _ => Err(error(format!("unknown Iterator method `{}`", member.text))),
                        };
                    }
                    if class.name == "HttpResponse" {
                        return match member.text.as_str() {
                            "text" | "header" => Ok(CirType::String),
                            _ => Err(error(format!(
                                "unknown HttpResponse method `{}`",
                                member.text
                            ))),
                        };
                    }
                    if class.name.starts_with("List__") {
                        return match member.text.as_str() {
                            "add" => Ok(CirType::Void),
                            "contains" | "remove" => Ok(CirType::Bool),
                            _ => {
                                // `reflect List<int> { ... }` methods live in the
                                // extension table keyed by the concrete class type.
                                self.extension_method(CirType::Object(class_id), &member.text)
                                    .and_then(|hidden| self.signatures.get(&hidden).cloned())
                                    .map(|signature| signature.return_type)
                                    .ok_or_else(|| {
                                        error(format!("unknown List method `{}`", member.text))
                                    })
                            }
                        };
                    }
                    if class.name == "File" {
                        return match member.text.as_str() {
                            "read" | "readText" | "readLine" => Ok(CirType::String),
                            "readLines" => self
                                .classes
                                .get("List__String")
                                .map(|list| CirType::Object(list.id))
                                .ok_or_else(|| error("missing specialized `List__String`")),
                            "readBytes" => self
                                .classes
                                .get("List__int")
                                .map(|list| CirType::Object(list.id))
                                .ok_or_else(|| error("missing specialized `List__int`")),
                            "tell" | "seek" => Ok(CirType::Int),
                            "write" | "writeLine" | "flush" | "close" | "truncate"
                            | "writeText" | "appendText" | "delete" | "copy" | "rename" => {
                                Ok(CirType::Void)
                            }
                            _ => Err(error(format!("unknown File method `{}`", member.text))),
                        };
                    }
                    // A chained access also needs the return type of a reflected method.
                    // Keep the same instance-before-extension priority as call lowering.
                    let hidden = class.methods.get(&member.text).cloned()
                        .or_else(|| self.extension_method(CirType::Object(class_id), &member.text))
                        .ok_or_else(|| error(format!("unknown method `{}`", member.text)))?;
                    self.signatures
                        .get(&hidden)
                        .map(|signature| signature.return_type)
                        .ok_or_else(|| error("method signature missing"))
                }
                _ => Err(error("unnamed call has no CIR type")),
            },
            Expression::Postfix { operand, operator: PostfixOperator::NullAssert, .. } => {
                Ok(self.expression_type(operand)?.non_nullable())
            }
            Expression::Postfix { operand, .. } => self.expression_type(operand),
        }
    }

    fn declare(&mut self, name: &str, ty: CirType, mutable: bool) -> LocalId {
        let id = self.locals.len() as LocalId;
        self.locals.push(Local {
            id,
            name: name.into(),
            ty,
            mutable,
        });
        self.names.last_mut().unwrap().insert(name.into(), id);
        id
    }

    fn is_stdin_read_line(&self, object: &Expression, member: &Name) -> bool {
        member.text == "readLine"
            && matches!(object, Expression::Name(name) if name.text == "stdin")
            && self.lookup("stdin").is_err()
    }

    fn lookup(&self, name: &str) -> Result<LocalId, LowerError> {
        self.names
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).copied())
            .ok_or_else(|| error(format!("unknown local `{name}` during CIR lowering")))
    }

    fn local_type(&self, id: LocalId) -> Result<CirType, LowerError> {
        self.locals
            .get(id as usize)
            .map(|local| local.ty)
            .ok_or_else(|| error(format!("invalid local id {id}")))
    }

    fn value(&mut self, ty: CirType) -> ValueId {
        let id = self.value_types.len() as ValueId;
        self.value_types.push(ty);
        id
    }

    fn value_type(&self, value: ValueId) -> Result<CirType, LowerError> {
        self.value_types
            .get(value as usize)
            .copied()
            .ok_or_else(|| error(format!("invalid value id {value}")))
    }

    fn emit(&mut self, instruction: Instruction) {
        self.current_block_mut().instructions.push(instruction);
    }

    fn terminate(&mut self, terminator: Terminator) {
        self.current_block_mut().terminator = Some(terminator);
    }

    fn new_block(&mut self) -> BlockId {
        let id = self.blocks.len() as BlockId;
        self.blocks.push(OpenBlock {
            id,
            instructions: Vec::new(),
            terminator: None,
        });
        id
    }

    fn current_block(&self) -> &OpenBlock {
        &self.blocks[self.current as usize]
    }

    fn current_block_mut(&mut self) -> &mut OpenBlock {
        &mut self.blocks[self.current as usize]
    }
}

