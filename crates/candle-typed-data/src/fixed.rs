//! Fixed arithmetic on unboxed i64/f64 carriers. Unsigned 64-bit values retain
//! every bit. All modes share the same operation and range implementation.

#[derive(Clone, Copy)]
struct Integer {
    width: u32,
    signed: bool,
}

impl Integer {
    #[inline]
    fn new(id: i64) -> Option<Self> {
        if !(1..=8).contains(&id) {
            return None;
        }
        Some(Self {
            width: 8 << ((id - 1) / 2),
            signed: id & 1 == 1,
        })
    }

    #[inline]
    fn bounds(self) -> (i128, i128) {
        let span = 1_i128 << (self.width - u32::from(self.signed));
        (if self.signed { -span } else { 0 }, span - 1)
    }

    #[inline]
    fn wrap(self, value: i64) -> i64 {
        let shift = 64 - self.width;
        if self.signed {
            (value << shift) >> shift
        } else {
            (((value as u64) << shift) >> shift) as i64
        }
    }

    #[inline]
    fn wide(self, value: i64) -> i128 {
        if self.signed {
            value as i128
        } else {
            value as u64 as i128
        }
    }

    #[inline]
    fn finish(self, value: i128, mode: i64) -> i64 {
        if mode == 1 {
            return self.wrap(value as i64);
        }
        let (lo, hi) = self.bounds();
        match mode {
            0 => value as i64, // caller already checked with mode 3
            2 => value.clamp(lo, hi) as i64,
            3 => (lo <= value && value <= hi) as i64,
            _ => 0,
        }
    }
}

/// Evaluate an integer operation. Mode 3 is the validity predicate. It does
/// not reserve an out-of-band scalar bit pattern, even for 64-bit integers.
#[inline]
pub fn td_fx_calc(a: i64, b: i64, kind: i64, op: i64, mode: i64) -> i64 {
    let Some(t) = Integer::new(kind) else {
        return 0;
    };
    if matches!(op, 5 | 6 | 10) && !(0..i64::from(t.width)).contains(&b) {
        return 0;
    }
    let value = match op {
        0 => t.wide(a) + t.wide(b),
        1 => t.wide(a) - t.wide(b),
        2 if mode == 1 => return t.wrap(a.wrapping_mul(b)),
        // Unsigned 64 x 64 is the only product which can exceed positive i128.
        // A saturated intermediate still preserves range and clipping behavior.
        2 => t.wide(a).saturating_mul(t.wide(b)),
        3 | 4 | 11 if b == 0 => return 0,
        3 => t.wide(a) / t.wide(b),
        4 => t.wide(a) % t.wide(b),
        5 => t.wide(a) << b,
        6 => t.wide(a) >> b,
        7 => t.wide(a & b),
        8 => t.wide(a | b),
        9 => t.wide(a ^ b),
        10 => t.wide(t.wrap((((a as u64) & (u64::MAX >> (64 - t.width))) >> b) as i64)),
        11 => {
            let x = t.wide(a);
            let y = t.wide(b);
            x / y - i128::from((x < 0) != (y < 0) && x % y != 0)
        }
        _ => return 0,
    };
    t.finish(value, mode)
}

#[inline]
pub fn td_fx_cast(value: i64, src: i64, dst: i64, mode: i64) -> i64 {
    let (Some(s), Some(d)) = (Integer::new(src), Integer::new(dst)) else {
        return 0;
    };
    d.finish(s.wide(value), mode)
}

#[inline]
pub fn td_fx_from_f(value: f64, dst: i64, mode: i64) -> i64 {
    let Some(d) = Integer::new(dst) else { return 0 };
    if !value.is_finite() {
        return 0;
    }
    // Outside the i128 range the ULP exceeds 2^64: the low bits are all zero.
    if mode == 1 && value.abs() >= (1_u128 << 127) as f64 {
        return 0;
    }
    d.finish(value as i128, mode)
}

#[inline]
pub fn td_fx_to_f(value: i64, src: i64) -> f64 {
    if src == 8 {
        value as u64 as f64
    } else {
        value as f64
    }
}

#[inline]
pub fn td_fx_compare(a: i64, b: i64, kind: i64) -> i64 {
    if kind == 8 {
        (a as u64).cmp(&(b as u64)) as i64
    } else {
        a.cmp(&b) as i64
    }
}

/// Encode binary16 or bfloat16 directly from binary64 using round-to-nearest,
/// ties-to-even. Going through f32 would round a second time at midpoints.
#[inline]
fn narrow(value: f64, precision: u32, bias: i32) -> i64 {
    let raw = value.to_bits();
    let sign = ((raw >> 48) & 0x8000) as i64;
    let exp = ((raw >> 52) & 2047) as i32;
    let tail = raw & ((1 << 52) - 1);
    let infinity = (2 * i64::from(bias) + 1) << precision;
    if exp == 2047 && tail != 0 {
        return sign | infinity | (1 << (precision - 1)) | (tail >> (52 - precision)) as i64;
    }
    let e = exp - 1023;
    if e > bias {
        return sign | infinity;
    }
    let shift = 52 - precision + (1 - bias - e).max(0) as u32;
    if shift > 53 {
        return sign;
    }
    let mantissa = (1_u64 << 52) | tail;
    let hi = mantissa >> shift;
    let lo = mantissa & ((1_u64 << shift) - 1);
    let half = 1_u64 << (shift - 1);
    let increment = i64::from(lo > half || lo == half && hi & 1 != 0);
    let base = i64::from((e + bias - 1).max(0)) << precision;
    sign | (base + hi as i64 + increment)
}

#[inline]
pub fn td_fx_bits(value: f64, kind: i64) -> i64 {
    match kind {
        9 => narrow(value, 10, 15),
        10 => narrow(value, 7, 127),
        11 => (value as f32).to_bits() as i64,
        12 => value.to_bits() as i64,
        _ => 0,
    }
}

/// Decode any 16-bit input including signed zeros, subnormals and quiet NaNs.
#[inline]
fn widen(value: u64, precision: u32, bias: u64) -> f64 {
    let sign = (value & 0x8000) << 48;
    let exp = (value & 0x7fff) >> precision;
    let tail = value & ((1_u64 << precision) - 1);
    if exp == 0 {
        let unit = f64::from_bits((1024 - bias - precision as u64) << 52);
        let abs = tail as f64 * unit;
        return if sign == 0 { abs } else { -abs };
    }
    let fraction = tail << (52 - precision);
    if exp == bias * 2 + 1 {
        let quiet = u64::from(tail != 0) << 51;
        return f64::from_bits(sign | (2047 << 52) | fraction | quiet);
    }
    f64::from_bits(sign | ((exp + 1023 - bias) << 52) | fraction)
}

#[inline]
pub fn td_fx_float(value: i64, kind: i64) -> f64 {
    match kind {
        9 => widen(value as u64, 10, 15),
        10 => widen(value as u64, 7, 127),
        11 => f32::from_bits(value as u32) as f64,
        12 => f64::from_bits(value as u64),
        _ => f64::NAN,
    }
}

#[inline]
pub fn td_fx_round(value: f64, kind: i64) -> f64 {
    match kind {
        9 => widen(narrow(value, 10, 15) as u64, 10, 15),
        10 => widen(narrow(value, 7, 127) as u64, 7, 127),
        11 => value as f32 as f64,
        _ => value,
    }
}
