impl<'a> Interpreter<'a> {
    fn new(unit: &'a CompilationUnit) -> Self {
        let functions = unit
            .declarations
            .iter()
            .filter_map(|declaration| match declaration {
                Declaration::Function(function) => Some((function.name.text.as_str(), function)),
                Declaration::Class(_) | Declaration::TypeAlias(_) | Declaration::Extension(_) => {
                    None
                }
            })
            .collect();
        let extensions = unit
            .declarations
            .iter()
            .filter_map(|declaration| match declaration {
                Declaration::Extension(extension) => Some(extension),
                _ => None,
            })
            .collect();
        let classes = unit
            .declarations
            .iter()
            .filter_map(|declaration| match declaration {
                Declaration::Class(class) => Some((class.name.text.as_str(), class)),
                Declaration::Function(_)
                | Declaration::TypeAlias(_)
                | Declaration::Extension(_) => None,
            })
            .collect();
        Self {
            functions,
            classes,
            extensions,
            objects: Vec::new(),
            scopes: Vec::new(),
            output: String::new(),
            closure_captures: Vec::new(),
            closure_self: Vec::new(),
            static_fields: HashMap::new(),
            current_class: Vec::new(),
        }
    }

    fn run(mut self) -> Result<ExecutionResult, RuntimeError> {
        for class in self.classes.values().copied().collect::<Vec<_>>() {
            for field in class
                .fields
                .iter()
                .filter(|field| field.is_static && !field.is_getter)
            {
                let value = match &field.initializer {
                    Some(expression) => self.evaluate_in_class(&class.name.text, expression)?,
                    None => Value::Null,
                };
                self.static_fields.insert(
                    format!("{}::{}", class.name.text, field.name.text),
                    Slot {
                        value,
                        mutable: field.binding == BindingKind::Mutable,
                    },
                );
            }
        }
        let result = self.call_function("main", Vec::new())?;
        let result = match result {
            Value::Future(result) => result.as_ref().clone()?,
            value => value,
        };
        let Value::Int(exit_code) = result else {
            return Err(RuntimeError::new("`main` did not return an `int`"));
        };
        Ok(ExecutionResult {
            exit_code,
            output: self.output,
        })
    }

    fn evaluate_in_class(
        &mut self,
        class_name: &str,
        expression: &Expression,
    ) -> Result<Value, RuntimeError> {
        self.current_class.push(Some(class_name.to_owned()));
        let result = self.evaluate(expression);
        self.current_class.pop();
        result
    }

    fn call_function(&mut self, name: &str, arguments: Vec<Value>) -> Result<Value, RuntimeError> {
        self.call_function_with_captures(name, arguments, Vec::new())
    }

