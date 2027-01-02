//! Exhaustive storage and arithmetic agreement with native Rust scalar types.
use candle_typed_data::{
    td_fx_bits, td_fx_calc, td_fx_cast, td_fx_compare, td_fx_float, td_fx_from_f, td_fx_round,
    td_fx_to_f,
};

#[test]
fn every_8bit_operand_pair() {
    macro_rules! pairs {
        ($ty:ty, $kind:literal) => {
            for x in <$ty>::MIN..=<$ty>::MAX {
                for y in <$ty>::MIN..=<$ty>::MAX {
                    let calc = |op, mode| td_fx_calc(x as i64, y as i64, $kind, op, mode);
                    assert_eq!(td_fx_compare(x as i64, y as i64, $kind), x.cmp(&y) as i64);
                    for (op, checked, wrapped, clipped) in [
                        (0, x.checked_add(y), x.wrapping_add(y), x.saturating_add(y)),
                        (1, x.checked_sub(y), x.wrapping_sub(y), x.saturating_sub(y)),
                        (2, x.checked_mul(y), x.wrapping_mul(y), x.saturating_mul(y)),
                    ] {
                        assert_eq!(calc(op, 3) != 0, checked.is_some());
                        if let Some(valid) = checked {
                            assert_eq!(calc(op, 0), valid as i64);
                        }
                        assert_eq!(calc(op, 1), wrapped as i64);
                        assert_eq!(calc(op, 2), clipped as i64);
                    }
                    assert_eq!(calc(3, 3) != 0, x.checked_div(y).is_some());
                    if y != 0 {
                        assert_eq!(calc(3, 1), x.wrapping_div(y) as i64);
                        assert_eq!(calc(4, 0), x.wrapping_rem(y) as i64);
                        let q = f64::floor(x as f64 / y as f64) as i64;
                        assert_eq!(calc(11, 1), q as $ty as i64);
                    } else {
                        for op in [3, 4, 11] {
                            assert_eq!(calc(op, 3), 0);
                        }
                    }
                    for (op, expected) in [(7, x & y), (8, x | y), (9, x ^ y)] {
                        assert_eq!(calc(op, 0), expected as i64);
                        assert_eq!(calc(op, 3), 1);
                    }
                    if (0..8).contains(&y) {
                        let product = (x as i64) << y;
                        assert_eq!(calc(5, 3) != 0, <$ty>::try_from(product).is_ok());
                        assert_eq!(calc(5, 1), (x << y) as i64);
                        assert_eq!(calc(6, 0), (x >> y) as i64);
                        assert_eq!(calc(10, 0), ((x as u8 >> y) as $ty) as i64);
                    } else {
                        for op in [5, 6, 10] {
                            assert_eq!(calc(op, 3), 0);
                        }
                    }
                }
            }
        };
    }
    pairs!(i8, 1);
    pairs!(u8, 2);
}

#[test]
fn all_half_encodings_roundtrip_and_match_exact_values() {
    for kind in [9, 10] {
        let (fraction, bias) = if kind == 9 { (10, 15) } else { (7, 127) };
        for raw in 0..=65535i64 {
            let actual = td_fx_float(raw, kind);
            let sign = if raw & 32768 == 0 { 1.0 } else { -1.0 };
            let exp = ((raw & 32767) >> fraction) as i32;
            let tail = raw & ((1 << fraction) - 1);
            if exp == bias * 2 + 1 && tail != 0 {
                assert!(actual.is_nan());
                assert!(td_fx_float(td_fx_bits(actual, kind), kind).is_nan());
                continue;
            }
            let expected = match exp {
                0 => sign * tail as f64 * 2f64.powi(1 - bias - fraction),
                n if n == 2 * bias + 1 => sign * f64::INFINITY,
                n => sign * (1. + tail as f64 / 2f64.powi(fraction)) * 2f64.powi(n - bias),
            };
            assert_eq!(expected.to_bits(), actual.to_bits());
            assert_eq!(td_fx_bits(actual, kind), raw);
            // For all finite positive adjacent pairs, verify immediate neighbours
            // on both sides of the midpoint, including the subnormal boundary.
            if raw < ((bias * 2 + 1) << fraction) as i64 - 1 {
                let next = td_fx_float(raw + 1, kind);
                let mid = (actual + next) * 0.5;
                assert_eq!(td_fx_bits(mid, kind), raw + (raw & 1));
                assert_eq!(td_fx_bits(f64::from_bits(mid.to_bits() - 1), kind), raw);
                assert_eq!(td_fx_bits(f64::from_bits(mid.to_bits() + 1), kind), raw + 1);
            }
        }
    }
    assert_eq!(td_fx_round(65519., 9), 65504.);
    assert_eq!(td_fx_round(-65520., 9), f64::NEG_INFINITY);
    assert_eq!(td_fx_round(0.1, 11), 0.1f32 as f64);
}

#[test]
fn narrowing_bounds_and_high_unsigned_values() {
    for kind in 1..=8 {
        let width = 8 << ((kind - 1) / 2);
        let limit = 1i128 << (width - (kind & 1));
        let lo = if kind & 1 == 0 { 0 } else { -limit };
        for number in [
            lo - 1,
            lo,
            lo + 1,
            limit - 1,
            limit,
            i64::MAX as i128,
            u64::MAX as i128,
        ] {
            if number < i64::MIN as i128 || number > u64::MAX as i128 {
                continue;
            }
            let src = if number > i64::MAX as i128 { 8 } else { 7 };
            let valid = (lo..limit).contains(&number);
            assert_eq!(td_fx_cast(number as i64, src, kind, 3) != 0, valid);
            assert_eq!(
                td_fx_cast(number as i64, src, kind, 2),
                number.clamp(lo, limit - 1) as i64
            );
            let rounded = ((number - lo).rem_euclid(limit - lo) + lo) as i64;
            assert_eq!(td_fx_cast(number as i64, src, kind, 1), rounded);
        }
    }
    for n in [
        0.,
        -0.99,
        123.75,
        -78.77,
        1e13,
        2f64.powi(64),
        f64::MAX,
        -f64::MAX,
    ] {
        assert_eq!(td_fx_from_f(n, 8, 2), n as u64 as i64);
        assert_eq!(td_fx_from_f(n, 7, 2), n as i64);
    }
    for n in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
        assert_eq!(td_fx_from_f(n, 7, 3), 0);
    }
    assert_eq!(td_fx_to_f(-1, 8), u64::MAX as f64);
    assert_eq!(td_fx_compare(-1, 0, 8), 1);
    assert_eq!(td_fx_calc(-1, -1, 8, 2, 1), 1);
    assert_eq!(td_fx_calc(-1, -1, 8, 2, 2), -1);
    assert_eq!(td_fx_calc(-1, -1, 8, 2, 3), 0);
    assert_eq!(td_fx_calc(i64::MIN, -1, 7, 3, 2), i64::MAX);
    assert_eq!(td_fx_calc(i64::MIN, -1, 7, 3, 3), 0);
    assert_eq!(td_fx_calc(i64::MAX, 1, 7, 0, 1), i64::MIN);
}
