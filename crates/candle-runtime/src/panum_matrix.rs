//! Parallel row-major f64 kernels. Input dimensions are checked at the FFI boundary.
//! Tasks own disjoint output rows. The ordered path preserves scalar accumulation
//! order. The fast path may fuse multiply-adds and sum partial products in tiles.

use rayon::prelude::*;
#[cfg(target_arch = "x86_64")]
#[path = "panum_packed.rs"]
mod packed;

const ROWS: usize = 4;
const COLS: usize = 8;
// A micro-tile updates 4 x 8 outputs at a time. Reuse the 64 x 8 B panel
// across up to 32 left rows before advancing to the next column block.
const DEPTH: usize = 64;
const MAX_ROW_BLOCKS: usize = 8;
const TRANSPOSE_TILE: usize = 32;
const MATMUL_MIN_OPS: usize = 4 * 1024 * 1024;
const DOT_MIN_OPS: usize = 256 * 1024;
const TRANSPOSE_MIN_ELEMENTS: usize = 128 * 1024;

/// Fast product for LinAlg and Mat. Keep the ordered Array.matmul path
/// separate for callers that require the exact scalar accumulation order.
pub(super) fn fast_matmul(
    a: &[f64],
    b: &[f64],
    m: usize,
    k: usize,
    n: usize,
) -> super::ArrayResult<Vec<f64>> {
    let size = m.checked_mul(n).ok_or("Array size overflow")?;
    if m.checked_mul(k) != Some(a.len()) || k.checked_mul(n) != Some(b.len()) {
        return Err("matrix shape mismatch");
    }
    if m < 8 || n < 8 || k < 8 || size.saturating_mul(k) < 32768 {
        return matmul(a, b, m, k, n);
    }
    let run = |parallel: bool| {
        #[cfg(target_arch = "x86_64")]
        if n % 8 == 0
            && k >= 32
            && std::is_x86_feature_detected!("avx2")
            && std::is_x86_feature_detected!("fma")
        {
            return packed::product(a, b, m, k, n, parallel);
        }
        let mut result = super::panum_buffer(size)?;
        result.resize(size, 0.);
        let workers = if parallel {
            rayon::current_num_threads()
        } else {
            1
        };
        let tile = m.div_ceil(workers).next_multiple_of(8).min(m);
        let apply = |(index, dst): (usize, &mut [f64])| {
            let start = index * tile * k;
            let rows = dst.len() / n;
            // SAFETY: validated dimensions, one non-overlapping output slice
            // per task. The source buffers are immutable snapshots.
            unsafe {
                matrixmultiply::dgemm(
                    rows,
                    k,
                    n,
                    1.,
                    a[start..].as_ptr(),
                    k as isize,
                    1,
                    b.as_ptr(),
                    n as isize,
                    1,
                    0.,
                    dst.as_mut_ptr(),
                    n as isize,
                    1,
                );
            }
        };
        if parallel {
            result.par_chunks_mut(tile * n).enumerate().for_each(apply);
        } else {
            apply((0, &mut result));
        }
        Ok(result)
    };
    super::panum_install(
        size.saturating_mul(k),
        MATMUL_MIN_OPS,
        || run(true),
        || run(false),
    )
}

pub(super) fn matmul(
    a: &[f64],
    b: &[f64],
    m: usize,
    k: usize,
    n: usize,
) -> super::ArrayResult<Vec<f64>> {
    let run = |parallel: bool| {
        // An outer product can require far more memory than both inputs.
        let mut out = super::panum_buffer(m * n)?;
        out.resize(m * n, 0.0);
        if m == 0 || n == 0 || k == 0 {
            return Ok(out);
        }
        // Keep at least one task per available worker when the shape permits.
        let tile = if parallel {
            (m / rayon::current_num_threads() / ROWS).clamp(1, MAX_ROW_BLOCKS) * ROWS
        } else {
            ROWS * MAX_ROW_BLOCKS
        }
        .min(m);
        let rows = |(block, target): (usize, &mut [f64])| {
            let start = block * tile * k;
            multiply_rows(&a[start..], b, target, k, n);
        };
        if parallel {
            out.par_chunks_mut(tile * n).enumerate().for_each(rows);
        } else {
            out.chunks_mut(tile * n).enumerate().for_each(rows);
        }
        Ok(out)
    };
    if m <= ROWS {
        return run(false);
    }
    super::panum_install(
        (m * n).saturating_mul(k),
        if n <= 3 { DOT_MIN_OPS } else { MATMUL_MIN_OPS },
        || run(true),
        || run(false),
    )
}

