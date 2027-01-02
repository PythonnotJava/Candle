use super::*;
use candle_source::Span;
use Expression as E;
type Res<T = ()> = Result<T, String>;

#[derive(Default, Clone)]
struct Signature {
    result: String,
    params: Vec<(String, String)>,
}
#[derive(Default)]
struct Symbols {
    functions: HashMap<(String, String), Signature>,
    fields: HashMap<(String, String), String>,
    supers: HashMap<String, String>,
}
fn param(p: &Parameter) -> (String, String) {
    (p.name.text.clone(), p.ty.name.text.clone())
}
impl Symbols {
    fn add_fn(&mut self, owner: &str, f: &FunctionDeclaration) {
        self.functions.insert(
            (owner.into(), f.name.text.clone()),
            Signature {
                result: f.return_type.name.text.clone(),
                params: f.parameters.iter().map(param).collect(),
            },
        );
    }
    fn scan(unit: &CompilationUnit) -> Self {
        let mut s = Self::default();
        for d in &unit.declarations {
            match d {
                Declaration::Function(f) => s.add_fn("", f),
                Declaration::Class(c) => {
                    let owner = &c.name.text;
                    if let Some(t) = &c.superclass {
                        s.supers.insert(owner.clone(), t.name.text.clone());
                    }
                    for f in &c.fields {
                        s.fields
                            .insert((owner.clone(), f.name.text.clone()), f.ty.name.text.clone());
                    }
                    for m in &c.methods {
                        s.add_fn(owner, &m.function);
                    }
                    for ctor in &c.constructors {
                        let params = ctor
                            .parameters
                            .iter()
                            .map(|a| match a {
                                ConstructorParameter::Value(p) => param(p),
                                ConstructorParameter::Field { name, .. } => {
                                    (name.text.clone(), s.field(owner, &name.text))
                                }
                            })
                            .collect();
                        let key = ctor.name.as_ref().map_or_else(
                            || (String::new(), owner.clone()),
                            |n| (owner.clone(), n.text.clone()),
                        );
                        s.functions.insert(
                            key,
                            Signature {
                                result: owner.clone(),
                                params,
                            },
                        );
                    }
                }
                Declaration::Extension(x) => {
                    for m in &x.methods {
                        s.add_fn(&x.target.name.text, &m.function);
                    }
                }
                _ => (),
            }
        }
        s
    }
    fn lookup<'a, T>(
        &'a self,
        map: &'a HashMap<(String, String), T>,
        owner: &str,
        member: &str,
    ) -> Option<&'a T> {
        let mut pair = (owner.to_owned(), member.to_owned());
        for _ in 0..=self.supers.len() {
            if let Some(v) = map.get(&pair) {
                return Some(v);
            }
            pair.0 = self.supers.get(&pair.0)?.clone();
        }
        None
    }
    fn field(&self, o: &str, n: &str) -> String {
        self.lookup(&self.fields, o, n).cloned().unwrap_or_default()
    }
}
pub(super) struct Pass<'a> {
    graph: &'a ModuleGraph,
    p: &'a Plan,
    symbols: Symbols,
    owner: String,
    result: String,
    scopes: Vec<HashMap<String, String>>,
}
pub(super) fn run(p: &Plan, graph: &ModuleGraph, unit: &mut CompilationUnit) -> Res {
    if p.kinds.is_empty() {
        return Ok(());
    }
    let mut a = Pass {
        graph,
        p,
        symbols: Symbols::scan(unit),
        owner: String::new(),
        result: String::new(),
        scopes: Vec::new(),
    };
    for d in &mut unit.declarations {
        a.owner.clear();
        match d {
            Declaration::Function(f) => a.function(f)?,
            Declaration::Class(c) => {
                a.owner = c.name.text.clone();
                if p.kinds.contains_key(&a.owner)
                    || p.elements.contains_key(&a.owner)
                    || a.owner == p.ops
                {
                    continue;
                }
                a.fields(&mut c.fields)?;
                for ctor in &mut c.constructors {
                    a.result.clear();
                    a.enter();
                    for arg in &mut ctor.parameters {
                        if let ConstructorParameter::Value(v) = arg {
                            a.parameter(v)?
                        }
                    }
                    if let Some(args) = &mut ctor.super_arguments {
                        let base = a.symbols.supers.get(&a.owner).cloned().unwrap_or_default();
                        a.arguments("", &base, args)?;
                    }
                    a.block(&mut ctor.body)?;
                    a.leave();
                }
                for m in &mut c.methods {
                    a.function(&mut m.function)?;
                }
            }
            Declaration::Extension(x) => {
                a.owner = a.erase(&mut x.target);
                a.fields(&mut x.fields)?;
                for m in &mut x.methods {
                    a.function(&mut m.function)?;
                }
            }
            Declaration::TypeAlias(_) => (),
        }
    }
    Ok(())
}
impl Pass<'_> {
    fn enter(&mut self) {
        self.scopes.push(HashMap::new())
    }
    fn leave(&mut self) {
        self.scopes.pop();
    }
    fn local(&mut self, n: &str, t: String) {
        self.scopes.last_mut().unwrap().insert(n.into(), t);
    }
    fn resolve(&self, n: &str) -> String {
        if n == "this" {
            return self.owner.clone();
        }
        if let Some(t) = self.scopes.iter().rev().find_map(|s| s.get(n)) {
            return t.clone();
        }
        let field = self.symbols.field(&self.owner, n);
        if !field.is_empty() {
            return field;
        }
        if self.p.kinds.contains_key(n) || self.p.elements.contains_key(n) {
            return n.to_owned();
        }
        if n.starts_with("__candle_") || n.starts_with(char::is_uppercase) {
            return n.to_owned();
        }
        String::new()
    }
    fn erase(&self, t: &mut TypeRef) -> String {
        for arg in &mut t.arguments {
            self.erase(arg);
        }
        let ty = t.name.text.clone();
        if let Some(carrier) = self.p.carriers.get(&ty) {
            t.name.text = carrier.clone();
        }
        ty
    }
    fn fields(&mut self, fields: &mut [FieldDeclaration]) -> Res {
        for f in fields {
            let expected = self.erase(&mut f.ty);
            if let Some(e) = &mut f.initializer {
                self.expr(e, &expected)?;
            }
        }
        Ok(())
    }
    fn parameter(&mut self, v: &mut Parameter) -> Res {
        let t = self.erase(&mut v.ty);
        if let Some(e) = &mut v.default_value {
            self.expr(e, &t)?;
        }
        self.local(&v.name.text, t);
        Ok(())
    }
    fn function(&mut self, f: &mut FunctionDeclaration) -> Res {
        if f.is_external {
            let mut arguments = Vec::new();
            for t in std::iter::once(&f.return_type).chain(f.parameters.iter().map(|a| &a.ty)) {
                let id = self.k(&t.name.text);
                if id != 0 && t.nullable {
                    return self.err(t.span, "nullable scalars have no C ABI representation");
                }
                if matches!(id, 9 | 10) {
                    return self.err(
                        t.span,
                        "pass half-precision values through Uint16 using toBits and fromBits",
                    );
                }
                arguments.push(num(id.into(), t.span));
            }
            if arguments.iter().any(|a| {
                matches!(
                    a,
                    E::Integer {
                        value: 1..=6 | 11,
                        ..
                    }
                )
            }) {
                f.annotations.push(Annotation {
                    name: name("$candle_abi", f.span),
                    arguments,
                    span: f.span,
                });
            }
        }
        self.result = self.erase(&mut f.return_type);
        self.enter();
        for t in &mut f.closure_capture_types {
            self.erase(t);
        }
        for v in &mut f.parameters {
            self.parameter(v)?;
        }
        self.block(&mut f.body)?;
        self.leave();
        Ok(())
    }
    fn block(&mut self, b: &mut Block) -> Res {
        self.enter();
        for stmt in &mut b.statements {
            self.stmt(stmt)?;
        }
        self.leave();
        Ok(())
    }
    // The parallel planner must see the original compound update. Accumulate
    // into its native carrier and check/round once before publishing the result.
    fn reduction(&mut self, v: &mut ForStatement) -> Res<Option<Block>> {
        let mut before = Vec::new();
        let mut after = Vec::new();
        let mut names = std::collections::HashSet::new();
        let span = v.span;
        for s in &mut v.body.statements {
            let Statement::Expression(stmt) = s else {
                continue;
            };
            let E::Assignment {
                target, operator, ..
            } = &mut stmt.expression
            else {
                continue;
            };
            let E::Name(n) = &mut **target else { continue };
            let ty = self.resolve(&n.text);
            let k = self.k(&ty);
            if k == 0
                || !matches!(
                    operator,
                    AssignmentOperator::Add
                        | AssignmentOperator::Subtract
                        | AssignmentOperator::Multiply
                )
            {
                continue;
            }
            if !names.insert(n.text.clone()) {
                return self.err(n.span, "one parallel reduction per target is required");
            }
            if k == 8 {
                return self.err(
                    n.span,
                    "use an explicit wrapping or checked combine for Uint64 reductions",
                );
            }
            let carrier = &self.p.carriers[&ty];
            let old = E::Name(n.clone());
            let tmp = name(&format!("$fold_{}", n.text), span);
            before.push(Statement::Variable(VariableDeclaration {
                name: tmp.clone(),
                binding: BindingKind::Mutable,
                ty: Some(TypeRef {
                    name: name(carrier, span),
                    span,
                    nullable: false,
                    arguments: vec![],
                }),
                initializer: Some(old.clone()),
                span,
            }));
            *n = tmp.clone();
            let mut result = E::Name(tmp);
            self.convert(&mut result, carrier, k, true, 0)?;
            after.push(Statement::Expression(ExpressionStatement {
                expression: E::Assignment {
                    target: Box::new(old),
                    value: Box::new(result),
                    operator: AssignmentOperator::Assign,
                    span,
                },
                span,
            }));
        }
        if before.is_empty() {
            return Ok(None);
        }
        self.enter();
        for s in &mut before {
            self.stmt(s)?;
        }
        self.loop_body(v)?;
        self.leave();
        before.push(Statement::ParallelFor(v.clone()));
        before.extend(after);
        Ok(Some(Block {
            statements: before,
            span,
        }))
    }
    fn loop_body(&mut self, v: &mut ForStatement) -> Res {
        self.enter();
        if let Some(init) = &mut v.initializer {
            self.stmt(init)?;
        }
        if let Some(e) = &mut v.condition {
            self.expr(e, "")?;
        }
        if let Some(e) = &mut v.increment {
            self.expr(e, "")?;
        }
        self.block(&mut v.body)?;
        self.leave();
        Ok(())
    }
    fn stmt(&mut self, s: &mut Statement) -> Res {
        use Statement::*;
        match s {
            Block(b) => self.block(b)?,
            Variable(v) => {
                let mut t = v.ty.as_mut().map(|ty| self.erase(ty)).unwrap_or_default();
                if let Some(e) = &mut v.initializer {
                    let init = self.expr(e, &t)?;
                    if t.is_empty() {
                        t = init;
                    }
                }
                self.local(&v.name.text, t);
            }
            Expression(v) => {
                self.expr(&mut v.expression, "")?;
            }
            If(v) => {
                self.expr(&mut v.condition, "")?;
                self.block(&mut v.then_branch)?;
                if let Some(b) = &mut v.else_branch {
                    self.stmt(b)?;
                }
            }
            When(v) => {
                self.expr(&mut v.condition, "")?;
                self.block(&mut v.body)?;
            }
            For(v) => self.loop_body(v)?,
            ParallelFor(v) => {
                if let Some(b) = self.reduction(v)? {
                    *s = Block(b)
                } else {
                    self.loop_body(v)?
                }
            }
            ForEach(v) => {
                let it = self.expr(&mut v.iterable, "")?;
                self.enter();
                let t = self.erase(&mut v.variable_type);
                if let Some(k) = self.p.elements.get(&it).filter(|_| it.ends_with("List")) {
                    let span = v.iterable.span();
                    v.iterable = invoke(v.iterable.clone(), "iterable", vec![], span);
                    if self.k(&t) != 0 && self.k(&t) != *k {
                        return self.err(span, "packed list and loop element types differ");
                    }
                }
                self.local(&v.variable.text, t);
                self.block(&mut v.body)?;
                self.leave();
            }
            Return(v) => {
                if let Some(e) = &mut v.value {
                    self.expr(e, &self.result.clone())?;
                }
            }
            Yield(v) => {
                self.expr(&mut v.value, "")?;
            }
            Throw(v) => {
                self.expr(&mut v.value, "")?;
            }
            Try(v) => {
                self.block(&mut v.body)?;
                for c in &mut v.catches {
                    self.block(&mut c.body)?;
                }
                if let Some(b) = &mut v.finalizer {
                    self.block(b)?;
                }
            }
            Parallel(v) => {
                for section in &mut v.sections {
                    self.block(&mut section.body)?;
                }
            }
            Signal(v) => self.block(&mut v.body)?,
            Break(_) | Continue(_) => (),
        }
        Ok(())
    }
    fn err<T>(&self, span: Span, msg: &str) -> Res<T> {
        let location = self
            .graph
            .source(span.file)
            .map(|s| {
                let (l, c) = s.line_column(span.start).unwrap_or_default();
                format!("{}:{l}:{c}", s.name())
            })
            .unwrap_or_default();
        Err(format!("{location}: fixed-width type error: {msg}"))
    }
}
include!("expr.rs");
