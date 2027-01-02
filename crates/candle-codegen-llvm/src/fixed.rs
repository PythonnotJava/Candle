//! Specialize compiler-generated calls to the typed_data scalar wrappers.
//! The slow edge still enters the original wrapper, with its RangeError and
//! Candle exception handling. No additional blocks are introduced in callers.
use candle_cir::{CirType as T, Function, Instruction as I, ValueId};
use std::collections::{BTreeSet, HashMap};
use std::fmt::Write;

#[derive(Clone, Copy)]
enum Method {
    Calc,
    Cast,
    Compare,
    ToDouble,
    Round,
    Bits,
    Float,
}

fn recognize(f: &Function, signatures: &HashMap<&str, &Function>) -> Option<Method> {
    use Method::*;
    use T::{Double as D, Int as N};
    let (module, method) = f
        .name
        .strip_prefix("__candle_m")?
        .split_once("_FixedOps__")?;
    module.parse::<u32>().ok()?;
    let (kind, target, params, ret, count): (_, _, &[T], _, _) = match method {
        "calc" => (Calc, "td_fx_calc", &[N; 5], N, 2),
        "cast" => (Cast, "td_fx_cast", &[N; 4], N, 2),
        "compare" => (Compare, "td_fx_compare", &[N; 3], N, 1),
        "toDouble" => (ToDouble, "td_fx_to_f", &[N; 2], D, 1),
        "roundFloat" => (Round, "td_fx_round", &[D, N], D, 1),
        "floatBits" => (Bits, "td_fx_bits", &[D, N], N, 1),
        "bitsFloat" => (Float, "td_fx_float", &[N; 2], D, 1),
        _ => return None,
    };
    let abi = *signatures.get(target)?;
    let signature = |g: &Function| {
        g.return_type == ret && g.parameters.iter().map(|p| p.ty).eq(params.iter().copied())
    };
    if !abi.is_external || !signature(abi) || !signature(f) {
        return None;
    }
    let calls = f
        .blocks
        .iter()
        .flat_map(|b| &b.instructions)
        .filter_map(|i| {
            if let I::Call { function, .. } = i {
                Some(function.as_str())
            } else {
                None
            }
        });
    calls.eq(std::iter::repeat_n(target, count)).then_some(kind)
}

#[derive(Default)]
pub(super) struct Plan {
    methods: HashMap<String, Method>,
    helpers: BTreeSet<Integer>,
}

impl Plan {
    pub(super) fn new(signatures: &HashMap<&str, &Function>) -> Self {
        let methods = signatures
            .values()
            .filter_map(|f| recognize(f, signatures).map(|kind| (f.name.clone(), kind)))
            .collect();
        Self {
            methods,
            helpers: BTreeSet::new(),
        }
    }

    pub(super) fn function(&mut self) -> Lower<'_> {
        Lower {
            plan: self,
            constants: HashMap::new(),
            pending: None,
        }
    }

    pub(super) fn finish(self, out: &mut String) {
        for helper in self.helpers {
            helper.emit(out);
        }
    }
}

pub(super) struct Lower<'a> {
    plan: &'a mut Plan,
    constants: HashMap<ValueId, i64>,
    // The immediately following ExceptionHas can use the overflow flag
    // directly. Never carry the flag across instructions or block boundaries.
    pending: Option<Option<ValueId>>,
}

