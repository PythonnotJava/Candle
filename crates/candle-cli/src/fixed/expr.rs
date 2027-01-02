fn num(n: i64, span: Span) -> E {
    E::Integer { value: n, span }
}
fn name(text: &str, span: Span) -> Name {
    Name {
        text: text.into(),
        span,
    }
}
fn call(f: E, arguments: Vec<E>, span: Span) -> E {
    E::Call {
        callee: Box::new(f),
        arguments,
        span,
    }
}
fn invoke(o: E, method: &str, args: Vec<E>, span: Span) -> E {
    call(
        E::Member {
            object: Box::new(o),
            member: name(method, span),
            span,
        },
        args,
        span,
    )
}
fn bits(k: u8) -> u32 {
    match k {
        1 | 2 => 8,
        3 | 4 | 9 | 10 => 16,
        5 | 6 | 11 => 32,
        _ => 64,
    }
}
fn range(k: u8) -> (i128, i128) {
    if k % 2 == 0 {
        (0, (1i128 << bits(k)) - 1)
    } else {
        let hi = 1i128 << (bits(k) - 1);
        (-hi, hi - 1)
    }
}
fn literal(e: &E) -> Option<i128> {
    match e {
        E::Integer { value, .. } => Some(*value as i128),
        E::Name(n) => n.text.strip_prefix("$uint64:")?.parse().ok(),
        E::Group { expression, .. } | E::Const { expression, .. } => literal(expression),
        E::Unary {
            operand,
            operator: UnaryOperator::Negate,
            ..
        } => Some(-literal(operand)?),
        E::Unary {
            operand,
            operator: UnaryOperator::Positive,
            ..
        } => literal(operand),
        _ => None,
    }
}
fn op_index(op: BinaryOperator) -> Option<i64> {
    use BinaryOperator::*;
    [
        Add,
        Subtract,
        Multiply,
        Divide,
        Remainder,
        ShiftLeft,
        ShiftRight,
        BitwiseAnd,
        BitwiseOr,
        BitwiseXor,
        UnsignedShiftRight,
        FloorDivide,
    ]
    .iter()
    .position(|o| *o == op)
    .map(|i| i as i64)
}
fn assign_op(op: AssignmentOperator) -> Option<BinaryOperator> {
    use AssignmentOperator as A;
    use BinaryOperator::*;
    Some(match op {
        A::Add => Add,
        A::Subtract => Subtract,
        A::Multiply => Multiply,
        A::Divide => Divide,
        A::FloorDivide => FloorDivide,
        A::Remainder => Remainder,
        A::ShiftLeft => ShiftLeft,
        A::ShiftRight => ShiftRight,
        A::UnsignedShiftRight => UnsignedShiftRight,
        A::BitwiseAnd => BitwiseAnd,
        A::BitwiseOr => BitwiseOr,
        A::BitwiseXor => BitwiseXor,
        A::Power => Power,
        _ => return None,
    })
}
fn arithmetic_method(n: &str) -> Option<(i64, i64)> {
    for (prefix, mode) in [("checked", 3), ("wrapping", 1), ("saturating", 2)] {
        if let Some(tail) = n.strip_prefix(prefix) {
            return [
                "Add", "Sub", "Mul", "Div", "Rem", "Shl", "Shr", "And", "Or", "Xor", "Ushr",
                "FloorDiv",
            ]
            .iter()
            .position(|x| *x == tail)
            .map(|i| (i as i64, mode));
        }
    }
    None
}
impl Pass<'_> {
    fn k(&self, t: &str) -> u8 {
        self.p.kinds.get(t).copied().unwrap_or(0)
    }
    fn ty(&self, k: u8) -> String {
        self.p.names.get(&k).cloned().unwrap_or_default()
    }
    fn fx(&self, method: &str, mut inputs: Vec<E>, tags: &[i64], span: Span) -> E {
        inputs.extend(tags.iter().map(|n| num(*n, span)));
        invoke(E::Name(name(&self.p.ops, span)), method, inputs, span)
    }
    fn round(&self, e: E, k: u8, span: Span) -> E {
        if k == 12 {
            e
        } else {
            self.fx("roundFloat", vec![e], &[k.into()], span)
        }
    }
    fn convert(&self, e: &mut E, src: &str, k: u8, explicit: bool, mode: i64) -> Res {
        let span = e.span();
        let from = self.k(src);
        if from == k || matches!(e, E::Null { .. }) {
            return Ok(());
        }
        let dst = NAMES[k as usize - 1];
        if k <= 8 {
            if let Some(n) = literal(e).filter(|_| from == 0) {
                let (lo, hi) = range(k);
                if mode == 0 && !(lo..=hi).contains(&n) {
                    return self.err(
                        span,
                        &format!("literal {n} outside {dst} range [{lo}, {hi}]"),
                    );
                }
                if mode == 0 {
                    *e = num(n as i64, span);
                    return Ok(());
                }
            }
            if from > 8 || src == "double" || src == "float" {
                if !explicit {
                    return self.err(
                        span,
                        &format!("use {dst}(value) for a floating-point conversion"),
                    );
                }
                *e = self.fx("fromDouble", vec![e.clone()], &[k.into(), mode], span);
                return Ok(());
            }
            let sign = if from == 0 { 7 } else { from };
            let (a, b) = range(sign);
            let (lo, hi) = range(k);
            if a >= lo && b <= hi {
                return Ok(());
            }
            if !explicit && (from != 0 || src == "int") {
                return self.err(
                    span,
                    &format!("narrowing requires {dst}(value) or value.to{dst}()"),
                );
            }
            *e = self.fx(
                "cast",
                vec![e.clone()],
                &[sign.into(), k.into(), mode],
                span,
            );
        } else {
            if let Some(n) = literal(e).filter(|_| from == 0) {
                *e = E::Float {
                    value: n as f64,
                    span,
                };
            } else if (1..=8).contains(&from) || src == "int" {
                *e = self.fx(
                    "toDouble",
                    vec![e.clone()],
                    &[if from == 0 { 7 } else { from.into() }],
                    span,
                );
            } else if !explicit && from >= 9 && (bits(from) > bits(k) || bits(from) == bits(k)) {
                return self.err(
                    span,
                    &format!("narrowing requires {dst}(value) or value.to{dst}()"),
                );
            }
            *e = self.round(e.clone(), k, span);
        }
        Ok(())
    }
    fn arguments(&mut self, owner: &str, method: &str, args: &mut [E]) -> Res<String> {
        let sig = self
            .symbols
            .lookup(&self.symbols.functions, owner, method)
            .cloned()
            .unwrap_or_default();
        for (i, arg) in args.iter_mut().enumerate() {
            let (a, index) = if let E::NamedArgument { name, value, .. } = arg {
                (
                    &mut **value,
                    sig.params
                        .iter()
                        .position(|(n, _)| *n == name.text)
                        .unwrap_or(i),
                )
            } else {
                (arg, i)
            };
            let mut target = sig.params.get(index).map(|p| p.1.as_str()).unwrap_or("");
            if let Some(k) = self.p.elements.get(owner) {
                if (i == 0
                    && owner.ends_with("List")
                    && matches!(method, "add" | "contains" | "remove" | "indexOf"))
                    || (i == 1
                        && matches!(method, "insert" | "set" | "setFlat" | "full" | "__set__"))
                {
                    target = &self.p.names[k];
                }
            }
            let ty = self.expr(a, target)?;
            if self.k(&ty) == 8 && matches!(method, "print" | "println" | "write" | "writeln") {
                *a = self.fx("format", vec![a.clone()], &[8], a.span());
            }
        }
        if let Some(k) = self.p.elements.get(owner) {
            if matches!(
                method,
                "get"
                    | "getFlat"
                    | "__get__"
                    | "removeAt"
                    | "pop"
                    | "last"
                    | "first"
                    | "min"
                    | "max"
            ) {
                return Ok(self.ty(*k));
            }
        }
        Ok(sig.result)
    }
    fn expr(&mut self, e: &mut E, want: &str) -> Res<String> {
        let k = self.k(want);
        if k > 0 && literal(e).is_some() {
            self.convert(e, "int", k, false, 0)?;
            return Ok(want.into());
        }
        if let E::ListLiteral { elements, span } = e {
            if let Some(&id) = self.p.elements.get(want).filter(|_| want.ends_with("List")) {
                let ty = self.ty(id);
                for el in elements.iter_mut() {
                    self.expr(el, &ty)?;
                }
                let ctor = E::Name(name(want, *span));
                *e = if elements.is_empty() {
                    call(ctor, vec![], *span)
                } else {
                    invoke(
                        ctor,
                        "fromList",
                        vec![E::ListLiteral {
                            elements: std::mem::take(elements),
                            span: *span,
                        }],
                        *span,
                    )
                };
                return Ok(want.into());
            }
        }
        let t = self.raw(e, want)?;
        if k > 0 {
            self.convert(e, &t, k, false, 0)?;
            return Ok(want.into());
        }
        if want == "int" && self.k(&t) == 8 {
            self.convert(e, &t, 7, true, 0)?;
            return Ok("int".into());
        }
        if want == "double" && (1..=8).contains(&self.k(&t)) {
            self.convert(e, &t, 12, true, 0)?;
            return Ok("double".into());
        }
        Ok(t)
    }
    fn invocation(
        &mut self,
        callee: &mut E,
        args: &mut Vec<E>,
        span: Span,
    ) -> Res<(String, Option<E>)> {
        if let E::Name(n) = callee {
            let k = self.k(&n.text);
            if k > 0 {
                if args.len() != 1 {
                    return self.err(span, "scalar constructor expects a single number");
                }
                let mut a = args.remove(0);
                let t = if literal(&a).is_some() {
                    "int".into()
                } else {
                    self.expr(&mut a, "")?
                };
                self.convert(&mut a, &t, k, true, 0)?;
                return Ok((n.text.clone(), Some(a)));
            }
            let owner = if self
                .symbols
                .functions
                .contains_key(&(self.owner.clone(), n.text.clone()))
            {
                self.owner.clone()
            } else {
                String::new()
            };
            let mut r = self.arguments(&owner, &n.text, args)?;
            if r.is_empty()
                && (self.p.elements.contains_key(&n.text) || n.text.starts_with(char::is_uppercase))
            {
                r = n.text.clone();
            }
            return Ok((r, None));
        }
        if let E::Member { object, member, .. } | E::SafeMember { object, member, .. } = callee {
            let owner = self.expr(object, "")?;
            let k = self.k(&owner);
            if member.text == "addAll"
                && owner.ends_with("List")
                && self.p.elements.contains_key(&owner)
                && args.len() == 1
            {
                let source = self.expr(&mut args[0], "")?;
                if source == owner {
                    member.text = "addPacked".into();
                }
                return Ok(("void".into(), None));
            }
            let m = member.text.as_str();
            let is_type = matches!(&**object,E::Name(n) if self.k(&n.text)>0);
            if is_type && args.len() == 1 {
                let mut a = args.remove(0);
                if m == "fromBits" {
                    self.expr(&mut a, "")?;
                    let value = if k > 8 {
                        self.fx("bitsFloat", vec![a], &[k.into()], span)
                    } else {
                        self.fx("cast", vec![a], &[7, k.into(), 1], span)
                    };
                    return Ok((owner, Some(value)));
                }
                if matches!(m, "wrapping" | "saturating" | "fromInt" | "fromDouble") {
                    let t = self.expr(&mut a, "")?;
                    self.convert(
                        &mut a,
                        &t,
                        k,
                        true,
                        match m {
                            "wrapping" => 1,
                            "saturating" => 2,
                            _ => 0,
                        },
                    )?;
                    return Ok((owner, Some(a)));
                }
                args.push(a);
            }
            if args.is_empty() && !is_type {
                if let Some(dst) = m.strip_prefix("to") {
                    let id = self
                        .p
                        .kinds
                        .iter()
                        .find(|(n, _)| n.rsplit('_').next() == Some(dst))
                        .map(|(_, id)| *id);
                    let target = match dst {
                        "Int" if k > 0 => Some((7, "int".to_string())),
                        "Double" if k > 0 => Some((12, "double".to_string())),
                        _ => id.map(|i| (i, self.ty(i))),
                    };
                    if let Some((i, ty)) = target
                        .filter(|_| k != 0 || matches!(owner.as_str(), "int" | "double" | "float"))
                    {
                        let mut x = (**object).clone();
                        self.convert(&mut x, &owner, i, true, 0)?;
                        return Ok((ty, Some(x)));
                    }
                }
                if k > 0 && m == "toBits" {
                    let x = (**object).clone();
                    let val = if k > 8 {
                        self.fx("floatBits", vec![x], &[k.into()], span)
                    } else {
                        self.fx(
                            "cast",
                            vec![x],
                            &[
                                k.into(),
                                if k % 2 == 1 { k as i64 + 1 } else { k.into() },
                                1,
                            ],
                            span,
                        )
                    };
                    return Ok(("int".into(), Some(val)));
                }
                if k > 0 && m == "toString" {
                    return Ok((
                        "String".into(),
                        Some(if k == 8 {
                            self.fx("format", vec![(**object).clone()], &[8], span)
                        } else {
                            invoke((**object).clone(), "toString", vec![], span)
                        }),
                    ));
                }
            }
            if (1..=8).contains(&k) && args.len() == 1 && !is_type {
                if let Some((op, mode)) = arithmetic_method(m) {
                    let mut b = args.remove(0);
                    self.expr(&mut b, if matches!(op, 5 | 6 | 10) { "" } else { &owner })?;
                    let tags = [k as i64, op, mode];
                    let v = self.fx(
                        if mode == 3 { "checked" } else { "calc" },
                        vec![(**object).clone(), b],
                        &tags[..if mode == 3 { 2 } else { 3 }],
                        span,
                    );
                    return Ok((owner, Some(v)));
                }
            }
            return Ok((self.arguments(&owner, m, args)?, None));
        }
        self.expr(callee, "")?;
        for a in args {
            self.expr(a, "")?;
        }
        Ok((String::new(), None))
    }
    fn binary(
        &mut self,
        left: &mut E,
        op: BinaryOperator,
        right: &mut E,
        span: Span,
    ) -> Res<(String, Option<E>)> {
        use BinaryOperator::*;
        let comparison = matches!(
            op,
            Equal | NotEqual | Greater | GreaterEqual | Less | LessEqual
        );
        let shift = matches!(op, ShiftLeft | ShiftRight | UnsignedShiftRight);
        let lhs_lit = literal(left).is_some();
        let rhs_lit = literal(right).is_some();
        let a = if lhs_lit {
            "int".to_owned()
        } else {
            self.expr(left, "")?
        };
        let b = if rhs_lit {
            "int".to_owned()
        } else {
            self.expr(right, "")?
        };
        let (x, y) = (self.k(&a), self.k(&b));
        if x == 0 && y == 0
            || shift && x == 0
            || matches!(op, LogicalAnd | LogicalOr)
            || matches!(left, E::Null { .. })
            || matches!(right, E::Null { .. })
        {
            let r = if comparison || matches!(op, LogicalAnd | LogicalOr) {
                "bool"
            } else if a == "double" || b == "double" {
                "double"
            } else if a == "int" && b == "int" {
                "int"
            } else {
                ""
            };
            return Ok((r.into(), None));
        }
        let k = if x == 0 {
            y
        } else if y == 0 || x == y || shift {
            x
        } else if x >= 9 || y >= 9 {
            if x > 8 && y > 8 && bits(x) == bits(y) {
                11
            } else {
                x.max(y)
            }
        } else if range(x).0 <= range(y).0 && range(x).1 >= range(y).1 {
            x
        } else if range(y).0 <= range(x).0 && range(y).1 >= range(x).1 {
            y
        } else {
            return self.err(
                span,
                "mixed signed and unsigned operands need an explicit conversion",
            );
        };
        if k <= 8
            && ((x == 0 && !lhs_lit && a == "int") || (y == 0 && !rhs_lit && b == "int" && !shift))
            && k != 8
        {
            return Ok((if comparison { "bool" } else { "int" }.into(), None));
        }
        if k <= 8 && (a == "double" || b == "double") {
            if x > 0 {
                self.convert(left, &a, 12, true, 0)?;
            }
            if y > 0 {
                self.convert(right, &b, 12, true, 0)?;
            }
            return Ok((if comparison { "bool" } else { "double" }.into(), None));
        }
        if x != k {
            self.convert(left, &a, k, false, 0)?;
        }
        if y != k && !shift {
            self.convert(right, &b, k, false, 0)?;
        }
        if comparison {
            if k == 8 {
                *left = self.fx("compare", vec![left.clone(), right.clone()], &[8], span);
                *right = num(0, span);
            }
            return Ok(("bool".into(), None));
        }
        if k > 8 {
            if !matches!(
                op,
                Add | Subtract | Multiply | Divide | Remainder | Power | FloorDivide
            ) {
                return self.err(span, "invalid floating-point operator");
            }
            if op == FloorDivide {
                return Ok(("int".into(), None));
            }
            let v = E::Binary {
                left: Box::new(left.clone()),
                right: Box::new(right.clone()),
                operator: op,
                span,
            };
            return Ok((self.ty(k), Some(self.round(v, k, span))));
        }
        let Some(id) = op_index(op) else {
            return self.err(span, "use a wider numeric type for exponentiation");
        };
        Ok((
            self.ty(k),
            Some(self.fx(
                "calc",
                vec![left.clone(), right.clone()],
                &[k.into(), id, 0],
                span,
            )),
        ))
    }
    fn update(
        &self,
        target: &E,
        k: u8,
        op: BinaryOperator,
        rhs: E,
        span: Span,
        post: bool,
    ) -> Res<E> {
        if !stable_address(target) {
            return self.err(
                span,
                "bind the index or receiver to a local before updating this fixed-width value",
            );
        }
        let id = op_index(op).ok_or_else(|| "unsupported fixed-width update".to_owned())?;
        let updated = if k <= 8 {
            self.fx("calc", vec![target.clone(), rhs], &[k.into(), id, 0], span)
        } else {
            self.round(
                E::Binary {
                    left: Box::new(target.clone()),
                    operator: op,
                    right: Box::new(rhs),
                    span,
                },
                k,
                span,
            )
        };
        let assign = E::Assignment {
            target: Box::new(target.clone()),
            operator: AssignmentOperator::Assign,
            value: Box::new(updated),
            span,
        };
        if post && k <= 8 {
            return Ok(self.fx(
                "calc",
                vec![assign, num(1, span)],
                &[k.into(), 1 - id, 1],
                span,
            ));
        }
        if post {
            return Ok(self.fx("previousFloat", vec![target.clone(), assign], &[], span));
        }
        Ok(assign)
    }
    fn raw(&mut self, e: &mut E, want: &str) -> Res<String> {
        let span = e.span();
        let result = match e {
            E::Integer { .. } => "int".into(),
            E::Float { .. } => "double".into(),
            E::String { .. } => "String".into(),
            E::Bool { .. } => "bool".into(),
            E::Character { .. } | E::Null { .. } => String::new(),
            E::FormattedString { parts, .. } => {
                for part in parts {
                    if let FormattedStringPart::Expression(x) = part {
                        let t = self.expr(x, "")?;
                        if self.k(&t) == 8 {
                            *x = self.fx("format", vec![x.clone()], &[8], x.span());
                        }
                    }
                }
                "String".into()
            }
            E::Name(n) => {
                if n.text.starts_with("$uint64:") {
                    return self.err(span, "integer literal requires Uint64");
                } else {
                    self.resolve(&n.text)
                }
            }
            E::Group { expression, .. } | E::Const { expression, .. } => {
                self.expr(expression, want)?
            }
            E::Await { expression, .. } => {
                // Conversion belongs to the resolved value, never the Future.
                self.expr(expression, "")?;
                String::new()
            }
            E::TypeAssert {
                expression, target, ..
            } => {
                let t = self.erase(target);
                let src = self.expr(expression, "")?;
                let k = self.k(&t);
                if k > 0 {
                    self.convert(expression, &src, k, true, 0)?;
                    *e = (**expression).clone();
                }
                t
            }
            E::Closure {
                captures,
                capture_types,
                ..
            } => {
                for t in capture_types {
                    self.erase(t);
                }
                for c in captures {
                    self.expr(c, "")?;
                }
                String::new()
            }
            E::ClosureSelf { ty, .. } | E::ClosureCapture { ty, .. } => self.erase(ty),
            E::CellNew {
                value, value_type, ..
            } => {
                let t = self.erase(value_type);
                self.expr(value, &t)?;
                t
            }
            E::NamedArgument { value, .. } => self.expr(value, want)?,
            E::CellGet {
                cell, value_type, ..
            } => {
                self.expr(cell, "")?;
                self.erase(value_type)
            }
            E::CellSet {
                cell,
                value,
                value_type,
                ..
            } => {
                self.expr(cell, "")?;
                let t = self.erase(value_type);
                self.expr(value, &t)?;
                t
            }
            E::Lambda {
                parameters,
                body,
                local_type,
                ..
            } => {
                self.enter();
                if let Some(t) = local_type {
                    self.erase(t);
                }
                for p in parameters {
                    self.parameter(p)?;
                }
                self.block(body)?;
                self.leave();
                String::new()
            }
            E::TypeApply {
                callee, arguments, ..
            } => {
                for t in arguments {
                    self.erase(t);
                }
                self.expr(callee, "")?
            }
            E::ListLiteral { elements, .. } => {
                for x in elements {
                    self.expr(x, "")?;
                }
                String::new()
            }
            E::MapLiteral {
                entries,
                key_type,
                value_type,
                ..
            } => {
                let key = key_type.as_mut().map(|t| self.erase(t)).unwrap_or_default();
                let val = value_type
                    .as_mut()
                    .map(|t| self.erase(t))
                    .unwrap_or_default();
                for (a, b) in entries {
                    self.expr(a, &key)?;
                    self.expr(b, &val)?;
                }
                String::new()
            }
            E::Index { object, index, .. } | E::SafeIndex { object, index, .. } => {
                let t = self.expr(object, "")?;
                self.expr(index, "int")?;
                if let Some(&id) = self.p.elements.get(&t) {
                    self.ty(id)
                } else {
                    self.symbols
                        .lookup(&self.symbols.functions, &t, "__get__")
                        .map(|f| f.result.clone())
                        .unwrap_or_default()
                }
            }
            E::Member { object, member, .. } | E::SafeMember { object, member, .. } => {
                let t = self.expr(object, "")?;
                let k = self.k(&t);
                let n = &member.text;
                if k > 0 && matches!(&**object,E::Name(x) if self.k(&x.text)>0) {
                    let (node, ty) = match n.as_str() {
                        "bits" | "bitWidth" | "sizeInBits" => {
                            (num(bits(k) as i64, span), "int".to_string())
                        }
                        "bytes" | "sizeInBytes" => {
                            (num((bits(k) / 8) as i64, span), "int".to_string())
                        }
                        "minValue" | "maxValue" | "min" | "max" => {
                            let low = n.starts_with("min");
                            if k <= 8 {
                                let (lo, hi) = range(k);
                                (num((if low { lo } else { hi }) as i64, span), t)
                            } else {
                                let max = match k {
                                    9 => 65504.0,
                                    10 => f32::from_bits(0x7f7f0000) as f64,
                                    11 => f32::MAX as f64,
                                    _ => f64::MAX,
                                };
                                (
                                    E::Float {
                                        value: if low { -max } else { max },
                                        span,
                                    },
                                    t,
                                )
                            }
                        }
                        _ => return self.err(span, &format!("unknown scalar constant {n}")),
                    };
                    *e = node;
                    ty
                } else {
                    self.symbols.field(&t, n)
                }
            }
            E::Call {
                callee, arguments, ..
            } => {
                let (t, v) = self.invocation(callee, arguments, span)?;
                if let Some(v) = v {
                    *e = v;
                }
                t
            }
            E::Binary {
                left,
                right,
                operator,
                ..
            } => {
                let (t, v) = self.binary(left, *operator, right, span)?;
                if let Some(v) = v {
                    *e = v;
                }
                t
            }
            E::Conditional {
                condition,
                then_expression,
                else_expression,
                ..
            } => {
                self.expr(condition, "")?;
                let t = self.expr(then_expression, want)?;
                let u = self.expr(else_expression, if want.is_empty() { &t } else { want })?;
                if t.is_empty() {
                    u
                } else {
                    t
                }
            }
            E::NullCoalesce { left, right, .. } => {
                let t = self.expr(left, "")?;
                let u = self.expr(right, if want.is_empty() { &t } else { want })?;
                if t.is_empty() {
                    u
                } else {
                    t
                }
            }
            E::Assignment {
                target,
                operator,
                value,
                ..
            } => {
                let t = self.expr(target, "")?;
                let k = self.k(&t);
                let op = assign_op(*operator);
                let shift = matches!(
                    op,
                    Some(
                        BinaryOperator::ShiftLeft
                            | BinaryOperator::ShiftRight
                            | BinaryOperator::UnsignedShiftRight
                    )
                );
                self.expr(value, if shift { "" } else { &t })?;
                if let Some(op) = op.filter(|_| k > 0) {
                    *e = self.update(target, k, op, (**value).clone(), span, false)?;
                }
                t
            }
            E::Unary {
                operand, operator, ..
            } => {
                use UnaryOperator::*;
                let t = self.expr(operand, "")?;
                let k = self.k(&t);
                if k > 0 {
                    match operator {
                        PreIncrement | PreDecrement => {
                            let op = if *operator == PreIncrement {
                                BinaryOperator::Add
                            } else {
                                BinaryOperator::Subtract
                            };
                            *e = self.update(operand, k, op, one(k, span), span, false)?;
                        }
                        Negate if k <= 8 => {
                            *e = self.fx(
                                "calc",
                                vec![num(0, span), (**operand).clone()],
                                &[k.into(), 1, 0],
                                span,
                            )
                        }
                        BitwiseNot if k <= 8 => {
                            *e = self.fx("cast", vec![e.clone()], &[7, k.into(), 1], span)
                        }
                        _ => (),
                    }
                }
                t
            }
            E::Postfix {
                operand, operator, ..
            } => {
                use PostfixOperator::*;
                let t = self.expr(operand, "")?;
                let k = self.k(&t);
                if k > 0 && *operator != NullAssert {
                    let op = if *operator == Increment {
                        BinaryOperator::Add
                    } else {
                        BinaryOperator::Subtract
                    };
                    *e = self.update(operand, k, op, one(k, span), span, true)?;
                }
                t
            }
        };
        Ok(result)
    }
}
fn one(k: u8, span: Span) -> E {
    if k > 8 {
        E::Float { value: 1.0, span }
    } else {
        num(1, span)
    }
}
fn stable_address(e: &E) -> bool {
    match e {
        E::Name(_) | E::Integer { .. } | E::ClosureCapture { .. } => true,
        E::Member { object, .. } => stable_address(object),
        E::Index { object, index, .. } => stable_address(object) && stable_address(index),
        E::CellGet { cell, .. } => stable_address(cell),
        _ => false,
    }
}
