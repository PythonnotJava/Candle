//! Optimized products for small element types. Each fast path may decline a
//! layout, in which case the checked portable kernel processes the same bytes.
use super::Job;
use rayon::prelude::*;

pub(super) fn byte_matrix(a: &[u8], b: &[u8], out: &mut [u8], job: Job, signed: bool) -> bool {
    // Check once per product instead of once per multiply-add. This bound
    // covers every partial sum, including a run of (-128)*(-128).
    let max_product = if signed { 128 * 128 } else { 255 * 255 };
    if job.k > (i32::MAX as usize) / max_product
        || cfg!(target_endian = "big")
        || !out.as_ptr().cast::<i32>().is_aligned()
    {
        return false;
    }
    // SAFETY: execute checked the exact m*n*4 byte count. The output is unique,
    // initialized to zero and suitably aligned, and all i32 patterns are valid.
    let out =
        unsafe { std::slice::from_raw_parts_mut(out.as_mut_ptr().cast::<i32>(), out.len() / 4) };
    const ROWS: usize = 16;
    let run = |(index, rows): (usize, &mut [i32])| {
        let left = &a[index * ROWS * job.k..];
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: the current processor reports support for AVX2.
            unsafe { byte_avx2(left, b, rows, job, signed) };
            return;
        }
        byte_chunk(left, b, rows, job, signed);
    };
    if job.parallel {
        out.par_chunks_mut(ROWS * job.n).enumerate().for_each(run);
    } else {
        out.chunks_mut(ROWS * job.n).enumerate().for_each(run);
    }
    true
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn byte_avx2(a: &[u8], b: &[u8], out: &mut [i32], job: Job, signed: bool) {
    use std::arch::x86_64::*;
    let (k, n) = (job.k, job.n);
    if k % 2 != 0 || n % 16 != 0 || out.len() % (4 * n) != 0 {
        byte_chunk(a, b, out, job, signed);
        return;
    }
    // Four rows share a 16-column panel of the right operand. Interleaving
    // adjacent rows lets vpmaddwd accumulate two products per output lane.
    for (tile, lhs) in out.chunks_exact_mut(4 * n).zip(a.chunks_exact(4 * k)) {
        for j in (0..n).step_by(16) {
            let mut acc = [[_mm256_setzero_si256(); 2]; 4];
            for (t, rhs) in b.chunks_exact(2 * n).enumerate() {
                let at = 2 * t;
                // SAFETY: rhs is two complete rows and j+16 <= n.
                let x = unsafe { _mm_loadu_si128(rhs[j..].as_ptr().cast()) };
                let y = unsafe { _mm_loadu_si128(rhs[n + j..].as_ptr().cast()) };
                let lo = _mm_unpacklo_epi8(x, y);
                let hi = _mm_unpackhi_epi8(x, y);
                let (lo, hi) = if signed {
                    (_mm256_cvtepi8_epi16(lo), _mm256_cvtepi8_epi16(hi))
                } else {
                    (_mm256_cvtepu8_epi16(lo), _mm256_cvtepu8_epi16(hi))
                };
                for (pair, row) in acc.iter_mut().zip(lhs.chunks_exact(k)) {
                    let widen = |v: u8| if signed { v as i8 as i16 } else { i16::from(v) };
                    let value = u32::from(widen(row[at]) as u16)
                        | (u32::from(widen(row[at + 1]) as u16) << 16);
                    let v = _mm256_set1_epi32(value as i32);
                    pair[0] = _mm256_add_epi32(pair[0], _mm256_madd_epi16(lo, v));
                    pair[1] = _mm256_add_epi32(pair[1], _mm256_madd_epi16(hi, v));
                }
            }
            for (pair, row) in acc.iter().zip(tile.chunks_exact_mut(n)) {
                // SAFETY: each unaligned store writes eight i32 lanes in a
                // distinct half of this 16-column output panel.
                unsafe {
                    _mm256_storeu_si256(row[j..].as_mut_ptr().cast(), pair[0]);
                    _mm256_storeu_si256(row[j + 8..].as_mut_ptr().cast(), pair[1]);
                }
            }
        }
    }
}

#[inline(always)]
fn byte_chunk(a: &[u8], b: &[u8], out: &mut [i32], job: Job, signed: bool) {
    if signed {
        small_rows::<true>(a, b, out, job);
    } else {
        small_rows::<false>(a, b, out, job);
    }
}

