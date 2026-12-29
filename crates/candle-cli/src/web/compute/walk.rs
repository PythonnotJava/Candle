use super::*;

impl Builder<'_> {
    pub(super) fn visit(&mut self, unit: &mut CompilationUnit) -> Result<(), String> {
        for decl in &mut unit.declarations {
            let (fields, methods) = match decl {
                Declaration::Function(f) => {
                    self.function(&mut f.body, &f.parameters)?;
                    continue;
                }
                Declaration::Class(c) => {
                    for ctor in &mut c.constructors {
                        self.locals.extend(ctor.parameters.iter().map(|p| match p {
                            ConstructorParameter::Value(p) => p.name.text.clone(),
                            ConstructorParameter::Field { name, .. } => name.text.clone(),
                        }));
                        if let Some(args) = &mut ctor.super_arguments {
                            self.args(args)?;
                        }
                        self.block(&mut ctor.body)?;
                        self.locals.clear();
                    }
                    (&mut c.fields, &mut c.methods)
                }
                Declaration::Extension(c) => (&mut c.fields, &mut c.methods),
                _ => continue,
            };
            for field in fields {
                self.opt(&mut field.initializer)?;
            }
            for m in methods {
                self.function(&mut m.function.body, &m.function.parameters)?;
            }
        }
        Ok(())
    }
    fn function(&mut self, b: &mut Block, params: &[Parameter]) -> Result<(), String> {
        let n = self.locals.len();
        self.locals
            .extend(params.iter().map(|p| p.name.text.clone()));
        self.block(b)?;
        self.locals.truncate(n);
        Ok(())
    }
    fn block(&mut self, b: &mut Block) -> Result<(), String> {
        let n = self.locals.len();
        for stmt in &mut b.statements {
            self.stmt(stmt)?;
        }
        self.locals.truncate(n);
        Ok(())
    }
    fn stmt(&mut self, s: &mut Statement) -> Result<(), String> {
        use Statement::*;
        match s {
            Block(b) => self.block(b)?,
            Variable(v) => {
                self.opt(&mut v.initializer)?;
                self.locals.push(v.name.text.clone());
            }
            Expression(e) => self.expr(&mut e.expression)?,
            Return(r) => self.opt(&mut r.value)?,
            Yield(y) => self.expr(&mut y.value)?,
            Throw(t) => self.expr(&mut t.value)?,
            If(i) => {
                self.expr(&mut i.condition)?;
                self.block(&mut i.then_branch)?;
                if let Some(b) = &mut i.else_branch {
                    self.stmt(b)?;
                }
            }
            When(w) => {
                self.expr(&mut w.condition)?;
                self.block(&mut w.body)?;
            }
            For(f) | ParallelFor(f) => {
                let n = self.locals.len();
                if let Some(s) = &mut f.initializer {
                    self.stmt(s)?;
                }
                self.opt(&mut f.condition)?;
                self.opt(&mut f.increment)?;
                self.block(&mut f.body)?;
                self.locals.truncate(n);
            }
            ForEach(f) => {
                self.expr(&mut f.iterable)?;
                self.locals.push(f.variable.text.clone());
                self.block(&mut f.body)?;
                self.locals.pop();
            }
            Try(t) => {
                self.block(&mut t.body)?;
                for c in &mut t.catches {
                    self.locals.push(c.name.text.clone());
                    self.block(&mut c.body)?;
                    self.locals.pop();
                }
                if let Some(b) = &mut t.finalizer {
                    self.block(b)?;
                }
            }
            Parallel(p) => {
                for s in &mut p.sections {
                    self.block(&mut s.body)?;
                }
            }
            Signal(s) => self.block(&mut s.body)?,
            Break(_) | Continue(_) => {}
        }
        Ok(())
    }
    fn opt(&mut self, e: &mut Option<Expression>) -> Result<(), String> {
        if let Some(e) = e {
            self.expr(e)?;
        }
        Ok(())
    }
    fn args(&mut self, args: &mut [Expression]) -> Result<(), String> {
        for x in args {
            self.expr(x)?;
        }
        Ok(())
    }
    fn expr(&mut self, e: &mut Expression) -> Result<(), String> {
        use Expression::*;
        match e {
            Call {
                callee,
                arguments,
                span,
            } => {
                self.expr(callee)?;
                self.args(arguments)?;
                self.call(callee, arguments, *span)?;
            }
            Lambda {
                parameters, body, ..
            } => self.function(body, parameters)?,
            Const { expression: x, .. }
            | Await { expression: x, .. }
            | Group { expression: x, .. }
            | TypeAssert { expression: x, .. }
            | NamedArgument { value: x, .. }
            | Unary { operand: x, .. }
            | Postfix { operand: x, .. }
            | Member { object: x, .. }
            | SafeMember { object: x, .. }
            | TypeApply { callee: x, .. }
            | CellNew { value: x, .. }
            | CellGet { cell: x, .. } => self.expr(x)?,
            Binary {
                left: x, right: y, ..
            }
            | NullCoalesce {
                left: x, right: y, ..
            }
            | Assignment {
                target: x,
                value: y,
                ..
            }
            | Index {
                object: x,
                index: y,
                ..
            }
            | SafeIndex {
                object: x,
                index: y,
                ..
            }
            | CellSet {
                cell: x, value: y, ..
            } => {
                self.expr(x)?;
                self.expr(y)?;
            }
            Conditional {
                condition,
                then_expression,
                else_expression,
                ..
            } => {
                self.expr(condition)?;
                self.expr(then_expression)?;
                self.expr(else_expression)?;
            }
            FormattedString { parts, .. } => {
                for p in parts {
                    if let FormattedStringPart::Expression(x) = p {
                        self.expr(x)?;
                    }
                }
            }
            ListLiteral { elements, .. }
            | Closure {
                captures: elements, ..
            } => self.args(elements)?,
            MapLiteral { entries, .. } => {
                for (key, value) in entries {
                    self.expr(key)?;
                    self.expr(value)?;
                }
            }
            Name(_)
            | Integer { .. }
            | Float { .. }
            | Bool { .. }
            | String { .. }
            | Character { .. }
            | Null { .. }
            | ClosureSelf { .. }
            | ClosureCapture { .. } => {}
        }
        Ok(())
    }
}
