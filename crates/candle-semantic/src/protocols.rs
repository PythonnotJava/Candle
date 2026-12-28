//! Resolve protocol sugar once, before the interpreter and CIR diverge.
//! Keys identify AST nodes during check_and_lower only. We borrow the same
//! tree mutably immediately after checking it and rewrite bottom-up. No
//! pointer is dereferenced. Spans alone would collide for monomorphizations.
use super::*;

#[derive(Default)]
pub(super) struct Plans {
    calls: HashMap<*const Expression, Call>,
    values: HashMap<*const Expression, Wrap>,
    loops: HashMap<*const ForEachStatement, Loop>,
    sequence: usize,
}

enum Call {
    Invoke,
    Function(&'static str),
    Member(&'static str),
}
enum Wrap {
    Method(&'static str),
    Format,
    Property(&'static str),
}
enum Loop {
    Iterable,
    Cursor(&'static str),
    Nullable,
}

impl Checker {
    pub(super) fn protocol_text(&mut self, expr: &Expression, ty: &Type, formatted: bool) -> bool {
        let op = if formatted && self.magic_method(ty, "__format__").is_some() {
            Wrap::Format
        } else if self.magic_method(ty, "__str__").is_some() {
            Wrap::Method("__str__")
        } else {
            return false;
        };
        self.protocols.values.insert(expr, op);
        true
    }

    pub(super) fn protocol_property(
        &mut self,
        expr: &Expression,
        ty: &Type,
        member: &str,
    ) -> Option<Type> {
        let method = match member {
            "length" => "__len__",
            "hashCode" => "__hash__",
            _ => return None,
        };
        let info = self.magic_method(ty, method)?;
        self.protocols.values.insert(expr, Wrap::Property(method));
        Some(info.return_type)
    }

    pub(super) fn protocol_callable(
        &mut self,
        callee: &Expression,
        ty: &Type,
        args: &[Expression],
        span: Span,
    ) -> Option<Type> {
        let info = self.magic_method(ty, "__call__")?;
        self.check_arguments("__call__", &info, args, span);
        self.protocols.calls.insert(callee, Call::Invoke);
        Some(info.return_type)
    }

    pub(super) fn protocol_member(
        &mut self,
        callee: &Expression,
        ty: &Type,
        member: &str,
        args: &[Expression],
        span: Span,
    ) -> Option<Type> {
        if let Type::Class(class, _) = ty {
            if let Some(field) = self.lookup_field_in_hierarchy(class, member) {
                if !field.is_static && self.can_access(field.visibility, field.owner.as_deref()) {
                    return self.protocol_callable(callee, &field.ty, args, span);
                }
            }
        }
        let method = match member {
            "contains" => "__contains__",
            "toString" => "__str__",
            "iterator" => "__iter__",
            "moveNext" | "next" => "__next__",
            "toInt" => "__int__",
            "toDouble" => "__double__",
            "toBool" => "__bool__",
            "format" => "__format__",
            "repr" => "__repr__",
            _ => return None,
        };
        let info = self.magic_method(ty, method)?;
        if member == "moveNext" && info.return_type != Type::Bool {
            return None;
        }
        self.check_arguments(method, &info, args, span);
        self.protocols.calls.insert(callee, Call::Member(method));
        Some(info.return_type)
    }

    pub(super) fn protocol_intrinsic(
        &mut self,
        callee: &Expression,
        name: &Name,
        args: &[Expression],
        span: Span,
    ) -> Option<Type> {
        let method = match name.text.as_str() {
            "len" => "__len__",
            "contains" => "__contains__",
            "int" => "__int__",
            "double" => "__double__",
            "bool" => "__bool__",
            "str" | "String" => "__str__",
            "repr" => "__repr__",
            "hash" => "__hash__",
            "iter" => "__iter__",
            "next" => "__next__",
            "format" | magic::FORMAT_INTERPOLATION => "__format__",
            _ => return None,
        };
        if self.lookup_variable_optional(name).is_some()
            || self.functions.contains_key(&name.text)
            || (self.classes.contains_key(&name.text) && name.text != "String")
        {
            return None;
        }
        let (obj, rest) = args.split_first()?;
        let ty = self.check_expression(obj);
        let Some(info) = self.magic_method(&ty, method) else {
            for arg in rest {
                self.check_expression(arg);
            }
            self.diagnostics.push(Diagnostic::error(
                "S0090",
                span,
                format!(
                    "{} requires @operator {method} on `{}`",
                    name.text,
                    ty.display()
                ),
            ));
            return Some(Type::Error);
        };
        self.check_arguments(method, &info, rest, span);
        self.protocols.calls.insert(callee, Call::Function(method));
        Some(info.return_type)
    }

    pub(super) fn protocol_loop(&mut self, s: &ForEachStatement, source: &Type) -> Option<Type> {
        if s.is_async {
            return None;
        }
        let iter = self.magic_method(source, "__iter__")?.return_type;
        if let Some(el) = self.iterable_element_type(&iter, false) {
            self.protocols.loops.insert(s, Loop::Iterable);
            return Some(el);
        }
        let Type::Class(ref cursor, _) = iter else {
            return None;
        };
        let (next, ty) = if let Some(m) = self.magic_method(&iter, "__next__") {
            ("__next__", m.return_type)
        } else {
            let m = self.lookup_method_in_hierarchy(cursor, "moveNext")?;
            if m.is_static || !m.parameters.is_empty() || m.visibility != Visibility::Public {
                return None;
            }
            ("moveNext", m.return_type)
        };
        match ty {
            Type::Bool => {
                let current = self.lookup_field_in_hierarchy(cursor, "current")?;
                if current.is_static || current.visibility != Visibility::Public {
                    return None;
                }
                self.protocols.loops.insert(s, Loop::Cursor(next));
                Some(current.ty)
            }
            Type::Nullable(element) if next == "__next__" => {
                self.protocols.loops.insert(s, Loop::Nullable);
                Some(*element)
            }
            _ => None,
        }
    }
}

fn take(e: &mut Expression) -> Expression {
    std::mem::replace(e, Expression::Null { span: e.span() })
}
fn member(object: Expression, name: &str, span: Span) -> Expression {
    Expression::Member {
        object: Box::new(object),
        member: Name {
            text: name.into(),
            span,
        },
        span,
    }
}
fn call(obj: Expression, name: &str, arguments: Vec<Expression>, span: Span) -> Expression {
    Expression::Call {
        callee: Box::new(member(obj, name, span)),
        arguments,
        span,
    }
}
fn local(name: Name, ty: Option<TypeRef>, value: Expression) -> Statement {
    let span = name.span;
    Statement::Variable(VariableDeclaration {
        binding: BindingKind::Final,
        ty,
        name,
        initializer: Some(value),
        span,
    })
}

impl Plans {
    pub(super) fn apply(mut self, unit: &mut CompilationUnit) {
        if self.values.is_empty() && self.calls.is_empty() && self.loops.is_empty() {
            return;
        }
        for d in &mut unit.declarations {
            let (fields, methods) = match d {
                Declaration::Function(f) => {
                    self.block(&mut f.body);
                    continue;
                }
                Declaration::Class(c) => {
                    for ctor in &mut c.constructors {
                        if let Some(args) = &mut ctor.super_arguments {
                            self.expressions(args);
                        }
                        self.block(&mut ctor.body);
                    }
                    (&mut c.fields, &mut c.methods)
                }
                Declaration::Extension(e) => (&mut e.fields, &mut e.methods),
                Declaration::TypeAlias(_) => continue,
            };
            for f in fields {
                if let Some(e) = &mut f.initializer {
                    self.expr(e);
                }
            }
            for m in methods {
                self.block(&mut m.function.body);
            }
        }
    }

    fn block(&mut self, block: &mut Block) {
        for s in &mut block.statements {
            self.statement(s);
        }
    }

    fn statement(&mut self, stmt: &mut Statement) {
        match stmt {
            Statement::Block(s) => self.block(s),
            Statement::Variable(s) => {
                if let Some(v) = &mut s.initializer {
                    self.expr(v);
                }
            }
            Statement::Expression(s) => self.expr(&mut s.expression),
            Statement::If(s) => {
                self.expr(&mut s.condition);
                self.block(&mut s.then_branch);
                if let Some(b) = &mut s.else_branch {
                    self.statement(b);
                }
            }
            Statement::When(s) => {
                self.expr(&mut s.condition);
                self.block(&mut s.body);
            }
            Statement::For(s) | Statement::ParallelFor(s) => {
                if let Some(init) = &mut s.initializer {
                    self.statement(init);
                }
                if let Some(cond) = &mut s.condition {
                    self.expr(cond);
                }
                if let Some(inc) = &mut s.increment {
                    self.expr(inc);
                }
                self.block(&mut s.body);
            }
            Statement::ForEach(s) => {
                let kind = self.loops.remove(&std::ptr::from_ref(s));
                self.expr(&mut s.iterable);
                self.block(&mut s.body);
                if let Some(kind) = kind {
                    let span = s.span;
                    s.iterable = call(take(&mut s.iterable), "__iter__", vec![], span);
                    if !matches!(kind, Loop::Iterable) {
                        *stmt = self.cursor_loop(s, kind);
                    }
                }
            }
            Statement::Return(s) => {
                if let Some(ret) = &mut s.value {
                    self.expr(ret);
                }
            }
            Statement::Yield(s) => self.expr(&mut s.value),
            Statement::Throw(s) => self.expr(&mut s.value),
            Statement::Try(s) => {
                self.block(&mut s.body);
                for c in &mut s.catches {
                    self.block(&mut c.body);
                }
                if let Some(f) = &mut s.finalizer {
                    self.block(f);
                }
            }
            Statement::Parallel(s) => {
                for section in &mut s.sections {
                    self.block(&mut section.body);
                }
            }
            Statement::Signal(s) => self.block(&mut s.body),
            Statement::Break(_) | Statement::Continue(_) => {}
        }
    }

    // Capture the cursor once, and keep the advance at the head of the
    // loop so break, continue, returns and exceptions obey normal rules.
    fn cursor_loop(&mut self, s: &mut ForEachStatement, kind: Loop) -> Statement {
        let span = s.span;
        self.sequence += 1;
        let temp = |purpose: &str| Name {
            text: format!("$candle_{}_{}", purpose, self.sequence),
            span,
        };
        let cursor = temp("cursor");
        let init = local(cursor.clone(), None, take(&mut s.iterable));
        let cursor = Expression::Name(cursor);
        let mut statements = vec![];
        let (condition, value) = match kind {
            Loop::Cursor(next) => (
                call(cursor.clone(), next, vec![], span),
                member(cursor, "current", span),
            ),
            Loop::Nullable => {
                let item = temp("step");
                statements.push(local(
                    item.clone(),
                    None,
                    call(cursor, "__next__", vec![], span),
                ));
                let item = Expression::Name(item);
                statements.push(Statement::If(IfStatement {
                    condition: Expression::Binary {
                        left: Box::new(item.clone()),
                        operator: BinaryOperator::Equal,
                        right: Box::new(Expression::Null { span }),
                        span,
                    },
                    then_branch: Block {
                        statements: vec![Statement::Break(span)],
                        span,
                    },
                    else_branch: None,
                    span,
                }));
                (
                    Expression::Bool { value: true, span },
                    Expression::Postfix {
                        operand: Box::new(item),
                        operator: PostfixOperator::NullAssert,
                        span,
                    },
                )
            }
            Loop::Iterable => unreachable!(),
        };
        statements.push(local(
            s.variable.clone(),
            Some(s.variable_type.clone()),
            value,
        ));
        statements.append(&mut s.body.statements);
        let repeat = Statement::When(WhenStatement {
            condition,
            body: Block { statements, span },
            span,
        });
        Statement::Block(Block {
            statements: vec![init, repeat],
            span,
        })
    }

    fn expressions(&mut self, args: &mut [Expression]) {
        for a in args {
            self.expr(a);
        }
    }

    fn expr(&mut self, e: &mut Expression) {
        use Expression::*;
        let wrap = self.values.remove(&std::ptr::from_ref(e));
        let span = e.span();
        match e {
            Call {
                callee, arguments, ..
            } => {
                let plan = self.calls.remove(&std::ptr::from_ref(callee.as_ref()));
                self.expr(callee);
                self.expressions(arguments);
                match plan {
                    Some(self::Call::Invoke) => **callee = member(take(callee), "__call__", span),
                    Some(self::Call::Function(method)) => {
                        **callee = member(arguments.remove(0), method, span);
                    }
                    Some(self::Call::Member(method)) => {
                        if let Member { member, .. } = callee.as_mut() {
                            member.text = method.into();
                        }
                    }
                    None => {}
                }
            }
            FormattedString { parts, .. } => {
                for p in parts {
                    if let FormattedStringPart::Expression(inner) = p {
                        self.expr(inner);
                    }
                }
            }
            Closure { captures, .. } => self.expressions(captures),
            Lambda { body, .. } => self.block(body),
            ListLiteral { elements, .. } => self.expressions(elements),
            MapLiteral { entries, .. } => {
                for (k, v) in entries {
                    self.expr(k);
                    self.expr(v);
                }
            }
            Member { object: x, .. }
            | SafeMember { object: x, .. }
            | CellNew { value: x, .. }
            | CellGet { cell: x, .. }
            | NamedArgument { value: x, .. }
            | TypeApply { callee: x, .. }
            | TypeAssert { expression: x, .. }
            | Const { expression: x, .. }
            | Group { expression: x, .. }
            | Await { expression: x, .. }
            | Unary { operand: x, .. }
            | Postfix { operand: x, .. } => self.expr(x),
            Index {
                object: a,
                index: b,
                ..
            }
            | SafeIndex {
                object: a,
                index: b,
                ..
            }
            | Binary {
                left: a, right: b, ..
            }
            | NullCoalesce {
                left: a, right: b, ..
            }
            | Assignment {
                target: a,
                value: b,
                ..
            }
            | CellSet {
                cell: a, value: b, ..
            } => {
                self.expr(a);
                self.expr(b);
            }
            Conditional {
                condition,
                then_expression,
                else_expression,
                ..
            } => {
                self.expr(condition);
                self.expr(then_expression);
                self.expr(else_expression);
            }
            Integer { .. }
            | Float { .. }
            | Bool { .. }
            | String { .. }
            | Character { .. }
            | Null { .. }
            | Name(_)
            | ClosureSelf { .. }
            | ClosureCapture { .. } => {}
        }
        if let Some(wrap) = wrap {
            *e = match wrap {
                Wrap::Method(name) => call(take(e), name, vec![], span),
                Wrap::Format => call(
                    take(e),
                    "__format__",
                    vec![String {
                        value: Default::default(),
                        span,
                    }],
                    span,
                ),
                Wrap::Property(name) => {
                    let Member { object, .. } = take(e) else {
                        unreachable!()
                    };
                    call(*object, name, vec![], span)
                }
            };
        }
    }
}
