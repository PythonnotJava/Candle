//! Bulk kernels for compact Panum arrays. All operands are little-endian byte
//! views, including unaligned views and two inputs backed by the same buffer.
//! The interpreter requests serial execution. The runtime installs the shared
//! worker pool before requesting parallel work.
use crate::{Buffer, LIMIT, td_fx_bits, td_fx_float};
use rayon::prelude::*;
mod fast;
#[cfg(test)]
mod tests;

type Result<T> = std::result::Result<T, &'static str>;
const SHAPE: &str = "Invalid packed tensor shape or operation";
const OVERFLOW: &str = "Overflow or division by zero in packed tensor";
const ACCESS: &str = "Invalid packed tensor byte view";

#[macro_export]
macro_rules! panum_abi {
    ($bind:ident) => {
        $bind! {
            candle_typed_data;
            pt_tensor(left:O,la:I,right:O,ra:I,kind:I,op:I,m:I,k:I,n:I)->O;
        }
    };
}

#[allow(clippy::too_many_arguments)]
pub fn pt_tensor(
    left: &Buffer,
    la: i64,
    right: &Buffer,
    ra: i64,
    kind: i64,
    op: i64,
    m: i64,
    k: i64,
    n: i64,
) -> Buffer {
    compute(left, la, right, ra, kind, op, m, k, n, false)
}

#[derive(Clone, Copy)]
struct Job {
    op: i64,
    m: usize,
    k: usize,
    n: usize,
    parallel: bool,
}

