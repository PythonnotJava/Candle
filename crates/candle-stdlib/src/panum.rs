//! Dense double precision kernels shared by native code and the interpreter.
//! All work buffers are private. Input slices may alias one another.
#[cfg(target_arch = "x86_64")]
#[path = "panum_small.rs"]
mod small;
type Result<T> = std::result::Result<T, &'static str>;

fn copy(src: &[f64]) -> Result<Vec<f64>> {
    let mut dst = Vec::new();
    dst.try_reserve_exact(src.len())
        .map_err(|_| "Array allocation failed")?;
    dst.extend_from_slice(src);
    Ok(dst)
}

/// Solve AX = B using partial pivoting and a blocked right-looking LU.
/// The panel stores its multipliers below the diagonal. The update to
/// the trailing square uses a matrix product, avoiding per-element FFI.
pub fn solve(shape: &[i64], a: &[f64], dims: &[i64], b: &[f64]) -> Result<Vec<f64>> {
    let [m, n] = shape else {
        return Err("expected a square matrix");
    };
    if m != n || *n < 0 {
        return Err("expected a square matrix");
    }
    let width = match dims {
        [r] if r == n => 1,
        [r, w] if r == n && *w >= 0 => *w as usize,
        _ => return Err("incompatible right-hand side"),
    };
    let n = *n as usize;
    if n.checked_mul(n) != Some(a.len()) || n.checked_mul(width) != Some(b.len()) {
        return Err("inconsistent array shape");
    }
    if !a.iter().chain(b).all(|x| x.is_finite()) {
        return Err("non-finite linear system");
    }
    let mut u = copy(a)?;
    let mut x = copy(b)?;
    #[cfg(target_arch = "x86_64")]
    if width == 1
        && (8..=256).contains(&n)
        && std::is_x86_feature_detected!("avx2")
        && std::is_x86_feature_detected!("fma")
    {
        // SAFETY: feature detection and the validated row/column counts above.
        unsafe {
            small::eliminate(&mut u, &mut x, n)?;
        }
        return back_substitute(&u, x, n, width);
    }
    const PANEL: usize = 24;
    for base in (0..n).step_by(PANEL) {
        let end = (base + PANEL).min(n);
        for k in base..end {
            let mut p = k;
            let mut best = u[k * n + k].abs();
            for i in k + 1..n {
                let v = u[i * n + k].abs();
                if v > best {
                    best = v;
                    p = i;
                }
            }
            if best == 0.0 {
                return Err("singular matrix");
            }
            if !best.is_finite() {
                return Err("non-finite pivot");
            }
            if p != k {
                swap_rows(&mut u, n, k, p);
                swap_rows(&mut x, width, k, p);
            }
            let (top, below) = u.split_at_mut((k + 1) * n);
            let diag = &top[k * n..];
            let (xtop, xbelow) = x.split_at_mut((k + 1) * width);
            let pivot_b = &xtop[k * width..];
            for (i, row) in below.chunks_exact_mut(n).enumerate() {
                let f = row[k] / diag[k];
                row[k] = f;
                if f != 0.0 {
                    subtract(&mut row[k + 1..end], &diag[k + 1..end], f);
                    if width == 1 {
                        xbelow[i] -= f * pivot_b[0];
                    } else {
                        subtract(&mut xbelow[i * width..(i + 1) * width], pivot_b, f);
                    }
                }
            }
        }
        if end == n {
            break;
        }
        // U12 = inv(L11) A12, followed by A22 -= L21 U12.
        for k in base..end {
            let (top, tail) = u.split_at_mut(k * n);
            let row = &mut tail[..n];
            for j in base..k {
                let factor = row[j];
                subtract(&mut row[end..], &top[j * n + end..(j + 1) * n], factor);
            }
        }
        let size = n - end;
        let stride = n as isize;
        // SAFETY: U12 (rows base..end), L21 (columns base..end in
        // rows end..n) and A22 (rows and columns end..n) are disjoint
        // views of one validated n*n allocation with unit column stride.
        unsafe {
            let p = u.as_mut_ptr();
            matrixmultiply::dgemm(
                size,
                end - base,
                size,
                -1.0,
                p.add(end * n + base),
                stride,
                1,
                p.add(base * n + end),
                stride,
                1,
                1.0,
                p.add(end * n + end),
                stride,
                1,
            );
        }
    }
    back_substitute(&u, x, n, width)
}

fn back_substitute(u: &[f64], mut x: Vec<f64>, n: usize, width: usize) -> Result<Vec<f64>> {
    for i in (0..n).rev() {
        let row = &u[i * n..(i + 1) * n];
        if width == 1 {
            let mut total = x[i];
            for k in i + 1..n {
                total -= row[k] * x[k];
            }
            x[i] = total / row[i];
        } else if width > 0 {
            let (upper, lower) = x.split_at_mut((i + 1) * width);
            let dst = &mut upper[i * width..];
            for (&weight, rhs) in row[i + 1..].iter().zip(lower.chunks_exact(width)) {
                subtract(dst, rhs, weight);
            }
            for cell in dst {
                *cell /= row[i];
            }
        }
    }
    if x.iter().any(|v| !v.is_finite()) {
        return Err("non-finite solution");
    }
    Ok(x)
}

#[inline]
fn subtract(dst: &mut [f64], rhs: &[f64], scale: f64) {
    for (y, &x) in dst.iter_mut().zip(rhs) {
        *y -= scale * x;
    }
}

fn swap_rows(a: &mut [f64], width: usize, i: usize, j: usize) {
    let (upper, lower) = a.split_at_mut(j * width);
    upper[i * width..(i + 1) * width].swap_with_slice(&mut lower[..width]);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pivot_across_panels_and_multiple_rhs() {
        for n in [1, 3, 23, 24, 25, 48, 73, 128, 193] {
            let a: Vec<_> = (0..n * n)
                .map(|i| {
                    let v = ((i * 23 + 7) % 37) as f64 / 37.0 - 0.5;
                    if (i / n + 5) % n == i % n {
                        v + n as f64
                    } else {
                        v
                    }
                })
                .collect();
            for w in [1, 2, 9] {
                let expected: Vec<_> = (0..n * w).map(|i| (i % 29) as f64 - 13.0).collect();
                let mut b = vec![0.0; n * w];
                for i in 0..n {
                    for j in 0..w {
                        for k in 0..n {
                            b[i * w + j] += a[i * n + k] * expected[k * w + j];
                        }
                    }
                }
                let dims = [n as i64, w as i64];
                let out = solve(
                    &[n as i64; 2],
                    &a,
                    if w == 1 { &dims[..1] } else { &dims },
                    &b,
                )
                .unwrap();
                for (x, y) in out.iter().zip(expected) {
                    assert!((x - y).abs() < 1e-10);
                }
            }
        }
    }
    #[test]
    fn rejects_invalid_systems_and_handles_empty_axes() {
        assert!(solve(&[2, 2], &[1., 2., 2., 4.], &[2], &[1., 2.]).is_err());
        assert!(solve(&[1, 1], &[f64::NAN], &[1], &[1.]).is_err());
        assert!(solve(&[1, 1], &[1.], &[2], &[1., 2.]).is_err());
        assert!(solve(&[0, 0], &[], &[0], &[]).unwrap().is_empty());
        assert!(solve(&[1, 1], &[2.], &[1, 0], &[]).unwrap().is_empty());
    }
}
