use candle_typed_data::*;

/// Bounds checks reject malicious lengths without touching existing data.
#[test]
fn checked_views_and_aliases() {
    let b = Buffer::new(vec![0, 1, 2, 3, 4]);
    assert!(td_copy(&b, 1, &b, 0, 4));
    assert_eq!(b.read(0, 5, |s| s.to_vec()).unwrap(), [0, 0, 1, 2, 3]);
    assert!(td_copy(&b, 5, &b, 5, 0));
    assert!(!td_copy(&b, 0, &b, -1, 1));
    assert!(!td_fill_i(&b, 0, i64::MAX, 8, 0));
    assert!(!td_put_i(&b, i64::MAX, 1, 1, 0));
    assert!(!td_error(&td_alloc(LIMIT as i64 + 1)).is_empty());
    assert_eq!(td_sum_i(&b, 0, 5, 1), 6);
}

/// Opposing copies acquire the same two locks in a consistent order.
#[test]
fn concurrent_copies() {
    let a = Buffer::new(vec![2; 4096]);
    let b = Buffer::new(vec![3; 4096]);
    std::thread::scope(|scope| {
        for (dst, src) in [(&a, &b), (&b, &a)] {
            scope.spawn(move || {
                for _ in 0..500 {
                    assert!(td_copy(dst, 0, src, 0, 4096));
                }
            });
        }
    });
    let sum = td_sum_i(&a, 0, 4096, 1);
    assert_eq!(sum, td_sum_i(&b, 0, 4096, 1));
    assert!(sum == 8192 || sum == 12288);
}

/// Unaligned, cross-endian, signed and IEEE fields remain byte-exact.
#[test]
fn scalar_layout() {
    let b = td_alloc(24);
    assert!(td_put_i(&b, 1, 2, 0, -2));
    assert_eq!(td_get_i(&b, 1, -2, 0), -2);
    assert_eq!(td_get_i(&b, 1, 2, 1), 0xfeff);
    assert!(td_put_f(&b, 3, 8, 0, -0.0));
    assert_eq!(td_get_f(&b, 3, 8, 0).to_bits(), (-0.0f64).to_bits());
    let p = td_pack_f(&[2.5f64.to_bits(), 5.25f64.to_bits()], 4);
    assert!(td_scale_f(&p, 4, 4, 4, -1.0));
    assert_eq!(td_sum_f(&p, 0, 2, 4), -2.75);
    assert!(!td_scale_f(&p, 0, 6, 4, 1.0));
}
