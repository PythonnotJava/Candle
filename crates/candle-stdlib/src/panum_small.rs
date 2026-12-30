//! Short panels for small single-RHS systems. Fold four elimination
//! steps into one read and one write of the trailing part of each row.
use core::arch::x86_64::*;

#[target_feature(enable = "avx2,fma")]
pub(super) unsafe fn eliminate(a: &mut [f64], x: &mut [f64], n: usize) -> super::Result<()> {
    debug_assert_eq!(a.len(), n * n);
    debug_assert_eq!(x.len(), n);
    for first in (0..n).step_by(4) {
        let end = (first + 4).min(n);
        for k in first..end {
            let mut p = k;
            let mut best = a[k * n + k].abs();
            for i in k + 1..n {
                let v = a[i * n + k].abs();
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
                super::swap_rows(a, n, k, p);
                x.swap(k, p);
            }
            let (top, lower) = a.split_at_mut((k + 1) * n);
            let row = &top[k * n..];
            let rhs = x[k];
            for (r, b) in lower.chunks_exact_mut(n).zip(&mut x[k + 1..]) {
                let f = r[k] / row[k];
                r[k] = f;
                if k + 1 < end {
                    r[k + 1] -= f * row[k + 1];
                }
                if k + 2 < end {
                    r[k + 2] -= f * row[k + 2];
                }
                if k + 3 < end {
                    r[k + 3] -= f * row[k + 3];
                }
                *b -= f * rhs;
            }
        }
        if end == n {
            break;
        }
        for i in first + 1..end {
            let (top, tail) = a.split_at_mut(i * n);
            for j in first..i {
                let f = tail[j];
                super::subtract(&mut tail[end..n], &top[j * n + end..(j + 1) * n], f);
            }
        }
        let (top, lower) = a.split_at_mut(end * n);
        let pivot = &top[first * n..];
        for row in lower.chunks_exact_mut(n) {
            let factors = [row[first], row[first + 1], row[first + 2], row[first + 3]];
            let [f0, f1, f2, f3] = factors.map(|v| _mm256_set1_pd(v));
            let mut j = end;
            // SAFETY: four panel rows precede this row. Each load and
            // store stays inside its n-element row, including odd sizes.
            unsafe {
                let p = pivot.as_ptr();
                let d = row.as_mut_ptr();
                while j + 16 <= n {
                    for q in 0..4 {
                        let j = j + 4 * q;
                        let v = _mm256_loadu_pd(d.add(j));
                        let v = _mm256_fnmadd_pd(f0, _mm256_loadu_pd(p.add(j)), v);
                        let v = _mm256_fnmadd_pd(f1, _mm256_loadu_pd(p.add(n + j)), v);
                        let v = _mm256_fnmadd_pd(f2, _mm256_loadu_pd(p.add(n * 2 + j)), v);
                        let v = _mm256_fnmadd_pd(f3, _mm256_loadu_pd(p.add(n * 3 + j)), v);
                        _mm256_storeu_pd(d.add(j), v);
                    }
                    j += 16;
                }
                while j + 4 <= n {
                    let v = _mm256_loadu_pd(d.add(j));
                    let v = _mm256_fnmadd_pd(f0, _mm256_loadu_pd(p.add(j)), v);
                    let v = _mm256_fnmadd_pd(f1, _mm256_loadu_pd(p.add(n + j)), v);
                    let v = _mm256_fnmadd_pd(f2, _mm256_loadu_pd(p.add(n * 2 + j)), v);
                    let v = _mm256_fnmadd_pd(f3, _mm256_loadu_pd(p.add(n * 3 + j)), v);
                    _mm256_storeu_pd(d.add(j), v);
                    j += 4;
                }
            }
            for col in j..n {
                for t in 0..4 {
                    row[col] -= factors[t] * pivot[t * n + col];
                }
            }
        }
    }
    Ok(())
}