    fn call_function_with_captures(
        &mut self,
        name: &str,
        arguments: Vec<Value>,
        captures: Vec<Value>,
    ) -> Result<Value, RuntimeError> {
        if name == "httpGet" {
            let Some(Value::String(url)) = arguments.first() else {
                return Err(RuntimeError::new("httpGet requires a String URL"));
            };
            let result = interpreter_http_get(url).map(Value::String);
            return Ok(Value::Future(Rc::new(result)));
        }
        if name == "httpGetResponse" {
            let Some(Value::String(url)) = arguments.first() else {
                return Err(RuntimeError::new("httpGetResponse requires a String URL"));
            };
            let result = interpreter_http_get_response(url).map(|response| Value::HttpResponse {
                status_code: response.0,
                headers: response.1,
                body: response.2,
            });
            return Ok(Value::Future(Rc::new(result)));
        }
        if name == "httpPost" {
            let [
                Value::String(url),
                Value::String(body),
                Value::String(content_type),
            ] = arguments.as_slice()
            else {
                return Err(RuntimeError::new(
                    "httpPost requires url, body and contentType Strings",
                ));
            };
            let result = interpreter_http_request("POST", url, Some(body), Some(content_type)).map(
                |response| Value::HttpResponse {
                    status_code: response.0,
                    headers: response.1,
                    body: response.2,
                },
            );
            return Ok(Value::Future(Rc::new(result)));
        }
        if name == "unimplemented" {
            return Err(RuntimeError::typed("UnimplementedError", "unimplemented"));
        }
        if name.starts_with("math") {
            let Some(Value::Double(first)) = arguments.first() else {
                return Err(RuntimeError::new(format!("`{name}` requires a double")));
            };
            let value = match name {
                "mathSqrt" => first.sqrt(),
                "mathExp" => first.exp(),
                "mathLog" => first.ln(),
                "mathSin" => first.sin(),
                "mathCos" => first.cos(),
                "mathFloor" => first.floor(),
                "mathCeil" => first.ceil(),
                "mathAbs" => first.abs(),
                "mathPow" => {
                    let Some(Value::Double(exponent)) = arguments.get(1) else {
                        return Err(RuntimeError::new("`mathPow` requires two doubles"));
                    };
                    first.powf(*exponent)
                }
                _ => return Err(RuntimeError::new(format!("unknown math builtin `{name}`"))),
            };
            return Ok(Value::Double(value));
        }
        if name == "now" {
            let millis = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_millis() as i64)
                .unwrap_or(0);
            return Ok(Value::Int(millis));
        }
        if name == "sleep" {
            let Some(Value::Int(millis)) = arguments.first() else {
                return Err(RuntimeError::new("`sleep` requires one int"));
            };
            if *millis > 0 {
                std::thread::sleep(std::time::Duration::from_millis(*millis as u64));
            }
            return Ok(Value::Void);
        }
        if name == "getenv" {
            let Some(Value::String(name)) = arguments.first() else {
                return Err(RuntimeError::new("`getenv` requires one String"));
            };
            return Ok(Value::String(
                std::env::var(name).unwrap_or_default(),
            ));
        }
        if name == "mkdir" {
            let Some(Value::String(path)) = arguments.first() else {
                return Err(RuntimeError::new("`mkdir` requires one String"));
            };
            return Ok(Value::Bool(std::fs::create_dir_all(path).is_ok()));
        }
        if name == "removePath" {
            let Some(Value::String(path)) = arguments.first() else {
                return Err(RuntimeError::new("`removePath` requires one String"));
            };
            let ok = std::fs::metadata(path)
                .map(|item| item.is_dir())
                .unwrap_or(false)
                .then(|| std::fs::remove_dir_all(path).is_ok())
                .unwrap_or_else(|| std::fs::remove_file(path).is_ok());
            return Ok(Value::Bool(ok));
        }
        if name == "listDir" {
            let Some(Value::String(path)) = arguments.first() else {
                return Err(RuntimeError::new("`listDir` requires one String"));
            };
            let mut names: Vec<String> = Vec::new();
            if let Ok(entries) = std::fs::read_dir(path) {
                for entry in entries.flatten() {
                    names.push(entry.file_name().to_string_lossy().into_owned());
                }
            }
            names.sort();
            return Ok(Value::List(
                names.into_iter().map(Value::String).collect(),
            ));
        }
        if name == "argv" {
            return Ok(Value::List(
                std::env::args().map(Value::String).collect(),
            ));
        }
        if name == "exit" {
            let Some(Value::Int(code)) = arguments.first() else {
                return Err(RuntimeError::new("`exit` requires one int"));
            };
            // The interpreter buffers `print` output and the CLI writes it after
            // the run finishes, so anything already printed must be flushed here
            // or `exit(7)` would silently drop it (the native backend streams it).
            use std::io::Write;
            let mut stdout = std::io::stdout();
            let _ = stdout.write_all(self.output.as_bytes());
            let _ = stdout.flush();
            std::process::exit(*code as i32);
        }
        if name == "chr" {
            let Value::Int(code) = arguments
                .first()
                .cloned()
                .ok_or_else(|| RuntimeError::new("`chr` requires one int argument"))?
            else {
                return Err(RuntimeError::new("`chr` requires an int"));
            };
            let value = u32::try_from(code)
                .ok()
                .and_then(char::from_u32)
                .ok_or_else(|| RuntimeError::new("invalid Unicode scalar value"))?;
            return Ok(Value::Char(value));
        }
        if name == "ord" {
            let Value::Char(value) = arguments
                .first()
                .cloned()
                .ok_or_else(|| RuntimeError::new("`ord` requires one char argument"))?
            else {
                return Err(RuntimeError::new("`ord` requires a char"));
            };
            return Ok(Value::Int(value as i64));
        }
        if name == "typeOf" {
            let value = arguments
                .first()
                .ok_or_else(|| RuntimeError::new("`typeOf` requires one argument"))?;
            let name = match value {
                Value::Object(id) => self
                    .objects
                    .get(*id)
                    .map(|value| value.class.clone())
                    .unwrap_or_else(|| "Object".into()),
                Value::String(_) => "String".into(),
                Value::Type(_) => "Type".into(),
                Value::List(_) => "List".into(),
                Value::Array { .. } => "Array".into(),
                Value::Iterator { .. } => "Iterator".into(),
                Value::Generator(state) => {
                    if state.borrow().function.mode == FunctionMode::AsyncGenerator {
                        "Stream".into()
                    } else {
                        "Iterable".into()
                    }
                }
                Value::Future(_) => "Future".into(),
                Value::Duration(_) => "Duration".into(),
                Value::AtomicInt(_) => "AtomicInt".into(),
                Value::HttpResponse { .. } => "HttpResponse".into(),
                Value::Set(_) => "Set".into(),
                Value::Map(_) => "Map".into(),
                Value::Function(_) | Value::Closure { .. } => "Function".into(),
                Value::Cell(_) => "Object".into(),
                Value::TypedException { class, .. } => class.clone(),
                Value::File(_) => "File".into(),
                Value::IoOption { class, .. } => class.clone(),
                Value::Stdout => "Stdout".into(),
                Value::Stderr => "Stderr".into(),
                Value::Stdin => "Stdin".into(),
                Value::Int(_) => "int".into(),
                Value::Double(_) => "double".into(),
                Value::Bool(_) => "bool".into(),
                Value::Char(_) => "char".into(),
                Value::Null => "null".into(),
                Value::Void => "void".into(),
            };
            return Ok(Value::Type(name));
        }
        if name == "isSubClass" {
            if arguments.len() != 2 {
                return Err(RuntimeError::new(
                    "`isSubClass` requires two Type arguments",
                ));
            }
            let (Value::Type(mut child), Value::Type(parent)) =
                (arguments[0].clone(), arguments[1].clone())
            else {
                return Err(RuntimeError::new("`isSubClass` requires Type arguments"));
            };
            loop {
                if child == parent {
                    return Ok(Value::Bool(true));
                }
                let Some(class) = self.classes.get(child.as_str()) else {
                    return Ok(Value::Bool(parent == "Object" && child == "String"));
                };
                let Some(superclass) = &class.superclass else {
                    return Ok(Value::Bool(parent == "Object"));
                };
                child = superclass.name.text.clone();
            }
        }
        if name == "identical" {
            if arguments.len() != 2 {
                return Err(RuntimeError::new("`identical` requires two arguments"));
            }
            return Ok(Value::Bool(arguments[0] == arguments[1]));
        }
        if name == "print" {
            let value = arguments
                .into_iter()
                .next()
                .ok_or_else(|| RuntimeError::new("`print` requires one argument"))?;
            let text = match value {
                Value::Object(id) if self.has_instance_method(id, "toString") => {
                    self.call_method(id, "toString", vec![])?.to_string()
                }
                Value::Object(id) => self
                    .objects
                    .get(id)
                    .map(|object| format!("{}#{}", object.class, id))
                    .unwrap_or_else(|| "Object".into()),
                other => other.to_string(),
            };
            self.output.push_str(&text);
            self.output.push('\n');
            return Ok(Value::Void);
        }
        let function = *self
            .functions
            .get(name)
            .ok_or_else(|| RuntimeError::new(format!("undefined function `{name}`")))?;
        if arguments.len() != function.parameters.len() {
            return Err(RuntimeError::new(format!(
                "function `{name}` received the wrong number of arguments"
            )));
        }
        let closure_self = if function.is_closure {
            Some(Value::Closure {
                function: name.to_owned(),
                captures: captures.clone(),
            })
        } else {
            None
        };
        if matches!(
            function.mode,
            FunctionMode::SyncGenerator | FunctionMode::AsyncGenerator
        ) {
            let mut scope = HashMap::new();
            for (parameter, value) in function.parameters.iter().zip(arguments) {
                scope.insert(
                    parameter.name.text.clone(),
                    Slot {
                        value,
                        mutable: true,
                    },
                );
            }
            return Ok(self.create_generator_value(function, scope, captures, closure_self));
        }
        let closure_self = if function.is_closure {
            Some(Value::Closure {
                function: name.to_owned(),
                captures: captures.clone(),
            })
        } else {
            None
        };
        self.closure_captures.push(captures);
        self.closure_self.push(closure_self);
        self.push_scope();
        for (parameter, value) in function.parameters.iter().zip(arguments) {
            self.define(&parameter.name.text, value, true)?;
        }
        let flow = self.execute_block_contents(&function.body);
        self.pop_scope();
        self.closure_captures.pop();
        self.closure_self.pop();
        let result = flow.and_then(|flow| match flow {
            Flow::Return(value) => Ok(value),
            Flow::Continue => Ok(Value::Void),
            Flow::LoopContinue => Err(RuntimeError::new("`continue` escaped a function")),
            Flow::Break => Err(RuntimeError::new("`break` escaped a function")),
        });
        if function.mode == FunctionMode::Async {
            Ok(Value::Future(Rc::new(result)))
        } else {
            result
        }
    }

    fn create_generator_value(
        &self,
        function: &FunctionDeclaration,
        scope: HashMap<String, Slot>,
        captures: Vec<Value>,
        closure_self: Option<Value>,
    ) -> Value {
        Value::Generator(Rc::new(RefCell::new(GeneratorState {
            function: function.clone(),
            scopes: vec![scope],
            frames: vec![GeneratorFrame::Block {
                block: function.body.clone(),
                index: 0,
                owns_scope: false,
            }],
            current: None,
            completed: false,
            captures,
            closure_self,
        })))
    }

    fn execute_for_each(&mut self, statement: &ForEachStatement) -> Result<Flow, RuntimeError> {
        let source = self.evaluate(&statement.iterable)?;
        match source {
            Value::Generator(state) => loop {
                if !self.generator_move_next(&state)? {
                    break Ok(Flow::Continue);
                }
                let current = state
                    .borrow()
                    .current
                    .clone()
                    .ok_or_else(|| RuntimeError::new("generator did not publish current"))?;
                self.push_scope();
                self.define(&statement.variable.text, current, false)?;
                let flow = self.execute_block_contents(&statement.body);
                self.pop_scope();
                match flow {
                    Ok(Flow::Continue) | Ok(Flow::LoopContinue) => {}
                    Ok(Flow::Break) => {
                        self.generator_close(&state)?;
                        break Ok(Flow::Continue);
                    }
                    Ok(flow @ Flow::Return(_)) => {
                        self.generator_close(&state)?;
                        break Ok(flow);
                    }
                    Err(error) => {
                        if let Err(close_error) = self.generator_close(&state) {
                            break Err(close_error);
                        }
                        break Err(error);
                    }
                }
            },
            Value::List(values) | Value::Set(values) => {
                for current in values {
                    self.push_scope();
                    self.define(&statement.variable.text, current, false)?;
                    let flow = self.execute_block_contents(&statement.body);
                    self.pop_scope();
                    match flow? {
                        Flow::Continue | Flow::LoopContinue => {}
                        Flow::Break => return Ok(Flow::Continue),
                        flow @ Flow::Return(_) => return Ok(flow),
                    }
                }
                Ok(Flow::Continue)
            }
            Value::String(value) => {
                for current in value.chars().map(Value::Char) {
                    self.push_scope();
                    self.define(&statement.variable.text, current, false)?;
                    let flow = self.execute_block_contents(&statement.body);
                    self.pop_scope();
                    match flow? {
                        Flow::Continue | Flow::LoopContinue => {}
                        Flow::Break => return Ok(Flow::Continue),
                        flow @ Flow::Return(_) => return Ok(flow),
                    }
                }
                Ok(Flow::Continue)
            }
            _ => Err(RuntimeError::new("for-in source is not iterable")),
        }
    }

    fn generator_move_next(
        &mut self,
        generator: &Rc<RefCell<GeneratorState>>,
    ) -> Result<bool, RuntimeError> {
        let (mut frames, mut generator_scopes, captures, closure_self, completed) = {
            let mut state = generator.borrow_mut();
            (
                std::mem::take(&mut state.frames),
                std::mem::take(&mut state.scopes),
                state.captures.clone(),
                state.closure_self.clone(),
                state.completed,
            )
        };
        if completed {
            let mut state = generator.borrow_mut();
            state.frames = frames;
            state.scopes = generator_scopes;
            state.current = None;
            return Ok(false);
        }

        std::mem::swap(&mut self.scopes, &mut generator_scopes);
        self.closure_captures.push(captures);
        self.closure_self.push(closure_self);
        let result = loop {
            match self.resume_generator(&mut frames) {
                Ok(result) => break Ok(result),
                Err(error) => match self.handle_generator_error(&mut frames, error) {
                    Ok(true) => continue,
                    Ok(false) => unreachable!("an unhandled generator error must be returned"),
                    Err(error) => break Err(error),
                },
            }
        };
        self.closure_self.pop();
        self.closure_captures.pop();
        std::mem::swap(&mut self.scopes, &mut generator_scopes);

        let mut state = generator.borrow_mut();
        state.frames = frames;
        state.scopes = generator_scopes;
        match result {
            Ok(Some(value)) => {
                state.current = Some(value);
                Ok(true)
            }
            Ok(None) => {
                state.current = None;
                state.completed = true;
                Ok(false)
            }
            Err(error) => {
                state.current = None;
                state.completed = true;
                Err(error)
            }
        }
    }

    fn resume_generator(
        &mut self,
        frames: &mut Vec<GeneratorFrame>,
    ) -> Result<Option<Value>, RuntimeError> {
        while let Some(frame) = frames.pop() {
            match frame {
                GeneratorFrame::Block {
                    block,
                    index,
                    owns_scope,
                } => {
                    if index >= block.statements.len() {
                        if owns_scope {
                            self.pop_scope();
                        }
                        continue;
                    }
                    frames.push(GeneratorFrame::Block {
                        block: block.clone(),
                        index: index + 1,
                        owns_scope,
                    });
                    match &block.statements[index] {
                        Statement::Yield(statement) => {
                            return Ok(Some(self.evaluate(&statement.value)?));
                        }
                        Statement::Block(child) => {
                            self.push_scope();
                            frames.push(GeneratorFrame::Block {
                                block: child.clone(),
                                index: 0,
                                owns_scope: true,
                            });
                        }
                        Statement::If(statement) => {
                            let selected = if self.evaluate_bool(&statement.condition)? {
                                Some(statement.then_branch.clone())
                            } else {
                                statement
                                    .else_branch
                                    .as_deref()
                                    .and_then(|branch| match branch {
                                        Statement::Block(block) => Some(block.clone()),
                                        _ => None,
                                    })
                            };
                            if let Some(selected) = selected {
                                self.push_scope();
                                frames.push(GeneratorFrame::Block {
                                    block: selected,
                                    index: 0,
                                    owns_scope: true,
                                });
                            }
                        }
                        Statement::When(statement) => frames.push(GeneratorFrame::When {
                            statement: statement.clone(),
                            phase: LoopPhase::Condition,
                        }),
                        Statement::For(statement) => {
                            self.push_scope();
                            frames.push(GeneratorFrame::For {
                                statement: statement.clone(),
                                phase: ForPhase::Initialize,
                            });
                        }
                        Statement::Break(_) => {
                            self.break_generator_loop(frames)?;
                        }
                        Statement::Continue(_) => {
                            self.continue_generator_loop(frames)?;
                        }
                        Statement::Return(_) => {
                            self.close_generator_frames(frames)?;
                            return Ok(None);
                        }
                        Statement::ForEach(statement) => {
                            let source = self.evaluate(&statement.iterable)?;
                            frames.push(GeneratorFrame::ForEach {
                                statement: statement.clone(),
                                source,
                                index: 0,
                            });
                        }
                        Statement::Try(statement) => {
                            frames.push(GeneratorFrame::Try {
                                catches: statement.catches.clone(),
                                finalizer: statement.finalizer.clone(),
                            });
                            self.push_scope();
                            frames.push(GeneratorFrame::Block {
                                block: statement.body.clone(),
                                index: 0,
                                owns_scope: true,
                            });
                        }
                        other => match self.execute_statement(other)? {
                            Flow::Continue => {}
                            Flow::LoopContinue => self.continue_generator_loop(frames)?,
                            Flow::Break => self.break_generator_loop(frames)?,
                            Flow::Return(_) => {
                                self.close_generator_frames(frames)?;
                                return Ok(None);
                            }
                        },
                    }
                }
                GeneratorFrame::When { statement, phase } => match phase {
                    LoopPhase::Condition => {
                        if self.evaluate_bool(&statement.condition)? {
                            frames.push(GeneratorFrame::When {
                                statement: statement.clone(),
                                phase: LoopPhase::Body,
                            });
                            self.push_scope();
                            frames.push(GeneratorFrame::Block {
                                block: statement.body.clone(),
                                index: 0,
                                owns_scope: true,
                            });
                        }
                    }
                    LoopPhase::Body => frames.push(GeneratorFrame::When {
                        statement,
                        phase: LoopPhase::Condition,
                    }),
                },
                GeneratorFrame::For { statement, phase } => match phase {
                    ForPhase::Initialize => {
                        if let Some(initializer) = &statement.initializer {
                            self.execute_statement(initializer)?;
                        }
                        frames.push(GeneratorFrame::For {
                            statement,
                            phase: ForPhase::Condition,
                        });
                    }
                    ForPhase::Condition => {
                        let proceed = statement
                            .condition
                            .as_ref()
                            .map(|condition| self.evaluate_bool(condition))
                            .transpose()?
                            .unwrap_or(true);
                        if proceed {
                            frames.push(GeneratorFrame::For {
                                statement: statement.clone(),
                                phase: ForPhase::Body,
                            });
                            self.push_scope();
                            frames.push(GeneratorFrame::Block {
                                block: statement.body.clone(),
                                index: 0,
                                owns_scope: true,
                            });
                        } else {
                            self.pop_scope();
                        }
                    }
                    ForPhase::Body => frames.push(GeneratorFrame::For {
                        statement,
                        phase: ForPhase::Increment,
                    }),
                    ForPhase::Increment => {
                        if let Some(increment) = &statement.increment {
                            self.evaluate(increment)?;
                        }
                        frames.push(GeneratorFrame::For {
                            statement,
                            phase: ForPhase::Condition,
                        });
                    }
                },
                GeneratorFrame::ForEach {
                    statement,
                    source,
                    index,
                } => {
                    let current = match &source {
                        Value::Generator(state) => {
                            if self.generator_move_next(state)? {
                                state.borrow().current.clone()
                            } else {
                                None
                            }
                        }
                        Value::List(values) | Value::Set(values) => values.get(index).cloned(),
                        Value::String(value) => value.chars().nth(index).map(Value::Char),
                        _ => {
                            return Err(RuntimeError::new("for-in source is not iterable"));
                        }
                    };
                    if let Some(current) = current {
                        frames.push(GeneratorFrame::ForEach {
                            statement: statement.clone(),
                            source,
                            index: index + 1,
                        });
                        self.push_scope();
                        self.define(&statement.variable.text, current, false)?;
                        frames.push(GeneratorFrame::Block {
                            block: statement.body.clone(),
                            index: 0,
                            owns_scope: true,
                        });
                    }
                }
                GeneratorFrame::Try { finalizer, .. } => {
                    if let Some(finalizer) = finalizer {
                        match self.execute_block(&finalizer)? {
                            Flow::Continue => {}
                            Flow::LoopContinue => {
                                return Err(RuntimeError::new(
                                    "continue cannot escape a generator finalizer",
                                ));
                            }
                            Flow::Return(_) => {
                                self.close_generator_frames(frames)?;
                                return Ok(None);
                            }
                            Flow::Break => self.break_generator_loop(frames)?,
                        }
                    }
                }
            }
        }
        Ok(None)
    }

    fn runtime_error_matches_clause(&self, error: &RuntimeError, clause: &CatchClause) -> bool {
        let Some(expected) = &clause.exception_type else {
            return true;
        };
        match error.value.as_ref() {
            Some(Value::TypedException { class, .. }) => {
                self.is_runtime_subclass(class, &expected.name.text)
            }
            Some(Value::Object(id)) => self
                .objects
                .get(*id)
                .is_some_and(|object| self.is_runtime_subclass(&object.class, &expected.name.text)),
            Some(Value::String(_)) => expected.name.text == "String",
            _ => false,
        }
    }

    /// Unwind a suspended generator to the nearest matching catch. Finalizers
    /// belonging to skipped try frames run while unwinding. If a catch is
    /// found, its body is installed as the next resumable block.
    fn handle_generator_error(
        &mut self,
        frames: &mut Vec<GeneratorFrame>,
        error: RuntimeError,
    ) -> Result<bool, RuntimeError> {
        while let Some(frame) = frames.pop() {
            match frame {
                GeneratorFrame::Block {
                    owns_scope: true, ..
                }
                | GeneratorFrame::For { .. } => {
                    if !self.scopes.is_empty() {
                        self.pop_scope();
                    }
                }
                GeneratorFrame::ForEach { source, .. } => {
                    if let Value::Generator(generator) = source {
                        self.generator_close(&generator)?;
                    }
                }
                GeneratorFrame::Try { catches, finalizer } => {
                    if let Some(clause) = catches
                        .iter()
                        .find(|clause| self.runtime_error_matches_clause(&error, clause))
                        .cloned()
                    {
                        // The finalizer remains active across yields in the catch body.
                        frames.push(GeneratorFrame::Try {
                            catches: Vec::new(),
                            finalizer,
                        });
                        self.push_scope();
                        let value = error
                            .value
                            .clone()
                            .unwrap_or_else(|| Value::String(error.message.clone()));
                        self.define(&clause.name.text, value, false)?;
                        frames.push(GeneratorFrame::Block {
                            block: clause.body,
                            index: 0,
                            owns_scope: true,
                        });
                        return Ok(true);
                    }
                    if let Some(finalizer) = finalizer {
                        match self.execute_block(&finalizer)? {
                            Flow::Continue => {}
                            Flow::Return(_) | Flow::Break | Flow::LoopContinue => {
                                return Err(RuntimeError::new(
                                    "control flow cannot escape a generator finalizer",
                                ));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        Err(error)
    }

    fn continue_generator_loop(
        &mut self,
        frames: &mut Vec<GeneratorFrame>,
    ) -> Result<(), RuntimeError> {
        while let Some(frame) = frames.pop() {
            match frame {
                GeneratorFrame::Block {
                    owns_scope: true, ..
                } => self.pop_scope(),
                GeneratorFrame::When { statement, .. } => {
                    frames.push(GeneratorFrame::When {
                        statement,
                        phase: LoopPhase::Condition,
                    });
                    return Ok(());
                }
                GeneratorFrame::For { statement, .. } => {
                    frames.push(GeneratorFrame::For {
                        statement,
                        phase: ForPhase::Increment,
                    });
                    return Ok(());
                }
                GeneratorFrame::ForEach {
                    statement,
                    source,
                    index,
                } => {
                    frames.push(GeneratorFrame::ForEach {
                        statement,
                        source,
                        index,
                    });
                    return Ok(());
                }
                GeneratorFrame::Try { finalizer, .. } => {
                    if let Some(finalizer) = finalizer {
                        match self.execute_block(&finalizer)? {
                            Flow::Continue => {}
                            _ => {
                                return Err(RuntimeError::new(
                                    "control flow cannot escape a generator finalizer",
                                ));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        Err(RuntimeError::new("continue escaped a generator loop"))
    }

    fn break_generator_loop(
        &mut self,
        frames: &mut Vec<GeneratorFrame>,
    ) -> Result<(), RuntimeError> {
        while let Some(frame) = frames.pop() {
            match frame {
                GeneratorFrame::Block {
                    owns_scope: true, ..
                } => self.pop_scope(),
                GeneratorFrame::When { .. } => return Ok(()),
                GeneratorFrame::For { .. } => {
                    self.pop_scope();
                    return Ok(());
                }
                GeneratorFrame::ForEach { .. } => return Ok(()),
                GeneratorFrame::Try { finalizer, .. } => {
                    if let Some(finalizer) = finalizer {
                        match self.execute_block(&finalizer)? {
                            Flow::Continue => {}
                            Flow::LoopContinue => {
                                return Err(RuntimeError::new(
                                    "continue cannot escape a generator finalizer",
                                ));
                            }
                            Flow::Return(_) => {
                                self.close_generator_frames(frames)?;
                                return Ok(());
                            }
                            Flow::Break => {}
                        }
                    }
                }
                _ => {}
            }
        }
        Err(RuntimeError::new("break escaped a generator loop"))
    }

    fn close_generator_frames(
        &mut self,
        frames: &mut Vec<GeneratorFrame>,
    ) -> Result<(), RuntimeError> {
        while let Some(frame) = frames.pop() {
            match frame {
                GeneratorFrame::Block {
                    owns_scope: true, ..
                }
                | GeneratorFrame::For { .. } => {
                    if !self.scopes.is_empty() {
                        self.pop_scope();
                    }
                }
                GeneratorFrame::Try { finalizer, .. } => {
                    if let Some(finalizer) = finalizer {
                        match self.execute_block(&finalizer)? {
                            Flow::Continue => {}
                            Flow::Return(_) | Flow::Break | Flow::LoopContinue => {
                                return Err(RuntimeError::new(
                                    "control flow cannot escape a generator finalizer",
                                ));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn generator_close(
        &mut self,
        generator: &Rc<RefCell<GeneratorState>>,
    ) -> Result<(), RuntimeError> {
        let (mut frames, mut generator_scopes, captures, closure_self, completed) = {
            let mut state = generator.borrow_mut();
            (
                std::mem::take(&mut state.frames),
                std::mem::take(&mut state.scopes),
                state.captures.clone(),
                state.closure_self.clone(),
                state.completed,
            )
        };
        if completed {
            let mut state = generator.borrow_mut();
            state.frames = frames;
            state.scopes = generator_scopes;
            return Ok(());
        }
        std::mem::swap(&mut self.scopes, &mut generator_scopes);
        self.closure_captures.push(captures);
        self.closure_self.push(closure_self);
        let result = self.close_generator_frames(&mut frames);
        self.closure_self.pop();
        self.closure_captures.pop();
        std::mem::swap(&mut self.scopes, &mut generator_scopes);

        let mut state = generator.borrow_mut();
        state.frames = frames;
        state.scopes = generator_scopes;
        state.current = None;
        state.completed = true;
        result
    }

    fn execute_parallel(&mut self, statement: &ParallelStatement) -> Result<Flow, RuntimeError> {
        let mut completed = std::collections::HashSet::new();
        let mut remaining: Vec<usize> = (0..statement.sections.len()).collect();
        while !remaining.is_empty() {
            let position = remaining
                .iter()
                .position(|index| {
                    statement.sections[*index]
                        .delays
                        .iter()
                        .all(|delay| completed.contains(&delay.text))
                })
                .ok_or_else(|| {
                    RuntimeError::new("parallel deadlock: no section has satisfied delays")
                })?;
            let index = remaining.remove(position);
            let section = &statement.sections[index];
            let flow = self.execute_block(&section.body)?;
            if !matches!(flow, Flow::Continue) {
                return Err(RuntimeError::new(
                    "control flow cannot escape a parallel section",
                ));
            }
            collect_completed_signals(&section.body, &mut completed);
        }
        Ok(Flow::Continue)
    }

    fn execute_block(&mut self, block: &Block) -> Result<Flow, RuntimeError> {
        self.push_scope();
        let flow = self.execute_block_contents(block);
        self.pop_scope();
        flow
    }

    fn execute_block_contents(&mut self, block: &Block) -> Result<Flow, RuntimeError> {
        for statement in &block.statements {
            let flow = self.execute_statement(statement)?;
            if !matches!(flow, Flow::Continue) {
                return Ok(flow);
            }
        }
        Ok(Flow::Continue)
    }

    }