fn allocate(len: usize) -> Result<Vec<u8>> {
    if len > LIMIT {
        return Err(SHAPE);
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(len)
        .map_err(|_| "Packed tensor allocation failed")?;
    bytes.resize(len, 0);
    Ok(bytes)
}

fn checked_size(m: usize, n: usize, width: usize) -> Result<usize> {
    m.checked_mul(n)
        .and_then(|size| size.checked_mul(width))
        .filter(|&size| size <= LIMIT)
        .ok_or(SHAPE)
}

/// Lock distinct owners in the same order as td_copy. Never recursively lock
/// one owner when a view is used on both sides of an expression.
fn with_views<T>(
    left: &Buffer,
    la: i64,
    lsize: usize,
    right: &Buffer,
    ra: i64,
    rsize: usize,
    run: impl FnOnce(&[u8], &[u8]) -> Result<T>,
) -> Result<T> {
    if !left.error.is_empty() || !right.error.is_empty() {
        return Err(ACCESS);
    }
    let a = left.range(la, lsize as i64).ok_or(ACCESS)?;
    let b = right.range(ra, rsize as i64).ok_or(ACCESS)?;
    if std::ptr::eq(left, right) {
        let guard = left.bytes.read().map_err(|_| ACCESS)?;
        return run(&guard[a], &guard[b]);
    }
    let x;
    let y;
    if std::ptr::from_ref(left) < std::ptr::from_ref(right) {
        x = left.bytes.read().map_err(|_| ACCESS)?;
        y = right.bytes.read().map_err(|_| ACCESS)?;
    } else {
        y = right.bytes.read().map_err(|_| ACCESS)?;
        x = left.bytes.read().map_err(|_| ACCESS)?;
    }
    run(&x[a], &y[b])
}

#[allow(clippy::too_many_arguments)]
pub fn compute(
    left: &Buffer,
    la: i64,
    right: &Buffer,
    ra: i64,
    kind: i64,
    op: i64,
    m: i64,
    k: i64,
    n: i64,
    parallel: bool,
) -> Buffer {
    std::panic::catch_unwind(|| -> Result<Vec<u8>> {
        let dim = |v: i64| usize::try_from(v).ok().filter(|&x| x <= LIMIT).ok_or(SHAPE);
        let job = Job {
            op,
            m: dim(m)?,
            k: dim(k)?,
            n: dim(n)?,
            parallel,
        };
        match kind {
            1 => execute::<i8>(left, la, right, ra, job),
            2 => execute::<u8>(left, la, right, ra, job),
            3 => execute::<i16>(left, la, right, ra, job),
            4 => execute::<u16>(left, la, right, ra, job),
            5 => execute::<i32>(left, la, right, ra, job),
            6 => execute::<u32>(left, la, right, ra, job),
            7 => execute::<i64>(left, la, right, ra, job),
            8 => execute::<u64>(left, la, right, ra, job),
            9 => execute::<Half<9>>(left, la, right, ra, job),
            10 => execute::<Half<10>>(left, la, right, ra, job),
            11 => execute::<f32>(left, la, right, ra, job),
            12 => execute::<f64>(left, la, right, ra, job),
            _ => Err(SHAPE),
        }
    })
    .unwrap_or(Err("Packed tensor kernel failed"))
    .map(Buffer::new)
    .unwrap_or_else(Buffer::failed)
}

trait Number: Copy + Default + Send + Sync {
    fn binary(a: Self, b: Self, op: i64) -> Result<Self>;
    fn store(self, slot: &mut [u8]);
    #[inline(always)]
    fn madd(total: Self, a: Self, b: Self) -> Result<Self> {
        Self::binary(total, Self::binary(a, b, 2)?, 0)
    }
}

trait Lane {
    const WIDTH: usize;
    const SIGNED: bool = false;
    type Value: Number;
    type Product: Number;
    type Sum: Number;
    fn load(slot: &[u8]) -> Self::Value;
    fn put(value: Self::Value, slot: &mut [u8]);
    fn product(value: Self::Value) -> Self::Product;
    fn sum(value: Self::Value) -> Self::Sum;
    fn gemm(_a: &[u8], _b: &[u8], _out: &mut [u8], _job: Job) -> bool {
        false
    }
}

macro_rules! integer {
    ($t:ty,$p:ty,$s:ty) => {
        impl Number for $t {
            #[inline(always)]
            fn binary(a: Self, b: Self, op: i64) -> Result<Self> {
                match op {
                    0 => a.checked_add(b),
                    1 => a.checked_sub(b),
                    2 => a.checked_mul(b),
                    3 => a.checked_div(b),
                    _ => None,
                }
                .ok_or(OVERFLOW)
            }
            #[inline(always)]
            fn store(self, slot: &mut [u8]) {
                slot.copy_from_slice(&self.to_le_bytes());
            }
        }
        impl Lane for $t {
            const WIDTH: usize = size_of::<Self>();
            const SIGNED: bool = <$t>::MIN != 0;
            type Value = Self;
            type Product = $p;
            type Sum = $s;
            #[inline(always)]
            fn load(slot: &[u8]) -> Self {
                Self::from_le_bytes(slot.try_into().unwrap())
            }
            #[inline(always)]
            fn put(value: Self, slot: &mut [u8]) {
                value.store(slot)
            }
            #[inline(always)]
            fn product(value: Self) -> $p {
                value as $p
            }
            #[inline(always)]
            fn sum(value: Self) -> $s {
                value as $s
            }
        }
    };
}
integer!(i8, i32, i64);
integer!(u8, i32, i64);
integer!(i16, i16, i64);
integer!(u16, u16, i64);
integer!(i32, i32, i64);
integer!(u32, u32, i64);
integer!(i64, i64, i64);
integer!(u64, u64, u64);

macro_rules! float {
    ($t:ty,$gemm:ident) => {
        impl Number for $t {
            #[inline(always)]
            fn binary(a: Self, b: Self, op: i64) -> Result<Self> {
                Ok(match op {
                    0 => a + b,
                    1 => a - b,
                    2 => a * b,
                    3 => a / b,
                    _ => return Err(SHAPE),
                })
            }
            #[inline(always)]
            fn store(self, slot: &mut [u8]) {
                slot.copy_from_slice(&self.to_le_bytes());
            }
        }
        impl Lane for $t {
            const WIDTH: usize = size_of::<Self>();
            type Value = Self;
            type Product = Self;
            type Sum = Self;
            #[inline(always)]
            fn load(slot: &[u8]) -> Self {
                Self::from_le_bytes(slot.try_into().unwrap())
            }
            #[inline(always)]
            fn put(value: Self, slot: &mut [u8]) {
                value.store(slot)
            }
            #[inline(always)]
            fn product(value: Self) -> Self {
                value
            }
            #[inline(always)]
            fn sum(value: Self) -> Self {
                value
            }
            fn gemm(a: &[u8], b: &[u8], out: &mut [u8], job: Job) -> bool {
                if cfg!(target_endian = "big")
                    || !a.as_ptr().cast::<Self>().is_aligned()
                    || !b.as_ptr().cast::<Self>().is_aligned()
                    || !out.as_ptr().cast::<Self>().is_aligned()
                {
                    return false;
                }
                let rows = if job.parallel {
                    // Each task packs the right operand. Give it enough rows
                    // to amortize that cost on small and medium products.
                    job.m.div_ceil(rayon::current_num_threads()).max(64)
                } else {
                    job.m
                };
                let run = |(ix, dst): (usize, &mut [u8])| {
                    let m = dst.len() / Self::WIDTH / job.n;
                    // SAFETY: the caller verified m*k, k*n and m*n byte ranges
                    // and the above alignment checks. Destination rows never
                    // overlap and both input allocations remain read-locked.
                    unsafe {
                        matrixmultiply::$gemm(
                            m,
                            job.k,
                            job.n,
                            1.0,
                            a.as_ptr().cast::<Self>().add(ix * rows * job.k),
                            job.k as isize,
                            1,
                            b.as_ptr().cast::<Self>(),
                            job.n as isize,
                            1,
                            0.0,
                            dst.as_mut_ptr().cast::<Self>(),
                            job.n as isize,
                            1,
                        );
                    }
                };
                if rows < job.m {
                    out.par_chunks_mut(rows * job.n * Self::WIDTH)
                        .enumerate()
                        .for_each(run);
                } else {
                    run((0, out));
                }
                true
            }
        }
    };
}
float!(f32, sgemm);
float!(f64, dgemm);

struct Half<const K: i64>;
impl<const K: i64> Lane for Half<K> {
    const WIDTH: usize = 2;
    type Value = f32;
    type Product = f32;
    type Sum = f32;
    #[inline(always)]
    fn load(slot: &[u8]) -> f32 {
        td_fx_float(u16::from_le_bytes(slot.try_into().unwrap()) as i64, K) as f32
    }
    #[inline(always)]
    fn put(value: f32, slot: &mut [u8]) {
        slot.copy_from_slice(&(td_fx_bits(value as f64, K) as u16).to_le_bytes());
    }
    #[inline(always)]
    fn product(value: f32) -> f32 {
        value
    }
    #[inline(always)]
    fn sum(value: f32) -> f32 {
        value
    }
    fn gemm(a: &[u8], b: &[u8], out: &mut [u8], job: Job) -> bool {
        fast::half_matrix::<K>(a, b, out, job)
    }
}

/// Fixed row and column panels bound scratch memory independently of matrix size.
/// Every cell accumulates in increasing k order. Only the explicitly fast BLAS
/// path above permits a reordered reduction or fused multiply-add.
fn matrix<T: Lane>(a: &[u8], b: &[u8], out: &mut [u8], job: Job) -> Result<()> {
    const ROWS: usize = 8;
    const COLS: usize = 64;
    if job.k == 0 || out.is_empty() {
        return Ok(());
    }
    if T::WIDTH == 1 && fast::byte_matrix(a, b, out, job, T::SIGNED) {
        return Ok(());
    }
    if job.op == 7 && T::gemm(a, b, out, job) {
        return Ok(());
    }
    let w = T::WIDTH;
    let p = size_of::<T::Product>();
    let run = |(chunk, rows): (usize, &mut [u8])| -> Result<()> {
        let count = rows.len() / p / job.n;
        let row0 = chunk * ROWS;
        for col in (0..job.n).step_by(COLS) {
            let width = (job.n - col).min(COLS);
            let mut panel = [T::Product::default(); ROWS * COLS];
            for k in 0..job.k {
                let start = (k * job.n + col) * w;
                let mut bv = [T::Product::default(); COLS];
                for (dst, src) in bv[..width]
                    .iter_mut()
                    .zip(b[start..start + width * w].chunks_exact(w))
                {
                    *dst = T::product(T::load(src));
                }
                for (r, acc) in panel.chunks_exact_mut(COLS).take(count).enumerate() {
                    let at = ((row0 + r) * job.k + k) * w;
                    let av = T::product(T::load(&a[at..at + w]));
                    for (slot, &v) in acc[..width].iter_mut().zip(&bv[..width]) {
                        *slot = T::Product::madd(*slot, av, v)?;
                    }
                }
            }
            for (r, acc) in panel.chunks_exact(COLS).take(count).enumerate() {
                let first = (r * job.n + col) * p;
                for (&v, dst) in acc[..width]
                    .iter()
                    .zip(rows[first..first + p * width].chunks_exact_mut(p))
                {
                    v.store(dst);
                }
            }
        }
        Ok(())
    };
    let block = ROWS * job.n * p;
    if job.parallel {
        out.par_chunks_mut(block).enumerate().try_for_each(run)
    } else {
        out.chunks_mut(block).enumerate().try_for_each(run)
    }
}

fn execute<T: Lane>(left: &Buffer, la: i64, right: &Buffer, ra: i64, job: Job) -> Result<Vec<u8>> {
    let Job {
        op,
        m,
        k,
        n,
        parallel,
    } = job;
    let w = T::WIDTH;
    let p = size_of::<T::Product>();
    let s = size_of::<T::Sum>();
    let (a_len, b_len, out_len) = match op {
        0..=5 if m == 1 && n == 1 => {
            let size = checked_size(1, k, w)?;
            (
                size,
                if op == 4 { 0 } else { size },
                match op {
                    4 => s,
                    5 => p,
                    _ => size,
                },
            )
        }
        6 | 7 => (
            checked_size(m, k, w)?,
            checked_size(k, n, w)?,
            checked_size(m, n, p)?,
        ),
        8 if k == 1 => {
            let size = checked_size(m, n, w)?;
            (size, 0, size)
        }
        _ => return Err(SHAPE),
    };
    let mut out = allocate(out_len)?;
    with_views(left, la, a_len, right, ra, b_len, |a, b| {
        match op {
            0..=3 => {
                let block = 16384 * w;
                let run = |(i, row): (usize, &mut [u8])| -> Result<()> {
                    let at = i * block;
                    let end = at + row.len();
                    for ((x, y), z) in a[at..end]
                        .chunks_exact(w)
                        .zip(b[at..end].chunks_exact(w))
                        .zip(row.chunks_exact_mut(w))
                    {
                        T::put(T::Value::binary(T::load(x), T::load(y), op)?, z);
                    }
                    Ok(())
                };
                if parallel {
                    out.par_chunks_mut(block).enumerate().try_for_each(run)?;
                } else {
                    out.chunks_mut(block).enumerate().try_for_each(run)?;
                }
            }
            4 => {
                let mut value = T::Sum::default();
                for x in a.chunks_exact(w) {
                    value = T::Sum::binary(value, T::sum(T::load(x)), 0)?;
                }
                value.store(&mut out);
            }
            5 => {
                let mut value = T::Product::default();
                for (x, y) in a.chunks_exact(w).zip(b.chunks_exact(w)) {
                    value =
                        T::Product::madd(value, T::product(T::load(x)), T::product(T::load(y)))?;
                }
                value.store(&mut out);
            }
            6 | 7 => matrix::<T>(a, b, &mut out, job)?,
            8 if !out.is_empty() => {
                let run = |(j, column): (usize, &mut [u8])| {
                    for (i, item) in column.chunks_exact_mut(w).enumerate() {
                        let from = (i * n + j) * w;
                        item.copy_from_slice(&a[from..from + w]);
                    }
                };
                if parallel {
                    out.par_chunks_mut(m * w).enumerate().for_each(run);
                } else {
                    out.chunks_mut(m * w).enumerate().for_each(run);
                }
            }
            8 => {}
            _ => return Err(SHAPE),
        }
        Ok(out)
    })
}
