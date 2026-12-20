impl<'a> FunctionBuilder<'a> {
    fn new(
        source: &'a FunctionDeclaration,
        signatures: &'a HashMap<String, Signature>,
        classes: &'a HashMap<String, ClassLayout>,
        class_ids: &'a HashMap<String, u32>,
        extensions: &'a [ExtensionLayout<'a>],
        parallel_plans: &'a ParallelPlans,
        _current_class: Option<&'a str>,
    ) -> Self {
        Self {
            source,
            signatures,
            classes,
            class_ids,
            extensions,
            implicit_this: None,
            current_class: _current_class.map(str::to_owned),
            closure_env: None,
            function_value_types: HashMap::new(),
            function_value_signatures: HashMap::new(),
            locals: Vec::new(),
            names: vec![HashMap::new()],
            constants: vec![HashMap::new()],
            value_types: Vec::new(),
            blocks: vec![OpenBlock {
                id: 0,
                instructions: Vec::new(),
                terminator: None,
            }],
            current: 0,
            loop_exits: Vec::new(),
            loop_continues: Vec::new(),
            loop_generator_closers: Vec::new(),
            exception_targets: Vec::new(),
            active_finalizers: Vec::new(),
            static_expression: None,
            generator_resume: false,
            async_resume: false,
            async_owner: None,
            generator_close_states: Vec::new(),
            parallel_plans,
            next_parallel_run_id: 0,
        }
    }

    fn new_method(
        method: &'a MethodDeclaration,
        class_name: &'a str,
        class_id: u32,
        signatures: &'a HashMap<String, Signature>,
        classes: &'a HashMap<String, ClassLayout>,
        class_ids: &'a HashMap<String, u32>,
        extensions: &'a [ExtensionLayout<'a>],
        parallel_plans: &'a ParallelPlans,
    ) -> Self {
        let mut builder = Self::new(
            &method.function,
            signatures,
            classes,
            class_ids,
            extensions,
            parallel_plans,
            Some(class_name),
        );
        if method.is_static {
            builder.implicit_this = Some((
                format!("{}__{}", class_name, method.function.name.text),
                CirType::Void,
            ));
        } else {
            builder.implicit_this = Some((
                format!("{}__{}", class_name, method.function.name.text),
                CirType::Object(class_id),
            ));
        }
        builder
    }

    fn new_extension_method(
        method: &'a MethodDeclaration,
        name: String,
        target: CirType,
        signatures: &'a HashMap<String, Signature>,
        classes: &'a HashMap<String, ClassLayout>,
        class_ids: &'a HashMap<String, u32>,
        extensions: &'a [ExtensionLayout<'a>],
        parallel_plans: &'a ParallelPlans,
    ) -> Self {
        let mut builder = Self::new(
            &method.function,
            signatures,
            classes,
            class_ids,
            extensions,
            parallel_plans,
            None,
        );
        builder.implicit_this = Some((name, target));
        builder
    }

    fn new_extension_expression(
        name: String,
        ty: CirType,
        expression: &'a Expression,
        target: CirType,
        signatures: &'a HashMap<String, Signature>,
        classes: &'a HashMap<String, ClassLayout>,
        class_ids: &'a HashMap<String, u32>,
        extensions: &'a [ExtensionLayout<'a>],
        parallel_plans: &'a ParallelPlans,
    ) -> Self {
        let mut builder = Self::new_static_expression(
            name.clone(),
            ty,
            expression,
            signatures,
            classes,
            class_ids,
            extensions,
            parallel_plans,
            "",
        );
        builder.implicit_this = Some((name, target));
        builder
    }

    fn new_static_expression(
        name: String,
        ty: CirType,
        expression: &'a Expression,
        signatures: &'a HashMap<String, Signature>,
        classes: &'a HashMap<String, ClassLayout>,
        class_ids: &'a HashMap<String, u32>,
        extensions: &'a [ExtensionLayout<'a>],
        parallel_plans: &'a ParallelPlans,
        class_name: &'a str,
    ) -> Self {
        let mut builder = Self::new(
            // Static expression functions do not use source function parameters/body.
            // A compact synthetic declaration is leaked for the duration of lowering.
            Box::leak(Box::new(FunctionDeclaration {
                is_closure: false,
                closure_capture_types: vec![],
                mode: FunctionMode::Sync,
                return_type: TypeRef {
                    name: Name {
                        text: "void".into(),
                        span: expression.span(),
                    },
                    arguments: vec![],
                    nullable: false,
                    span: expression.span(),
                },
                type_parameters: vec![],
                name: Name {
                    text: name.clone(),
                    span: expression.span(),
                },
                parameters: vec![],
                body: Block {
                    statements: vec![],
                    span: expression.span(),
                },
                span: expression.span(),
            })),
            signatures,
            classes,
            class_ids,
            extensions,
            parallel_plans,
            Some(class_name),
        );
        builder.static_expression = Some((name, ty, expression));
        builder
    }

    fn lower_static_expression(mut self) -> Result<Function, LowerError> {
        let (name, ty, expression) = self.static_expression.take().unwrap();
        let mut parameters = Vec::new();
        if let Some(this_type) = self
            .implicit_this
            .as_ref()
            .map(|(_, ty)| *ty)
            .filter(|ty| *ty != CirType::Void)
        {
            let local = self.declare("this", this_type, false);
            parameters.push(Parameter {
                name: "this".into(),
                ty: this_type,
                local,
            });
        }
        let value = self.lower_expression_as(expression, ty)?;
        self.terminate(Terminator::Return(Some(value)));
        Ok(self.finish_function(name, ty, parameters))
    }

    fn lower_static_initializer(mut self, static_name: String) -> Result<Function, LowerError> {
        let (name, ty, expression) = self.static_expression.take().unwrap();
        let value = self.lower_expression_as(expression, ty)?;
        self.emit(Instruction::StaticStore {
            name: static_name,
            value,
        });
        self.terminate(Terminator::Return(None));
        Ok(self.finish_function(name, CirType::Void, vec![]))
    }

    fn finish_function(
        self,
        name: String,
        return_type: CirType,
        parameters: Vec<Parameter>,
    ) -> Function {
        Function {
            name,
            return_type,
            async_resume: self.async_resume,
            generator_resume: self.generator_resume,
            generator_close: false,
            generator_dispatch: vec![],
            generator_reference_mask: generator_reference_mask(&self.locals),
            parameters,
            locals: self.locals,
            value_types: self.value_types,
            blocks: self
                .blocks
                .into_iter()
                .map(|block| BasicBlock {
                    id: block.id,
                    instructions: block.instructions,
                    terminator: block.terminator.unwrap_or(Terminator::Unreachable),
                })
                .collect(),
        }
    }

    fn lower_async(mut self) -> Result<Vec<Function>, LowerError> {
        let native_name = self
            .implicit_this
            .as_ref()
            .map(|(name, _)| name.clone())
            .unwrap_or_else(|| self.source.name.text.clone());
        let resume_name = format!("{native_name}__resume");
        self.async_resume = true;

        let owner = self.declare("__future", CirType::Ptr, false);
        self.async_owner = Some(owner);
        let mut slot_parameters = Vec::new();
        if self.source.is_closure {
            let local = self.declare("__closure", CirType::Ptr, false);
            self.closure_env = Some(local);
            slot_parameters.push(("__closure".to_owned(), CirType::Ptr, local));
        }
        if let Some(this_type) = self
            .implicit_this
            .as_ref()
            .map(|(_, ty)| *ty)
            .filter(|ty| *ty != CirType::Void)
        {
            let local = self.declare("this", this_type, false);
            slot_parameters.push(("this".to_owned(), this_type, local));
        }
        for parameter in &self.source.parameters {
            let ty = lower_type_with_classes(&parameter.ty, self.class_ids)?;
            let local = self.declare(&parameter.name.text, ty, true);
            slot_parameters.push((parameter.name.text.clone(), ty, local));
        }
        self.lower_block_contents(&self.source.body)?;
        let future_type = lower_type_with_classes(&self.source.return_type, self.class_ids)?;
        let CirType::Object(type_id) = future_type else {
            return Err(error("async function must return Future<T>"));
        };
        let result_type = self
            .classes
            .values()
            .find(|class| class.id == type_id)
            .and_then(|class| class.element_type)
            .unwrap_or(CirType::Void);
        if self.current_block().terminator.is_none() {
            let owner_value = self.value(CirType::Ptr);
            self.emit(Instruction::Load {
                result: owner_value,
                local: owner,
            });
            self.terminate(Terminator::AsyncComplete {
                owner: owner_value,
                value: None,
                value_type: result_type,
            });
        }
        let frame_locals = self.locals.clone();
        let frame_mask = generator_reference_mask(&frame_locals);
        let resume = Function {
            name: resume_name.clone(),
            return_type: CirType::Void,
            async_resume: true,
            generator_resume: false,
            generator_close: false,
            generator_dispatch: vec![],
            generator_reference_mask: frame_mask,
            parameters: vec![Parameter {
                name: "__future".into(),
                ty: CirType::Ptr,
                local: owner,
            }],
            locals: frame_locals.clone(),
            value_types: self.value_types,
            blocks: self
                .blocks
                .into_iter()
                .map(|block| BasicBlock {
                    id: block.id,
                    instructions: block.instructions,
                    terminator: block.terminator.unwrap_or(Terminator::Unreachable),
                })
                .collect(),
        };
        let constructor_locals = frame_locals
            .iter()
            .filter(|local| slot_parameters.iter().any(|(_, _, id)| *id == local.id))
            .cloned()
            .collect();
        let constructor_parameters = slot_parameters
            .iter()
            .map(|(name, ty, local)| Parameter {
                name: name.clone(),
                ty: *ty,
                local: *local,
            })
            .collect();
        let mut value_types = vec![future_type];
        let mut instructions = vec![Instruction::AsyncFutureNew {
            result: 0,
            type_id,
            resume_function: resume_name,
            slot_count: frame_locals.len(),
            reference_mask: frame_mask,
        }];
        for (_, ty, local) in &slot_parameters {
            let value = value_types.len() as ValueId;
            value_types.push(*ty);
            instructions.push(Instruction::Load {
                result: value,
                local: *local,
            });
            instructions.push(Instruction::AsyncSetSlot {
                future: 0,
                index: *local as usize,
                value,
            });
        }
        instructions.push(Instruction::AsyncSchedule { future: 0 });
        let constructor = Function {
            name: native_name,
            return_type: future_type,
            async_resume: false,
            generator_resume: false,
            generator_close: false,
            generator_dispatch: vec![],
            generator_reference_mask: 0,
            parameters: constructor_parameters,
            locals: constructor_locals,
            value_types,
            blocks: vec![BasicBlock {
                id: 0,
                instructions,
                terminator: Terminator::Return(Some(0)),
            }],
        };
        Ok(vec![constructor, resume])
    }

    fn lower_async_generator(mut self) -> Result<Vec<Function>, LowerError> {
        let native_name = self
            .implicit_this
            .as_ref()
            .map(|(name, _)| name.clone())
            .unwrap_or_else(|| self.source.name.text.clone());
        let resume_name = format!("{native_name}__stream_resume");
        let close_name = format!("{native_name}__stream_close");
        self.async_resume = true;
        self.generator_resume = true;

        let owner = self.declare("__stream", CirType::Ptr, false);
        self.async_owner = Some(owner);
        let mut slot_parameters = Vec::new();
        if self.source.is_closure {
            let local = self.declare("__closure", CirType::Ptr, false);
            self.closure_env = Some(local);
            slot_parameters.push(("__closure".to_owned(), CirType::Ptr, local));
        }
        if let Some(this_type) = self
            .implicit_this
            .as_ref()
            .map(|(_, ty)| *ty)
            .filter(|ty| *ty != CirType::Void)
        {
            let local = self.declare("this", this_type, false);
            slot_parameters.push(("this".to_owned(), this_type, local));
        }
        for parameter in &self.source.parameters {
            let ty = lower_type_with_classes(&parameter.ty, self.class_ids)?;
            let local = self.declare(&parameter.name.text, ty, true);
            slot_parameters.push((parameter.name.text.clone(), ty, local));
        }
        self.lower_block_contents(&self.source.body)?;
        if self.current_block().terminator.is_none() {
            let stream = self.value(CirType::Ptr);
            self.emit(Instruction::Load {
                result: stream,
                local: owner,
            });
            self.terminate(Terminator::StreamComplete { owner: stream });
        }
        let close_states = self.generator_close_states.clone();
        let frame_locals = self.locals.clone();
        let frame_mask = generator_reference_mask(&frame_locals);
        let close = self.build_stream_close_function(
            close_name.clone(),
            &frame_locals,
            &close_states,
            frame_mask,
        )?;
        let resume = Function {
            name: resume_name.clone(),
            return_type: CirType::Void,
            async_resume: true,
            generator_resume: true,
            generator_close: false,
            generator_dispatch: vec![],
            generator_reference_mask: frame_mask,
            parameters: vec![Parameter {
                name: "__stream".into(),
                ty: CirType::Ptr,
                local: owner,
            }],
            locals: frame_locals.clone(),
            value_types: self.value_types,
            blocks: self
                .blocks
                .into_iter()
                .map(|block| BasicBlock {
                    id: block.id,
                    instructions: block.instructions,
                    terminator: block.terminator.unwrap_or(Terminator::Unreachable),
                })
                .collect(),
        };
        let return_type = lower_type_with_classes(&self.source.return_type, self.class_ids)?;
        let CirType::Object(type_id) = return_type else {
            return Err(error(
                "async* generator return type must lower to Stream<T>",
            ));
        };
        let constructor_locals = frame_locals
            .iter()
            .filter(|local| slot_parameters.iter().any(|(_, _, id)| *id == local.id))
            .cloned()
            .collect();
        let constructor_parameters = slot_parameters
            .iter()
            .map(|(name, ty, local)| Parameter {
                name: name.clone(),
                ty: *ty,
                local: *local,
            })
            .collect();
        let mut value_types = vec![return_type];
        let mut instructions = vec![Instruction::StreamNew {
            result: 0,
            type_id,
            resume_function: resume_name,
            close_function: close_name,
            slot_count: frame_locals.len(),
            reference_mask: frame_mask,
        }];
        for (_, ty, local) in &slot_parameters {
            let value = value_types.len() as ValueId;
            value_types.push(*ty);
            instructions.push(Instruction::Load {
                result: value,
                local: *local,
            });
            instructions.push(Instruction::StreamSetSlot {
                stream: 0,
                index: *local as usize,
                value,
            });
        }
        let constructor = Function {
            name: native_name,
            return_type,
            async_resume: false,
            generator_resume: false,
            generator_close: false,
            generator_dispatch: vec![],
            generator_reference_mask: 0,
            parameters: constructor_parameters,
            locals: constructor_locals,
            value_types,
            blocks: vec![BasicBlock {
                id: 0,
                instructions,
                terminator: Terminator::Return(Some(0)),
            }],
        };
        Ok(vec![constructor, resume, close])
    }

    fn build_stream_close_function(
        &self,
        name: String,
        frame_locals: &[Local],
        close_states: &[(BlockId, Vec<Block>)],
        frame_mask: u64,
    ) -> Result<Function, LowerError> {
        let mut close =
            self.build_generator_close_function(name, frame_locals, close_states, frame_mask)?;
        close.return_type = CirType::Void;
        close.async_resume = true;
        close.generator_resume = true;
        close.generator_close = true;
        for block in &mut close.blocks {
            if matches!(block.terminator, Terminator::GeneratorComplete) {
                block.terminator = Terminator::Return(None);
            }
        }
        Ok(close)
    }

    fn lower_sync_generator(mut self) -> Result<Vec<Function>, LowerError> {
        let native_name = self
            .implicit_this
            .as_ref()
            .map(|(name, _)| name.clone())
            .unwrap_or_else(|| self.source.name.text.clone());
        let resume_name = format!("{native_name}__move_next");
        let close_name = format!("{native_name}__close");
        self.generator_resume = true;

        let mut slot_parameters = Vec::new();
        if self.source.is_closure {
            let local = self.declare("__closure", CirType::Ptr, false);
            self.closure_env = Some(local);
            slot_parameters.push(("__closure".to_owned(), CirType::Ptr, local));
        }
        if let Some(this_type) = self
            .implicit_this
            .as_ref()
            .map(|(_, ty)| *ty)
            .filter(|ty| *ty != CirType::Void)
        {
            let local = self.declare("this", this_type, false);
            slot_parameters.push(("this".to_owned(), this_type, local));
        }
        for parameter in &self.source.parameters {
            let ty = lower_type_with_classes(&parameter.ty, self.class_ids)?;
            let local = self.declare(&parameter.name.text, ty, true);
            slot_parameters.push((parameter.name.text.clone(), ty, local));
        }
        self.lower_block_contents(&self.source.body)?;
        if self.current_block().terminator.is_none() {
            self.terminate(Terminator::GeneratorComplete);
        }
        let close_states = self.generator_close_states.clone();
        let frame_locals = self.locals.clone();
        let frame_mask = generator_reference_mask(&frame_locals);
        let close = self.build_generator_close_function(
            close_name.clone(),
            &frame_locals,
            &close_states,
            frame_mask,
        )?;
        let resume = Function {
            name: resume_name.clone(),
            return_type: CirType::Bool,
            async_resume: false,
            generator_resume: true,
            generator_close: false,
            generator_dispatch: vec![],
            generator_reference_mask: frame_mask,
            parameters: vec![Parameter {
                name: "__generator".into(),
                ty: CirType::Ptr,
                local: 0,
            }],
            locals: frame_locals.clone(),
            value_types: self.value_types,
            blocks: self
                .blocks
                .into_iter()
                .map(|block| BasicBlock {
                    id: block.id,
                    instructions: block.instructions,
                    terminator: block.terminator.unwrap_or(Terminator::GeneratorComplete),
                })
                .collect(),
        };

        let return_type = lower_type_with_classes(&self.source.return_type, self.class_ids)?;
        let CirType::Object(type_id) = return_type else {
            return Err(error(
                "sync* generator return type must lower to Iterable<T>",
            ));
        };
        let constructor_locals = frame_locals
            .iter()
            .filter(|local| slot_parameters.iter().any(|(_, _, id)| *id == local.id))
            .cloned()
            .collect::<Vec<_>>();
        let mut constructor_parameters = Vec::new();
        let mut value_types = Vec::new();
        let mut instructions = Vec::new();
        for (name, ty, local) in &slot_parameters {
            constructor_parameters.push(Parameter {
                name: name.clone(),
                ty: *ty,
                local: *local,
            });
        }
        let generator_value = value_types.len() as ValueId;
        value_types.push(return_type);
        instructions.push(Instruction::GeneratorNew {
            result: generator_value,
            type_id,
            resume_function: resume_name,
            close_function: close_name,
            slot_count: frame_locals.len(),
            reference_mask: frame_mask,
        });
        for (_, ty, local) in &slot_parameters {
            let value = value_types.len() as ValueId;
            value_types.push(*ty);
            instructions.push(Instruction::Load {
                result: value,
                local: *local,
            });
            instructions.push(Instruction::GeneratorSetSlot {
                generator: generator_value,
                index: *local as usize,
                value,
            });
        }
        let constructor = Function {
            name: native_name,
            return_type,
            async_resume: false,
            generator_resume: false,
            generator_close: false,
            generator_dispatch: vec![],
            generator_reference_mask: 0,
            parameters: constructor_parameters,
            locals: constructor_locals,
            value_types,
            blocks: vec![BasicBlock {
                id: 0,
                instructions,
                terminator: Terminator::Return(Some(generator_value)),
            }],
        };
        Ok(vec![constructor, resume, close])
    }

    fn build_generator_close_function(
        &self,
        name: String,
        frame_locals: &[Local],
        close_states: &[(BlockId, Vec<Block>)],
        frame_mask: u64,
    ) -> Result<Function, LowerError> {
        let mut builder = FunctionBuilder::new(
            self.source,
            self.signatures,
            self.classes,
            self.class_ids,
            self.extensions,
            self.parallel_plans,
            self.current_class.as_deref(),
        );
        builder.implicit_this = self.implicit_this.clone();
        builder.generator_resume = true;
        builder.locals = frame_locals.to_vec();
        for local in frame_locals {
            builder.names[0].insert(local.name.clone(), local.id);
            if local.name == "__closure" {
                builder.closure_env = Some(local.id);
            }
        }

        // State zero means the generator has not started. Closing it must make
        // it permanently complete without executing the body.
        let mut dispatch = vec![(0, 0)];
        builder.terminate(Terminator::GeneratorComplete);
        for (state, finalizers) in close_states {
            let block = builder.new_block();
            builder.current = block;
            dispatch.push((*state as i64, block));
            for finalizer in finalizers.iter().rev() {
                builder.lower_block(finalizer)?;
                if builder.current_block().terminator.is_some() {
                    break;
                }
            }
            if builder.current_block().terminator.is_none() {
                builder.terminate(Terminator::GeneratorComplete);
            }
        }
        Ok(Function {
            name,
            return_type: CirType::Bool,
            async_resume: false,
            generator_resume: false,
            generator_close: true,
            generator_dispatch: dispatch,
            generator_reference_mask: frame_mask,
            parameters: vec![Parameter {
                name: "__generator".into(),
                ty: CirType::Ptr,
                local: 0,
            }],
            locals: builder.locals,
            value_types: builder.value_types,
            blocks: builder
                .blocks
                .into_iter()
                .map(|block| BasicBlock {
                    id: block.id,
                    instructions: block.instructions,
                    terminator: block.terminator.unwrap_or(Terminator::GeneratorComplete),
                })
                .collect(),
        })
    }

    fn lower(mut self) -> Result<Function, LowerError> {
        let mut parameters = Vec::new();
        if self.source.is_closure {
            let local = self.declare("__closure", CirType::Ptr, false);
            self.closure_env = Some(local);
            parameters.push(Parameter {
                name: "__closure".into(),
                ty: CirType::Ptr,
                local,
            });
        }
        if let Some(this_type) = self
            .implicit_this
            .as_ref()
            .map(|(_, ty)| *ty)
            .filter(|ty| *ty != CirType::Void)
        {
            let local = self.declare("this", this_type, false);
            parameters.push(Parameter {
                name: "this".into(),
                ty: this_type,
                local,
            });
        }
        for parameter in &self.source.parameters {
            let ty = lower_type_with_classes(&parameter.ty, self.class_ids)?;
            let local = self.declare(&parameter.name.text, ty, true);
            parameters.push(Parameter {
                name: parameter.name.text.clone(),
                ty,
                local,
            });
        }
        self.lower_block_contents(&self.source.body)?;
        let return_type = lower_type_with_classes(&self.source.return_type, self.class_ids)?;
        if self.current_block().terminator.is_none() {
            self.terminate(if return_type == CirType::Void {
                Terminator::Return(None)
            } else {
                Terminator::Unreachable
            });
        }
        Ok(Function {
            name: self
                .implicit_this
                .as_ref()
                .map(|(name, _)| name.clone())
                .unwrap_or_else(|| self.source.name.text.clone()),
            return_type,
            async_resume: self.async_resume,
            generator_resume: self.generator_resume,
            generator_close: false,
            generator_dispatch: vec![],
            generator_reference_mask: generator_reference_mask(&self.locals),
            parameters,
            locals: self.locals,
            value_types: self.value_types,
            blocks: self
                .blocks
                .into_iter()
                .map(|block| BasicBlock {
                    id: block.id,
                    instructions: block.instructions,
                    terminator: block.terminator.unwrap_or(Terminator::Unreachable),
                })
                .collect(),
        })
    }

    fn lower_block(&mut self, block: &Block) -> Result<(), LowerError> {
        self.names.push(HashMap::new());
        self.constants.push(HashMap::new());
        self.lower_block_contents(block)?;
        self.names.pop();
        self.constants.pop();
        Ok(())
    }

    fn lower_block_contents(&mut self, block: &Block) -> Result<(), LowerError> {
        for statement in &block.statements {
            if self.current_block().terminator.is_some() {
                break;
            }
            self.lower_statement(statement)?;
            if self.current_block().terminator.is_none() {
                if let Some((catch_block, exception_local, _)) =
                    self.exception_targets.last().copied()
                {
                    let pending = self.value(CirType::Bool);
                    self.emit(Instruction::ExceptionHas { result: pending });
                    let continue_block = self.new_block();
                    let load_block = self.new_block();
                    self.terminate(Terminator::Branch {
                        condition: pending,
                        then_block: load_block,
                        else_block: continue_block,
                    });
                    self.current = load_block;
                    let exception = self.value(CirType::Ptr);
                    self.emit(Instruction::ExceptionTake { result: exception });
                    self.emit(Instruction::Store {
                        local: exception_local,
                        value: exception,
                    });
                    self.terminate(Terminator::Jump(catch_block));
                    self.current = continue_block;
                }
            }
        }
        Ok(())
    }

    fn lower_active_finalizers_to(&mut self, depth: usize) -> Result<(), LowerError> {
        let saved = self.active_finalizers.clone();
        while self.active_finalizers.len() > depth {
            let finalizer = self.active_finalizers.pop().expect("active finalizer");
            self.lower_block(&finalizer)?;
            if self.current_block().terminator.is_some() {
                break;
            }
        }
        self.active_finalizers = saved;
        Ok(())
    }

    fn lower_active_finalizers(&mut self) -> Result<(), LowerError> {
        self.lower_active_finalizers_to(0)
    }

    fn check_pending_exception_now(&mut self) {
        let Some((catch_block, exception_local, _)) = self.exception_targets.last().copied() else {
            return;
        };
        let pending = self.value(CirType::Bool);
        self.emit(Instruction::ExceptionHas { result: pending });
        let continue_block = self.new_block();
        let load_block = self.new_block();
        self.terminate(Terminator::Branch {
            condition: pending,
            then_block: load_block,
            else_block: continue_block,
        });
        self.current = load_block;
        let exception = self.value(CirType::Ptr);
        self.emit(Instruction::ExceptionTake { result: exception });
        self.emit(Instruction::Store {
            local: exception_local,
            value: exception,
        });
        self.terminate(Terminator::Jump(catch_block));
        self.current = continue_block;
    }

    /// Propagate an exception that a runtime call has already raised into
    /// `pending_exception`.  Unlike `throw` (which always raises) this must
    /// branch: continue normally when nothing is pending.
    fn propagate_pending_exception_now(&mut self) -> Result<(), LowerError> {
        if self.exception_targets.last().is_some() {
            self.check_pending_exception_now();
            return Ok(());
        }
        let pending = self.value(CirType::Bool);
        self.emit(Instruction::ExceptionHas { result: pending });
        let continue_block = self.new_block();
        let failed_block = self.new_block();
        self.terminate(Terminator::Branch {
            condition: pending,
            then_block: failed_block,
            else_block: continue_block,
        });
        self.current = failed_block;
        self.lower_active_finalizers()?;
        if self.current_block().terminator.is_none() {
            if self.async_resume {
                let exception = self.value(CirType::Ptr);
                self.emit(Instruction::ExceptionTake { result: exception });
                let owner_local = self
                    .async_owner
                    .ok_or_else(|| error("async owner missing"))?;
                let owner = self.value(CirType::Ptr);
                self.emit(Instruction::Load {
                    result: owner,
                    local: owner_local,
                });
                if self.generator_resume {
                    self.terminate(Terminator::StreamFail { owner, error: exception });
                } else {
                    self.terminate(Terminator::AsyncFail { owner, error: exception });
                }
            } else {
                self.terminate(Terminator::ExceptionReturn);
            }
        }
        self.current = continue_block;
        Ok(())
    }

    fn propagate_await_exception(&mut self) -> Result<(), LowerError> {
        if let Some((_, _, finalizer_depth)) = self.exception_targets.last().copied() {
            self.lower_active_finalizers_to(finalizer_depth)?;
            if self.current_block().terminator.is_none() {
                self.check_pending_exception_now();
            }
            return Ok(());
        }

        let pending = self.value(CirType::Bool);
        self.emit(Instruction::ExceptionHas { result: pending });
        let failed_block = self.new_block();
        let continue_block = self.new_block();
        self.terminate(Terminator::Branch {
            condition: pending,
            then_block: failed_block,
            else_block: continue_block,
        });

        self.current = failed_block;
        let exception = self.value(CirType::Ptr);
        self.emit(Instruction::ExceptionTake { result: exception });
        self.lower_active_finalizers()?;
        if self.current_block().terminator.is_none() {
            let owner_local = self
                .async_owner
                .ok_or_else(|| error("async owner missing"))?;
            let owner = self.value(CirType::Ptr);
            self.emit(Instruction::Load {
                result: owner,
                local: owner_local,
            });
            if self.generator_resume {
                self.terminate(Terminator::StreamFail {
                    owner,
                    error: exception,
                });
            } else {
                self.terminate(Terminator::AsyncFail {
                    owner,
                    error: exception,
                });
            }
        }
        self.current = continue_block;
        Ok(())
    }

    fn emit_generator_close_for_local(&mut self, local: LocalId) -> Result<(), LowerError> {
        let generator = self.value(self.local_type(local)?);
        self.emit(Instruction::Load {
            result: generator,
            local,
        });
        if matches!(self.local_type(local)?, CirType::Object(id) if self.classes.values().any(|class| class.id == id && class.name.starts_with("Stream__")))
        {
            self.emit(Instruction::StreamCancel { stream: generator });
        } else {
            self.emit(Instruction::GeneratorClose { generator });
        }
        Ok(())
    }

    fn emit_active_generator_closes(&mut self) -> Result<(), LowerError> {
        let locals = self
            .loop_generator_closers
            .iter()
            .rev()
            .filter_map(|local| *local)
            .collect::<Vec<_>>();
        for local in locals {
            self.emit_generator_close_for_local(local)?;
        }
        Ok(())
    }

    }

