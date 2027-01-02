use super::*;
use crate::{td_error, td_get_i};

#[test]
fn byte_products_match_reference_including_partial_panels() {
    for (m, k, n) in [(32, 18, 32), (21, 5, 17), (1, 8, 1), (9, 1, 1), (6, 0, 3)] {
        let values: Vec<u8> = (0..m * k + k * n + 7)
            .map(|i| (i * 83 + 127) as u8)
            .collect();
        let offsets = (3, 3 + m * k);
        let bytes = Buffer::new(values.clone());
        for kind in [1, 2] {
            let widen = |x: u8| {
                if kind == 1 {
                    x as i8 as i64
                } else {
                    i64::from(x)
                }
            };
            for parallel in [false, true] {
                let result = compute(
                    &bytes, offsets.0, &bytes, offsets.1, kind, 7, m, k, n, parallel,
                );
                assert_eq!(td_error(&result), "");
                for i in 0..m {
                    for j in 0..n {
                        let expected: i64 = (0..k)
                            .map(|t| {
                                widen(values[(offsets.0 + i * k + t) as usize])
                                    * widen(values[(offsets.1 + t * n + j) as usize])
                            })
                            .sum();
                        assert_eq!(td_get_i(&result, (i * n + j) * 4, -4, 1), expected);
                    }
                }
            }
        }
    }
}

#[test]
fn large_byte_products_have_a_checked_fallback() {
    for (kind, value, k) in [(1, 128, 131072), (2, 255, 33026)] {
        let bytes = Buffer::new(vec![value; k as usize]);
        let ok = pt_tensor(&bytes, 0, &bytes, 0, kind, 7, 1, k - 1, 1);
        assert_eq!(td_error(&ok), "");
        let overflow = pt_tensor(&bytes, 0, &bytes, 0, kind, 7, 1, k, 1);
        assert_eq!(td_error(&overflow), OVERFLOW);
        let zeros = Buffer::new(vec![0; k as usize]);
        let zero_product = pt_tensor(&bytes, 0, &zeros, 0, kind, 7, 1, k, 1);
        assert_eq!(td_error(&zero_product), "");
        assert_eq!(td_get_i(&zero_product, 0, -4, 1), 0);
    }
}

#[test]
fn half_products_match_exact_sums_across_panel_boundaries() {
    let (m, k, n) = (33, 131, 259);
    for kind in [9, 10] {
        let mut values = vec![0, 0];
        for i in 0..m * k + k * n {
            let value = ((i * 7) % 13 - 6) as f64;
            values.extend((td_fx_bits(value, kind) as u16).to_le_bytes());
        }
        let bytes = Buffer::new(values);
        let reference = pt_tensor(&bytes, 2, &bytes, 2 + 2 * m * k, kind, 6, m, k, n);
        assert_eq!(td_error(&reference), "");
        for parallel in [false, true] {
            let fast = compute(&bytes, 2, &bytes, 2 + 2 * m * k, kind, 7, m, k, n, parallel);
            assert_eq!(td_error(&fast), "");
            assert_eq!(
                *fast.bytes.read().unwrap(),
                *reference.bytes.read().unwrap()
            );
        }
    }
}

#[test]
fn rejects_invalid_byte_views_and_impossible_output_sizes() {
    let buf = Buffer::new(vec![0; 8]);
    for offset in [-1, 1, i64::MAX] {
        assert_eq!(
            td_error(&pt_tensor(&buf, offset, &buf, 0, 11, 7, 1, 2, 1)),
            ACCESS
        );
    }
    assert_eq!(
        td_error(&pt_tensor(&buf, 0, &buf, 0, 1, 7, 32768, 0, 32768)),
        SHAPE
    );
    assert_eq!(
        td_error(&pt_tensor(&buf, 0, &buf, 0, 1, 7, 0, 1, -1)),
        SHAPE
    );
}