fn multiply_rows(a: &[f64], b: &[f64], out: &mut [f64], k: usize, n: usize) {
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx") {
        // SAFETY: AVX is available to this process. All memory access is
        // through the same bounds-checked slices as the portable kernel.
        unsafe { multiply_avx(a, b, out, k, n) };
        return;
    }
    multiply_block(a, b, out, k, n);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx")]
unsafe fn multiply_avx(a: &[f64], b: &[f64], out: &mut [f64], k: usize, n: usize) {
    multiply_block(a, b, out, k, n);
}

#[inline(always)]
fn multiply_block(a: &[f64], b: &[f64], out: &mut [f64], k: usize, n: usize) {
    if out.len() / n < ROWS || n < COLS {
        multiply_tail(a, b, out, k, n, 0);
        return;
    }
    let span = n * ROWS;
    let rows = out.len() / span;
    let (out, tail) = out.split_at_mut(rows * span);
    let end = n / COLS * COLS;
    // Vectorize across columns, never across k. This keeps the scalar
    // multiplication and addition order even on machines with FMA.
    for start in (0..k).step_by(DEPTH) {
        let stop = (start + DEPTH).min(k);
        for col in (0..end).step_by(COLS) {
            for (a, out) in a.chunks_exact(ROWS * k).zip(out.chunks_exact_mut(span)) {
                let mut sums = [[0.0; COLS]; ROWS];
                for (r, row) in sums.iter_mut().enumerate() {
                    let i = r * n + col;
                    row.copy_from_slice(&out[i..i + COLS]);
                }
                for p in start..stop {
                    let i = p * n + col;
                    let rhs = &b[i..i + COLS];
                    for (r, row) in sums.iter_mut().enumerate() {
                        let factor = a[r * k + p];
                        for j in 0..COLS {
                            row[j] += factor * rhs[j];
                        }
                    }
                }
                for (r, row) in sums.iter().enumerate() {
                    let i = r * n + col;
                    out[i..i + COLS].copy_from_slice(row);
                }
            }
        }
    }
    if end < n {
        multiply_tail(a, b, out, k, n, end);
    }
    if !tail.is_empty() {
        multiply_tail(&a[rows * ROWS * k..], b, tail, k, n, 0);
    }
}

fn multiply_tail(a: &[f64], b: &[f64], out: &mut [f64], k: usize, n: usize, col: usize) {
    // A scalar dot per column avoids repeatedly updating a tiny output row.
    if n - col <= 3 {
        for (left, row) in a.chunks_exact(k).zip(out.chunks_exact_mut(n)) {
            for (j, value) in row.iter_mut().enumerate().skip(col) {
                *value = left
                    .iter()
                    .zip(b.chunks_exact(n))
                    .map(|(factor, r)| factor * r[j])
                    .fold(0., |sum, x| sum + x);
            }
        }
        return;
    }
    for (left, row) in a.chunks_exact(k).zip(out.chunks_exact_mut(n)) {
        let dst = &mut row[col..];
        for (&factor, right) in left.iter().zip(b.chunks_exact(n)) {
            for (v, &src) in dst.iter_mut().zip(&right[col..]) {
                *v += factor * src;
            }
        }
    }
}