#[inline(always)]
fn small_rows<const SIGNED: bool>(a: &[u8], b: &[u8], out: &mut [i32], job: Job) {
    let widen = |v: u8| if SIGNED { v as i8 as i32 } else { i32::from(v) };
    let n = job.n;
    let k = job.k;
    let full = out.len() / (4 * n);
    let (groups, tail) = out.split_at_mut(full * 4 * n);
    for (tile, lhs) in groups.chunks_exact_mut(4 * n).zip(a.chunks_exact(4 * k)) {
        let (row0, rest) = tile.split_at_mut(n);
        let (row1, rest) = rest.split_at_mut(n);
        let (row2, row3) = rest.split_at_mut(n);
        for (t, rhs) in b.chunks_exact(n).enumerate() {
            let x = widen(lhs[t]);
            let y = widen(lhs[k + t]);
            let z = widen(lhs[2 * k + t]);
            let w = widen(lhs[3 * k + t]);
            for j in 0..n {
                let v = widen(rhs[j]);
                row0[j] += x * v;
                row1[j] += y * v;
                row2[j] += z * v;
                row3[j] += w * v;
            }
        }
    }
    for (row, lhs) in tail
        .chunks_exact_mut(n)
        .zip(a[full * 4 * k..].chunks_exact(k))
    {
        for (&v, rhs) in lhs.iter().zip(b.chunks_exact(n)) {
            let x = widen(v);
            for (dst, &y) in row.iter_mut().zip(rhs) {
                *dst += x * widen(y);
            }
        }
    }
}

/// Feed bounded binary32 tiles to SGEMM. Never widen an entire operand:
/// the scratch limit is 192 KiB per worker for any input dimensions.
pub(super) fn half_matrix<const KIND: i64>(a: &[u8], b: &[u8], out: &mut [u8], job: Job) -> bool {
    if cfg!(target_endian = "big") || !out.as_ptr().cast::<f32>().is_aligned() {
        return false;
    }
    const ROWS: usize = 128;
    const DEPTH: usize = 128;
    const COLS: usize = 256;
    let rows = if job.parallel {
        job.m.div_ceil(rayon::current_num_threads()).clamp(64, ROWS)
    } else {
        ROWS
    };
    let run = |(tile, dst): (usize, &mut [u8])| {
        let count = dst.len() / 4 / job.n;
        let start = tile * rows;
        let mut left = vec![0.0f32; count * job.k.min(DEPTH)];
        let mut right = vec![0.0f32; job.k.min(DEPTH) * job.n.min(COLS)];
        for k in (0..job.k).step_by(DEPTH) {
            let depth = (job.k - k).min(DEPTH);
            for (i, line) in left.chunks_exact_mut(depth).take(count).enumerate() {
                let at = ((start + i) * job.k + k) * 2;
                decode::<KIND>(&a[at..at + 2 * depth], line);
            }
            for j in (0..job.n).step_by(COLS) {
                let cols = (job.n - j).min(COLS);
                for (t, line) in right.chunks_exact_mut(cols).take(depth).enumerate() {
                    let at = ((k + t) * job.n + j) * 2;
                    decode::<KIND>(&b[at..at + 2 * cols], line);
                }
                // SAFETY: left and right contain count*depth and depth*cols
                // initialized f32 elements, respectively. dst owns count full
                // rows. The submatrix ends at j+cols <= job.n in each row.
                unsafe {
                    matrixmultiply::sgemm(
                        count,
                        depth,
                        cols,
                        1.0,
                        left.as_ptr(),
                        depth as isize,
                        1,
                        right.as_ptr(),
                        cols as isize,
                        1,
                        if k == 0 { 0.0 } else { 1.0 },
                        dst.as_mut_ptr().cast::<f32>().add(j),
                        job.n as isize,
                        1,
                    );
                }
            }
        }
    };
    let block = rows * job.n * 4;
    if job.parallel {
        out.par_chunks_mut(block).enumerate().for_each(run);
    } else {
        out.chunks_mut(block).enumerate().for_each(run);
    }
    true
}

#[inline]
fn decode<const KIND: i64>(data: &[u8], out: &mut [f32]) {
    if KIND == 10 {
        for (slot, src) in out.iter_mut().zip(data.chunks_exact(2)) {
            *slot = f32::from_bits((u16::from_le_bytes([src[0], src[1]]) as u32) << 16);
        }
        return;
    }
    let mut offset = 0;
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("f16c") && std::arch::is_x86_feature_detected!("avx") {
        // SAFETY: both required CPU features were checked above.
        offset = unsafe { decode_f16c(data, out) };
    }
    for (slot, src) in out[offset..]
        .iter_mut()
        .zip(data[2 * offset..].chunks_exact(2))
    {
        *slot = crate::td_fx_float(u16::from_le_bytes([src[0], src[1]]) as i64, 9) as f32;
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "f16c,avx")]
unsafe fn decode_f16c(data: &[u8], out: &mut [f32]) -> usize {
    use std::arch::x86_64::*;
    for (src, dst) in data.chunks_exact(16).zip(out.chunks_exact_mut(8)) {
        // SAFETY: these unaligned loads and stores span exactly one chunk.
        unsafe {
            let input = _mm_loadu_si128(src.as_ptr().cast());
            _mm256_storeu_ps(dst.as_mut_ptr(), _mm256_cvtph_ps(input));
        }
    }
    (data.len() / 16).min(out.len() / 8) * 8
}