impl Lower<'_> {
    pub(super) fn begin_block(&mut self) {
        self.pending = None;
    }

    pub(super) fn emit(&mut self, out: &mut String, i: &I) -> bool {
        if self.plan.methods.is_empty() {
            return false;
        }
        let pending = self.pending.take();
        match i {
            I::ConstInt { result, value } => {
                self.constants.insert(*result, *value);
            }
            I::ExceptionHas { result } => {
                if let Some(flag) = pending {
                    if let Some(id) = flag {
                        writeln!(out, "  %v{result} = extractvalue {{i64, i1}} %fx{id}, 1")
                            .unwrap();
                    } else {
                        writeln!(out, "  %v{result} = or i1 false, false").unwrap();
                    }
                    return true;
                }
            }
            I::Call {
                function,
                arguments,
                result: Some(id),
            } => {
                if let Some(&method) = self.plan.methods.get(function) {
                    self.pending = self.call(out, method, function, arguments, *id);
                    return self.pending.is_some();
                }
            }
            _ => {}
        }
        false
    }

    fn call(
        &mut self,
        out: &mut String,
        method: Method,
        callee: &str,
        args: &[ValueId],
        id: ValueId,
    ) -> Option<Option<ValueId>> {
        let constant = |n: usize| self.constants.get(args.get(n)?).copied();
        let x = *args.first()?;
        match method {
            Method::Cast | Method::Calc => {
                let (src, dst, op, mode) = if matches!(method, Method::Calc) {
                    (constant(2)?, constant(2)?, constant(3)?, constant(4)?)
                } else {
                    (constant(1)?, constant(2)?, -1, constant(3)?)
                };
                if !(1..=8).contains(&src)
                    || !(1..=8).contains(&dst)
                    || !(0..=2).contains(&mode)
                    || (matches!(method, Method::Calc) && !(0..=2).contains(&op))
                {
                    return None;
                }
                let helper = Integer {
                    callee: callee.to_owned(),
                    src,
                    dst,
                    op,
                    mode,
                };
                let y = args[1];
                writeln!(
                    out,
                    "  %fx{id} = call {{i64, i1}} @{}(i64 %v{x}, i64 %v{y})",
                    helper.name()
                )
                .unwrap();
                writeln!(out, "  %v{id} = extractvalue {{i64, i1}} %fx{id}, 0").unwrap();
                self.plan.helpers.insert(helper);
                return Some(Some(id));
            }
            Method::Compare => {
                let sign = if constant(2)? == 8 { "u" } else { "s" };
                let y = args[1];
                writeln!(out, "  %gt{id} = icmp {sign}gt i64 %v{x}, %v{y}").unwrap();
                writeln!(out, "  %lt{id} = icmp {sign}lt i64 %v{x}, %v{y}").unwrap();
                writeln!(out, "  %cmp{id} = select i1 %gt{id}, i64 1, i64 0").unwrap();
                writeln!(out, "  %v{id} = select i1 %lt{id}, i64 -1, i64 %cmp{id}").unwrap();
            }
            Method::ToDouble => {
                let sign = if constant(1)? == 8 { "u" } else { "s" };
                writeln!(out, "  %v{id} = {sign}itofp i64 %v{x} to double").unwrap();
            }
            _ => match (method, constant(1)?) {
                (Method::Round, 11) => {
                    writeln!(out, "  %single{id} = fptrunc double %v{x} to float").unwrap();
                    writeln!(out, "  %v{id} = fpext float %single{id} to double").unwrap();
                }
                (Method::Round, 12) => {
                    writeln!(out, "  %v{id} = bitcast double %v{x} to double").unwrap()
                }
                (Method::Bits, 11) => {
                    writeln!(out, "  %single{id} = fptrunc double %v{x} to float").unwrap();
                    writeln!(out, "  %bits{id} = bitcast float %single{id} to i32").unwrap();
                    writeln!(out, "  %v{id} = zext i32 %bits{id} to i64").unwrap();
                }
                (Method::Bits, 12) => {
                    writeln!(out, "  %v{id} = bitcast double %v{x} to i64").unwrap()
                }
                (Method::Float, 11) => {
                    writeln!(out, "  %bits{id} = trunc i64 %v{x} to i32").unwrap();
                    writeln!(out, "  %single{id} = bitcast i32 %bits{id} to float").unwrap();
                    writeln!(out, "  %v{id} = fpext float %single{id} to double").unwrap();
                }
                (Method::Float, 12) => {
                    writeln!(out, "  %v{id} = bitcast i64 %v{x} to double").unwrap()
                }
                _ => return None,
            },
        }
        Some(None)
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Integer {
    callee: String,
    src: i64,
    dst: i64,
    op: i64, // -1 for casts
    mode: i64,
}

impl Integer {
    fn name(&self) -> String {
        format!(
            ".candle.{}.{}.{}.{}.{}",
            self.callee,
            self.src,
            self.dst,
            self.op + 1,
            self.mode
        )
    }

    fn emit(&self, out: &mut String) {
        let Self {
            ref callee,
            src,
            dst,
            op,
            mode,
        } = *self;
        let width = 8 << ((dst - 1) / 2);
        let signed = dst & 1 == 1;
        let operation = match op {
            0 => "add",
            1 => "sub",
            2 => "mul",
            _ => "add",
        };
        writeln!(
            out,
            "define private {{i64, i1}} @{}(i64 %x, i64 %y) alwaysinline {{\nentry:",
            self.name()
        )
        .unwrap();
        if mode == 1 {
            // Modulo arithmetic uses just the low bits, independent of sign.
            let rhs = if op < 0 { "0" } else { "%y" };
            writeln!(out, "  %low = {operation} i64 %x, {rhs}").unwrap();
            if width == 64 {
                out.push_str("  %value = add i64 %low, 0\n");
            } else {
                let ext = if signed { "sext" } else { "zext" };
                writeln!(out, "  %narrow = trunc i64 %low to i{width}").unwrap();
                writeln!(out, "  %value = {ext} i{width} %narrow to i64").unwrap();
            }
        } else {
            // The exact integer range of each operation fits signed i128,
            // except for unsigned multiplication, which uses unsigned i128.
            let ext = if src & 1 == 1 { "sext" } else { "zext" };
            let upper = 1i128 << (width - i32::from(signed));
            let lo = if signed { -upper } else { 0 };
            let hi = upper - 1;
            writeln!(out, "  %a = {ext} i64 %x to i128").unwrap();
            if op < 0 {
                out.push_str("  %wide = add i128 %a, 0\n");
            } else {
                writeln!(out, "  %b = {ext} i64 %y to i128").unwrap();
                writeln!(out, "  %wide = {operation} i128 %a, %b").unwrap();
            }
            let cmp = if op == 2 && !signed { "u" } else { "s" };
            writeln!(out, "  %below = icmp {cmp}lt i128 %wide, {lo}").unwrap();
            writeln!(out, "  %above = icmp {cmp}gt i128 %wide, {hi}").unwrap();
            if mode == 2 {
                writeln!(out, "  %floor = select i1 %below, i128 {lo}, i128 %wide").unwrap();
                writeln!(out, "  %clamped = select i1 %above, i128 {hi}, i128 %floor").unwrap();
                out.push_str("  %value = trunc i128 %clamped to i64\n");
            } else {
                out.push_str(
                    "  %bad = or i1 %below, %above\n  br i1 %bad, label %fail, label %ok\nfail:\n",
                );
                let args = if op < 0 {
                    format!("i64 %x, i64 {src}, i64 {dst}, i64 0")
                } else {
                    format!("i64 %x, i64 %y, i64 {dst}, i64 {op}, i64 0")
                };
                writeln!(out, "  %fallback = call i64 @{callee}({args})").unwrap();
                out.push_str("  %error = call i1 @candle_rt_exception_has()\n  %failed = insertvalue {i64, i1} zeroinitializer, i64 %fallback, 0\n  %pair = insertvalue {i64, i1} %failed, i1 %error, 1\n  ret {i64, i1} %pair\nok:\n  %value = trunc i128 %wide to i64\n");
            }
        }
        out.push_str("  %result = insertvalue {i64, i1} zeroinitializer, i64 %value, 0\n  ret {i64, i1} %result\n}\n\n");
    }
}