pub(super) fn transpose(a: &[f64], rows: usize, cols: usize) -> Vec<f64> {
    if rows <= 1 || cols <= 1 {
        return a.to_vec();
    }
    let run = |parallel: bool| {
        let mut result = vec![0.0; rows * cols];
        let tile = |(group, dst): (usize, &mut [f64])| {
            let first = group * TRANSPOSE_TILE;
            for start in (0..rows).step_by(TRANSPOSE_TILE) {
                let end = (start + TRANSPOSE_TILE).min(rows);
                for (r, src) in a[start * cols..end * cols].chunks_exact(cols).enumerate() {
                    for (v, out) in src[first..].iter().zip(dst.chunks_exact_mut(rows)) {
                        out[start + r] = *v;
                    }
                }
            }
        };
        let span = rows * TRANSPOSE_TILE.min(cols);
        if parallel {
            result.par_chunks_mut(span).enumerate().for_each(tile);
        } else {
            result.chunks_mut(span).enumerate().for_each(tile);
        }
        result
    };
    if cols <= TRANSPOSE_TILE {
        return run(false);
    }
    super::panum_install(a.len(), TRANSPOSE_MIN_ELEMENTS, || run(true), || run(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(size: usize) -> Vec<f64> {
        (0..size)
            .map(|i| ((i * 37 % 53) as f64 - 26.0) / 7.25)
            .collect()
    }

    #[test]
    fn product_matches_scalar_order_across_tile_and_worker_boundaries() {
        for (m, k, n) in [
            (0, 3, 4),
            (3, 0, 4),
            (4, 3, 0),
            (1, 1, 1),
            (1, 65, 17),
            (3, 63, 11),
            (4, 64, 8),
            (5, 65, 9),
            (37, 19, 7),
            (257, 11, 1),
            (33, 77, 23),
            (161, 163, 167),
        ] {
            let a = data(m * k);
            let b = data(k * n);
            let result = matmul(&a, &b, m, k, n).unwrap();
            assert_eq!(result.len(), m * n);
            for i in 0..m {
                for j in 0..n {
                    let mut expected = 0.0;
                    for p in 0..k {
                        expected += a[i * k + p] * b[p * n + j];
                    }
                    assert_eq!(
                        result[i * n + j].to_bits(),
                        expected.to_bits(),
                        "({i},{j}) in {m}x{k}x{n}"
                    );
                }
            }
        }
    }

    #[test]
    fn packed_rectangles_match_ordered_product_within_roundoff() {
        for (m, k, n) in [
            (0, 3, 2),
            (3, 0, 2),
            (65, 33, 31),
            (171, 191, 193),
            (57, 263, 312),
            (139, 84, 1032),
            (57, 523, 136),
            (83, 385, 1032),
        ] {
            let a = data(m * k);
            let b = data(k * n);
            let actual = fast_matmul(&a, &b, m, k, n).unwrap();
            let expected = matmul(&a, &b, m, k, n).unwrap();
            assert_eq!(actual.len(), expected.len());
            for (x, y) in actual.iter().zip(expected) {
                assert!((x - y).abs() < 1e-10);
            }
        }
    }

    #[test]
    fn impossible_output_capacity_is_reported() {
        assert!(matmul(&[], &[], usize::MAX, 0, 1).is_err());
    }

    #[test]
    fn blocked_kernel_keeps_order_with_cancellation_and_special_values() {
        let mut a = vec![1.0; 4 * 65];
        a[0] = 1.0e20;
        a[1] = 1.0;
        a[2] = -1.0e20;
        a[65] = f64::NAN;
        a[130] = -f64::INFINITY;
        let b = vec![1.0; 65 * 8];
        let actual = matmul(&a, &b, 4, 65, 8).unwrap();
        assert_eq!(&actual[..8], &[62.0; 8]);
        assert!(actual[8..16].iter().all(|v| v.is_nan()));
        assert_eq!(&actual[16..24], &[f64::NEG_INFINITY; 8]);
        assert_eq!(&actual[24..], &[65.0; 8]);
    }

    #[test]
    fn transpose_rectangular_empty_and_partial_tiles() {
        for (rows, cols) in [
            (0, 5),
            (4, 0),
            (1, 38),
            (5, 1),
            (33, 65),
            (64, 32),
            (509, 271),
        ] {
            let input = data(rows * cols);
            let output = transpose(&input, rows, cols);
            assert_eq!(output.len(), rows * cols);
            for r in 0..rows {
                for c in 0..cols {
                    assert_eq!(output[c * rows + r], input[r * cols + c]);
                }
            }
        }
    }
}
