//! Six rows by eight columns use twelve accumulators. Pack one shared
//! panel at a time so the number of workers does not multiply scratch space.
use core::arch::x86_64::*;
use core::mem::MaybeUninit;
use rayon::prelude::*;
const KC: usize = 256;
const NC: usize = 1024;
const NR: usize = 8;
const MR: usize = 6;

pub(super) fn product(
    a: &[f64],
    b: &[f64],
    m: usize,
    k: usize,
    n: usize,
    parallel: bool,
) -> super::super::ArrayResult<Vec<f64>> {
    assert!(m > 0 && n > 0 && k > 0 && n % NR == 0 && a.len() == m * k && b.len() == k * n);
    let mut out = super::super::panum_buffer(m * n)?;
    // The first depth slice overwrites its entire destination. Give each
    // worker first touch of its own rows instead of zeroing them serially.
    let cells = &mut out.spare_capacity_mut()[..m * n];
    let workers = if parallel {
        rayon::current_num_threads()
    } else {
        1
    };
    let tile = m.div_ceil(workers).min(if k <= 256 { 256 } else { 144 });
    let mut panel = vec![0.0; k.min(KC) * n.min(NC)];
    for col in (0..n).step_by(NC) {
        let width = (n - col).min(NC);
        for p in (0..k).step_by(KC) {
            let depth = (k - p).min(KC);
            let packed = &mut panel[..depth * width];
            let pack = |(idx, dst): (usize, &mut [f64])| {
                let start = p * n + col + idx * NR;
                for (r, line) in dst.chunks_exact_mut(NR).enumerate() {
                    line.copy_from_slice(&b[start + r * n..start + r * n + NR]);
                }
            };
            if parallel && packed.len() >= 98304 {
                packed.par_chunks_mut(depth * NR).enumerate().for_each(pack);
            } else {
                packed
                    .chunks_exact_mut(depth * NR)
                    .enumerate()
                    .for_each(pack);
            }
            let rows = |(index, dst): (usize, &mut [MaybeUninit<f64>])| {
                let start = index * tile * k;
                // SAFETY: feature check and full dimension validation in fast_matmul.
                // Packed blocks are multiples of NR, and each worker owns full rows.
                if k >= 384 {
                    // Compact long strides to avoid L1 set conflicts between rows.
                    let len = dst.len() / n;
                    let stride = depth + 8;
                    let mut lhs = vec![0.0; len * stride];
                    for (r, d) in lhs.chunks_exact_mut(stride).enumerate() {
                        let l = start + r * k + p;
                        d[..depth].copy_from_slice(&a[l..l + depth]);
                    }
                    unsafe {
                        kernel(&lhs, dst, packed, stride, n, col, p, depth, 0);
                    }
                } else {
                    unsafe {
                        kernel(&a[start..], dst, packed, k, n, col, p, depth, p);
                    }
                }
            };
            if parallel {
                cells.par_chunks_mut(tile * n).enumerate().for_each(rows);
            } else {
                cells.chunks_mut(tile * n).enumerate().for_each(rows);
            }
        }
    }
    // SAFETY: fast_matmul only dispatches nonempty shapes with n % 8 == 0.
    // Every column block covers complete 8-wide vectors (NC is a multiple
    // of 8). p=0 wrote all m*n cells, and all parallel jobs have joined.
    unsafe {
        out.set_len(m * n);
    }
    Ok(out)
}

#[target_feature(enable = "avx2,fma")]
unsafe fn kernel(
    a: &[f64],
    dst: &mut [MaybeUninit<f64>],
    packed: &[f64],
    k: usize,
    n: usize,
    col: usize,
    p: usize,
    depth: usize,
    lhs_offset: usize,
) {
    let m = dst.len() / n;
    for (j, rhs) in packed.chunks_exact(depth * NR).enumerate() {
        let offset = col + j * NR;
        for first in (0..m).step_by(MR) {
            let rows = (m - first).min(MR);
            let mut sums = [[_mm256_setzero_pd(); 2]; MR];
            // SAFETY: the last microtile replicates its last valid row only
            // for input. No padded rows are written. offset + 8 <= n.
            unsafe {
                let mut ptrs = [a.as_ptr(); MR];
                for r in 0..MR {
                    ptrs[r] = a.as_ptr().add((first + r.min(rows - 1)) * k + lhs_offset);
                }
                for (d, chunk) in rhs.chunks_exact(NR).enumerate() {
                    let lo = _mm256_loadu_pd(chunk.as_ptr());
                    let hi = _mm256_loadu_pd(chunk.as_ptr().add(4));
                    for r in 0..MR {
                        let scalar = _mm256_set1_pd(*ptrs[r].add(d));
                        sums[r][0] = _mm256_fmadd_pd(scalar, lo, sums[r][0]);
                        sums[r][1] = _mm256_fmadd_pd(scalar, hi, sums[r][1]);
                    }
                }
                for r in 0..rows {
                    let target = dst.as_mut_ptr().add((first + r) * n + offset);
                    for u in 0..2 {
                        let t = target.add(4 * u).cast::<f64>();
                        let v = if p == 0 {
                            sums[r][u]
                        } else {
                            _mm256_add_pd(_mm256_loadu_pd(t), sums[r][u])
                        };
                        _mm256_storeu_pd(t, v);
                    }
                }
            }
        }
    }
}
