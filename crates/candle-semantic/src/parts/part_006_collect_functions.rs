impl Checker {fn collect_functions(&mut self, unit: &CompilationUnit) {
        for declaration in &unit.declarations {
            let Declaration::Function(function) = declaration else {
                continue;
            };
            self.type_parameters.push(
                function
                    .type_parameters
                    .iter()
                    .map(|p| (p.text.clone(), Type::TypeParameter(p.text.clone())))
                    .collect(),
            );
            let return_type = self.resolve_type(&function.return_type);
            let parameters = function
                .parameters
                .iter()
                .map(|parameter| self.resolve_type(&parameter.ty))
                .collect();
            self.type_parameters.pop();
            if let Some(previous) = self.functions.get(&function.name.text) {
                let diagnostic = Diagnostic::error(
                    "S0001",
                    function.name.span,
                    format!("function `{}` is already declared", function.name.text),
                );
                self.diagnostics.push(if previous.builtin {
                    diagnostic.with_primary_message("this name is reserved by a builtin function")
                } else {
                    diagnostic.with_secondary(previous.span, "first declaration is here")
                });
                continue;
            }
            self.functions.insert(
                function.name.text.clone(),
                FunctionInfo {
                    return_type,
                    parameters,
                    span: function.name.span,
                    builtin: false,
                    is_static: false,
                    visibility: Visibility::Public,
                    owner: None,
                    is_operator: false,
                },
            );
        }
    }

    fn check_entry_point(&mut self, unit_span: Span) {
        match self.functions.get("main") {
            Some(main) if !main.builtin => {
                let valid_return = main.return_type == Type::Int
                    || main.return_type == Type::Class("Future".into(), vec![Type::Int])
                    || main.return_type == Type::Class("Future__int".into(), vec![]);
                if !valid_return || !main.parameters.is_empty() {
                    self.diagnostics.push(Diagnostic::error(
                        "S0002",
                        main.span,
                        "entry point must have the signature `int main()` or `Future<int> main() async`",
                    ));
                }
            }
            _ => self.diagnostics.push(Diagnostic::error(
                "S0003",
                unit_span,
                "executable Candle file requires an `int main()` entry point",
            )),
        }
    }

    fn check_function(&mut self, function: &FunctionDeclaration) {
        self.type_parameters.push(
            function
                .type_parameters
                .iter()
                .map(|p| (p.text.clone(), Type::TypeParameter(p.text.clone())))
                .collect(),
        );
        let declared_return = self.resolve_type(&function.return_type);
        self.configure_function_mode(function.mode, &declared_return, function.return_type.span);
        self.scopes.clear();
        self.push_scope();
        for parameter in &function.parameters {
            let ty = self.resolve_type(&parameter.ty);
            self.declare_variable(&parameter.name, ty, true);
        }
        self.check_block_contents(&function.body);
        if matches!(function.mode, FunctionMode::Sync | FunctionMode::Async)
            && self.current_return_type != Type::Void
            && !function.body.statements.is_empty()
            && !block_definitely_returns(&function.body)
        {
            self.diagnostics.push(Diagnostic::error(
                "S0004",
                function.name.span,
                format!(
                    "function `{}` may finish without returning `{}`",
                    function.name.text,
                    self.current_return_type.display()
                ),
            ));
        }
        self.pop_scope();
        self.type_parameters.pop();
    }

    fn configure_function_mode(&mut self, mode: FunctionMode, declared: &Type, span: Span) {
        self.current_function_mode = mode;
        self.current_yield_type = None;
        self.current_return_type = match mode {
            FunctionMode::Sync => declared.clone(),
            FunctionMode::Async => match declared {
                Type::Class(name, arguments) if name == "Future" && arguments.len() == 1 => {
                    arguments[0].clone()
                }
                Type::Class(name, _) if name.starts_with("Future__") => {
                    prelude_mangled_type(name.trim_start_matches("Future__"))
                }
                Type::Error => Type::Error,
                other => {
                    self.diagnostics.push(Diagnostic::error(
                        "S0101",
                        span,
                        format!(
                            "async function must return `Future<T>`, found `{}`",
                            other.display()
                        ),
                    ));
                    Type::Error
                }
            },
            FunctionMode::SyncGenerator => match declared {
                Type::Class(name, arguments) if name == "Iterable" && arguments.len() == 1 => {
                    self.current_yield_type = Some(arguments[0].clone());
                    Type::Void
                }
                Type::Class(name, _) if name.starts_with("Iterable__") => {
                    self.current_yield_type =
                        Some(prelude_mangled_type(name.trim_start_matches("Iterable__")));
                    Type::Void
                }
                Type::Error => Type::Error,
                other => {
                    self.diagnostics.push(Diagnostic::error(
                        "S0102",
                        span,
                        format!(
                            "sync* generator must return `Iterable<T>`, found `{}`",
                            other.display()
                        ),
                    ));
                    Type::Void
                }
            },
            FunctionMode::AsyncGenerator => match declared {
                Type::Class(name, arguments) if name == "Stream" && arguments.len() == 1 => {
                    self.current_yield_type = Some(arguments[0].clone());
                    Type::Void
                }
                Type::Class(name, _) if name.starts_with("Stream__") => {
                    self.current_yield_type =
                        Some(prelude_mangled_type(name.trim_start_matches("Stream__")));
                    Type::Void
                }
                Type::Error => Type::Error,
                other => {
                    self.diagnostics.push(Diagnostic::error(
                        "S0103",
                        span,
                        format!(
                            "async* generator must return `Stream<T>`, found `{}`",
                            other.display()
                        ),
                    ));
                    Type::Void
                }
            },
        };
    }

    fn iterable_element_type(&self, ty: &Type, asynchronous: bool) -> Option<Type> {
        match ty {
            Type::Class(name, arguments)
                if arguments.len() == 1
                    && ((!asynchronous && name == "Iterable")
                        || (asynchronous
                            && matches!(name.as_str(), "Stream" | "AsyncIterable"))) =>
            {
                Some(arguments[0].clone())
            }
            Type::Class(name, arguments)
                if !asynchronous && name == "List" && arguments.len() == 1 =>
            {
                Some(arguments[0].clone())
            }
            Type::Class(name, _) if !asynchronous && name.starts_with("List__") => {
                Some(prelude_mangled_type(name.strip_prefix("List__").unwrap_or(name)))
            }
            Type::Class(name, _) if !asynchronous && name.starts_with("Iterable__") => {
                Some(prelude_mangled_type(name.trim_start_matches("Iterable__")))
            }
            Type::Class(name, _) if asynchronous && name.starts_with("Stream__") => {
                Some(prelude_mangled_type(name.trim_start_matches("Stream__")))
            }
            _ => None,
        }
    }

    fn check_block(&mut self, block: &Block) {
        self.push_scope();
        self.check_block_contents(block);
        self.pop_scope();
    }

    fn check_block_contents(&mut self, block: &Block) {
        for statement in &block.statements {
            self.check_statement(statement);
        }
    }

    fn check_statement(&mut self, statement: &Statement) {
        match statement {
            Statement::Block(block) => self.check_block(block),
            Statement::Variable(variable) => self.check_variable(variable),
            Statement::Expression(statement) => {
                self.check_expression(&statement.expression);
            }
            Statement::If(statement) => {
                self.require_bool(&statement.condition, "if condition");
                self.check_block(&statement.then_branch);
                if let Some(branch) = &statement.else_branch {
                    self.check_statement(branch);
                }
            }
            Statement::When(statement) => {
                self.require_bool(&statement.condition, "when condition");
                self.loop_depth += 1;
                self.check_block(&statement.body);
                self.loop_depth -= 1;
            }
            Statement::For(statement) => {
                self.push_scope();
                if let Some(initializer) = &statement.initializer {
                    self.check_statement(initializer);
                }
                if let Some(condition) = &statement.condition {
                    self.require_bool(condition, "for condition");
                }
                if let Some(increment) = &statement.increment {
                    self.check_expression(increment);
                }
                self.loop_depth += 1;
                self.check_block(&statement.body);
                self.loop_depth -= 1;
                self.pop_scope();
            }
            Statement::ForEach(statement) => {
                if statement.is_async
                    && !matches!(
                        self.current_function_mode,
                        FunctionMode::Async | FunctionMode::AsyncGenerator
                    )
                {
                    self.diagnostics.push(Diagnostic::error(
                        "S0107",
                        statement.span,
                        "`await for` can only be used inside an async or async* function",
                    ));
                }
                let source = self.check_expression(&statement.iterable);
                let element = self.iterable_element_type(&source, statement.is_async)
                    .or_else(|| self.protocol_loop(statement, &source));
                if element.is_none() && source != Type::Error {
                    let expected = if statement.is_async {
                        "Stream<T> or AsyncIterable<T>"
                    } else {
                        "Iterable<T>"
                    };
                    self.diagnostics.push(Diagnostic::error(
                        "S0108",
                        statement.iterable.span(),
                        format!(
                            "{} source must implement {expected}, found `{}`",
                            if statement.is_async {
                                "await for"
                            } else {
                                "for-in"
                            },
                            source.display()
                        ),
                    ));
                }
                let variable_type = self.resolve_type(&statement.variable_type);
                if let Some(element) = &element {
                    self.require_assignable(&variable_type, element, statement.variable.span);
                }
                self.push_scope();
                self.declare_variable(&statement.variable, variable_type, false);
                self.loop_depth += 1;
                self.check_block_contents(&statement.body);
                self.loop_depth -= 1;
                self.pop_scope();
            }
            Statement::Yield(statement) => {
                let actual = self.check_expression(&statement.value);
                match self.current_yield_type.clone() {
                    Some(expected) => {
                        self.require_assignable(&expected, &actual, statement.value.span())
                    }
                    None => self.diagnostics.push(Diagnostic::error(
                        "S0106",
                        statement.span,
                        "`yield` can only be used inside a sync* or async* generator",
                    )),
                }
            }
            Statement::Break(span) => {
                if self.loop_depth == 0 {
                    self.diagnostics.push(Diagnostic::error(
                        "S0010",
                        *span,
                        "`break` can only be used inside a loop",
                    ));
                }
            }
            Statement::Continue(span) => {
                if self.loop_depth == 0 {
                    self.diagnostics.push(Diagnostic::error(
                        "S0110",
                        *span,
                        "`continue` can only be used inside a loop",
                    ));
                }
            }
            Statement::Return(statement) => {
                if self.section_depth > 0 {
                    self.diagnostics.push(Diagnostic::error(
                        "S0097",
                        statement.span,
                        "`return` cannot escape a parallel section",
                    ));
                }
                if matches!(
                    self.current_function_mode,
                    FunctionMode::SyncGenerator | FunctionMode::AsyncGenerator
                ) {
                    if let Some(value) = &statement.value {
                        self.check_expression(value);
                        self.diagnostics.push(Diagnostic::error(
                            "S0109",
                            statement.span,
                            "generator functions can only use `return;` without a value",
                        ));
                    }
                } else {
                    self.check_return(statement)
                }
            }
                        Statement::Throw(statement) => {
                self.check_expression(&statement.value);
            }
            Statement::Parallel(statement) => {
                self.validate_parallel(statement);
                self.parallel_depth += 1;
                self.section_depth += 1;
                let saved_loop_depth = self.loop_depth;
                self.loop_depth = 0;
                for section in &statement.sections {
                    self.check_block(&section.body);
                }
                self.loop_depth = saved_loop_depth;
                self.section_depth -= 1;
                self.parallel_depth -= 1;
            }
            Statement::ParallelFor(statement) => {
                self.section_depth += 1;
                self.push_scope();
                if let Some(initializer) = &statement.initializer {
                    self.check_statement(initializer);
                }
                if let Some(condition) = &statement.condition {
                    self.require_bool(condition, "parallel for condition");
                }
                if let Some(increment) = &statement.increment {
                    self.check_expression(increment);
                }
                self.loop_depth += 1;
                self.check_block(&statement.body);
                self.loop_depth -= 1;
                self.pop_scope();
                self.section_depth -= 1;
            }
            Statement::Signal(statement) => {
                if self.parallel_depth == 0 {
                    self.diagnostics.push(Diagnostic::error(
                        "S0094",
                        statement.span,
                        "`signal` can only be used inside `parallel`",
                    ));
                }
                self.check_block(&statement.body)
            }
            Statement::Try(statement) => {
                self.check_block(&statement.body);
                for clause in &statement.catches {
                    self.push_scope();
                    let catch_type = clause
                        .exception_type
                        .as_ref()
                        .map(|ty| self.resolve_type(ty))
                        .unwrap_or(Type::Error);
                    self.declare_variable(&clause.name, catch_type, false);
                    self.check_block_contents(&clause.body);
                    self.pop_scope();
                }
                if let Some(block) = &statement.finalizer {
                    self.check_block(block);
                }
            }
        }
    }

    fn check_variable(&mut self, variable: &VariableDeclaration) {
        let declared = variable.ty.as_ref().map(|ty| self.resolve_type(ty));
        let initializer = variable
            .initializer
            .as_ref()
            .map(|value| self.check_expression(value));
        if matches!(variable.binding, BindingKind::Inferred) && initializer.is_none() {
            self.diagnostics.push(Diagnostic::error(
                "S0011",
                variable.span,
                "`alias` variable requires an initializer",
            ));
        }
        if matches!(variable.binding, BindingKind::Final | BindingKind::Const)
            && initializer.is_none()
        {
            self.diagnostics.push(Diagnostic::error(
                "S0012",
                variable.span,
                "immutable variable requires an initializer",
            ));
        }
        if let (Some(expected), Some(actual)) = (&declared, &initializer) {
            self.require_assignable(
                expected,
                actual,
                variable.initializer.as_ref().unwrap().span(),
            );
        }
        let ty = declared.or(initializer).unwrap_or(Type::Error);
        if variable.binding == BindingKind::Const {
            if let Some(expression) = &variable.initializer {
                match self.evaluate_constant(expression) {
                    Ok(value) => self.declare_const_variable(&variable.name, ty, value),
                    Err(reason) => {
                        self.diagnostics.push(Diagnostic::error(
                            "S0087",
                            expression.span(),
                            format!("const initializer is not a compile-time constant: {reason}"),
                        ));
                        self.declare_variable(&variable.name, ty, false);
                    }
                }
            } else {
                self.declare_variable(&variable.name, ty, false);
            }
        } else {
            self.declare_variable(
                &variable.name,
                ty,
                matches!(
                    variable.binding,
                    BindingKind::Mutable | BindingKind::Inferred
                ),
            );
        }
    }

    fn check_return(&mut self, statement: &ReturnStatement) {
        match (&self.current_return_type.clone(), &statement.value) {
            (Type::Void, None) => {}
            (Type::Void, Some(value)) => {
                self.check_expression(value);
                self.diagnostics.push(Diagnostic::error(
                    "S0013",
                    value.span(),
                    "void function cannot return a value",
                ));
            }
            (expected, Some(value)) => {
                let actual = self.check_expression(value);
                self.require_assignable(expected, &actual, value.span());
            }
            (expected, None) => self.diagnostics.push(Diagnostic::error(
                "S0014",
                statement.span,
                format!("return value of type `{}` is required", expected.display()),
            )),
        }
    }

    fn can_access(&self, visibility: Visibility, owner: Option<&str>) -> bool {
        visibility == Visibility::Public
            || owner.is_some_and(|owner| self.current_class.as_deref() == Some(owner))
    }

    fn report_private(&mut self, kind: &str, owner: &str, name: &Name) {
        self.diagnostics.push(Diagnostic::error(
            "S0085",
            name.span,
            format!(
                "private {kind} `{owner}.{}` is only accessible within class `{owner}`",
                name.text
            ),
        ));
    }

    fn validate_parallel(&mut self, statement: &ParallelStatement) {
        let mut producers: HashMap<String, usize> = HashMap::new();
        for (index, section) in statement.sections.iter().enumerate() {
            let names: Vec<Name> = section
                .body
                .statements
                .iter()
                .filter_map(|statement| match statement {
                    Statement::Signal(signal) => Some(signal.name.clone()),
                    _ => None,
                })
                .collect();
            let mut nested = Vec::new();
            for child in &section.body.statements {
                collect_nested_signals(child, true, &mut nested);
            }
            for name in nested {
                self.diagnostics.push(Diagnostic::error(
                    "S0099",
                    name.span,
                    "first-stage parallel signals must be direct statements of a section",
                ));
            }
            for name in names {
                if producers.insert(name.text.clone(), index).is_some() {
                    self.diagnostics.push(Diagnostic::error(
                        "S0095",
                        name.span,
                        format!(
                            "signal `{}` is published more than once in this parallel scope",
                            name.text
                        ),
                    ));
                }
            }
        }
        for section in &statement.sections {
            for delay in &section.delays {
                if !producers.contains_key(&delay.text) {
                    self.diagnostics.push(Diagnostic::error(
                        "S0096",
                        delay.span,
                        format!("delay references unknown signal `{}`", delay.text),
                    ));
                }
            }
        }
        let mut done = HashSet::new();
        let mut remaining: HashSet<usize> = (0..statement.sections.len()).collect();
        loop {
            let ready: Vec<_> = remaining
                .iter()
                .copied()
                .filter(|index| {
                    statement.sections[*index]
                        .delays
                        .iter()
                        .all(|delay| done.contains(&delay.text))
                })
                .collect();
            if ready.is_empty() {
                break;
            }
            for index in ready {
                remaining.remove(&index);
                for (name, producer) in &producers {
                    if *producer == index {
                        done.insert(name.clone());
                    }
                }
            }
        }
        if !remaining.is_empty() {
            self.diagnostics.push(Diagnostic::error(
                "S0098",
                statement.span,
                "parallel signal dependency cycle or deadlock",
            ));
        }
    }

    fn report_deprecated(&mut self, kind: &str, owner: &str, name: &Name, info: DeprecationInfo) {
        let suffix = info
            .message
            .as_deref()
            .map(|message| format!(": {message}"))
            .unwrap_or_default();
        self.diagnostics.push(
            Diagnostic::warning(
                "W0001",
                name.span,
                format!("use of deprecated {kind} `{owner}.{}`{suffix}", name.text),
            )
            .with_secondary(info.span, "deprecated declaration is here"),
        );
    }

    }

