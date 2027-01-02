//! Lower allocation-free scalar operations directly on the Wasm value stack.
use super::*;
use wasm_encoder::Function as Body;

/// Replace the portable typed_data byte-buffer round trips. Require the
/// imported wrapper, scalar signature and exact buffer access sequence.
/// This leaves a user's similarly named methods alone.
pub(super) fn bit_cast(f: &Function) -> Option<Body> {
    let (id, method) = f
        .name
        .strip_prefix("__candle_m")?
        .split_once("_FixedOps__")?;
    if id.parse::<u32>().is_err() || f.parameters.len() != 1 {
        return None;
    }
    let (width, encode) = match method {
        "raw32" => (4, true),
        "raw64" => (8, true),
        "from32" => (4, false),
        "from64" => (8, false),
        _ => return None,
    };
    let (src, dst, calls) = if encode {
        (T::Double, T::Int, ["td_alloc", "td_put_f", "td_get_i"])
    } else {
        (T::Int, T::Double, ["td_alloc", "td_put_i", "td_get_f"])
    };
    let mut names = calls.into_iter();
    let mut constants = [width, 0, width, 1, 0, width, 1].into_iter();
    if f.parameters[0].ty != src || f.return_type != dst {
        return None;
    }
    for op in f.blocks.iter().flat_map(|b| &b.instructions) {
        match op {
            I::Call { function, .. } if names.next() == Some(function.as_str()) => {}
            I::ConstInt { value, .. } if constants.next() == Some(*value) => {}
            I::Load { .. } | I::Store { .. } | I::ExceptionHas { .. } => {}
            _ => return None,
        }
    }
    if names.next().is_some() || constants.next().is_some() {
        return None;
    }
    let mut body = Body::new([]);
    body.instruction(&W::LocalGet(0));
    match (width, encode) {
        (4, true) => body
            .instruction(&W::F32DemoteF64)
            .instruction(&W::I32ReinterpretF32)
            .instruction(&W::I64ExtendI32U),
        (4, false) => body
            .instruction(&W::I32WrapI64)
            .instruction(&W::F32ReinterpretI32)
            .instruction(&W::F64PromoteF32),
        (_, true) => body.instruction(&W::I64ReinterpretF64),
        (_, false) => body.instruction(&W::F64ReinterpretI64),
    };
    body.instruction(&W::End);
    Some(body)
}

#[derive(Clone, Copy)]
pub(super) enum Method {
    Calc,
    Cast,
    Round,
}

/// CIR does not retain source paths. Require the SDK's checked buffer wrappers
/// in the same mangled module in addition to the selected method's signature.
pub(super) fn candidates(m: &Module) -> HashMap<String, Method> {
    let mut verified = HashMap::<&str, u8>::new();
    for f in &m.functions {
        if let Some((class, _)) = f
            .name
            .split_once("__raw")
            .or_else(|| f.name.split_once("__from"))
        {
            if bit_cast(f).is_some() {
                *verified.entry(class).or_default() += 1;
            }
        }
    }
    let mut result = HashMap::new();
    for f in &m.functions {
        let Some((class, method)) = f.name.rsplit_once("__") else {
            continue;
        };
        if verified.get(class) != Some(&4) || f.is_external {
            continue;
        }
        let (target, args, ret): (_, &[T], _) = match method {
            "calc" => (Method::Calc, &[T::Int; 5], T::Int),
            "cast" => (Method::Cast, &[T::Int; 4], T::Int),
            "roundFloat" => (Method::Round, &[T::Double, T::Int], T::Double),
            _ => continue,
        };
        if f.return_type == ret && f.parameters.iter().map(|p| p.ty).eq(args.iter().copied()) {
            result.insert(f.name.clone(), target);
        }
    }
    result
}

impl Emitter<'_> {
    /// Only lower operations that cannot throw. Checked and saturating modes
    /// keep the complete Candle implementation, as do nonconstant selectors.
    pub(super) fn fixed_call(
        &mut self,
        function: &str,
        args: &[ValueId],
        dst: ValueId,
        constants: &HashMap<ValueId, i64>,
    ) -> bool {
        let Some(&method) = self.link.fixed.get(function) else {
            return false;
        };
        let integer = |id: &ValueId| constants.get(id).copied().unwrap_or(-1);
        let kind = match (method, args) {
            (Method::Round, [x, k]) if matches!(integer(k), 11 | 12) => {
                self.get(*x);
                if integer(k) == 11 {
                    self.op(W::F32DemoteF64);
                    self.op(W::F64PromoteF32);
                }
                self.set(dst);
                return true;
            }
            (Method::Calc, [x, y, k, op, mode])
                if integer(mode) == 1 && (1..=8).contains(&integer(k)) =>
            {
                let arithmetic = match integer(op) {
                    0 => W::I64Add,
                    1 => W::I64Sub,
                    2 => W::I64Mul,
                    _ => return false,
                };
                self.get(*x);
                self.get(*y);
                self.op(arithmetic);
                integer(k)
            }
            (Method::Cast, [x, src, k, mode])
                if integer(mode) == 1
                    && (1..=8).contains(&integer(src))
                    && (1..=8).contains(&integer(k)) =>
            {
                self.get(*x);
                integer(k)
            }
            _ => return false,
        };
        match kind {
            1 => self.op(W::I64Extend8S),
            3 => self.op(W::I64Extend16S),
            5 => self.op(W::I64Extend32S),
            2 | 4 | 6 => {
                self.i64((1_i64 << (8 << ((kind - 1) / 2))) - 1);
                self.op(W::I64And);
            }
            _ => {}
        }
        self.set(dst);
        true
    }
}
