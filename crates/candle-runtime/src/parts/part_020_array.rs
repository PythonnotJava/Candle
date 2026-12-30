// Dense row-major f64 arrays. All handles expose snapshots for bulk operations.
// Do not keep a managed reference or a lock across callbacks or a GC safepoint.
use rayon::prelude::*;
use std::sync::{Arc, RwLock};

const PANUM_BLOCK: usize = 8192;
const PANUM_PARALLEL: usize = 65536;

fn panum_workers(work: usize, threshold: usize) -> usize {
    if work < threshold || IN_WORKER.get() {
        return 1;
    }
    parallel_workers_for(work)
}

// Pure Rust only. Candle callbacks must go through run_parallel_team instead.
fn panum_install<T: Send>(
    work: usize,
    threshold: usize,
    parallel: impl FnOnce() -> T + Send,
    serial: impl FnOnce() -> T,
) -> T {
    let workers = panum_workers(work, threshold);
    if workers > 1 {
        if let Some(result) = with_parallel_pool(workers, |pool| pool.install(parallel)) {
            return result;
        }
    }
    serial()
}

type ArrayResult<T> = Result<T, &'static str>;

fn panum_error<T: Default>(message: &str) -> T {
    set_typed_exception(TYPE_RANGE_ERROR, message);
    T::default()
}

macro_rules! panum_try {
    ($result:expr) => {
        match $result {
            Ok(value) => value,
            Err(message) => return panum_error(message),
        }
    };
}

fn panum_size(shape: &[i64]) -> ArrayResult<usize> {
    let size = shape.iter().rev().try_fold(1usize, |size, &dim| {
        let dim = usize::try_from(dim).map_err(|_| "Invalid array dimension")?;
        size.checked_mul(dim).ok_or("Array size overflow")
    })?;
    if size > isize::MAX as usize / size_of::<f64>() {
        return Err("Array size overflow");
    }
    Ok(size)
}

fn panum_buffer(size: usize) -> ArrayResult<Vec<f64>> {
    let mut data = Vec::new();
    data.try_reserve_exact(size)
        .map_err(|_| "Array allocation failed")?;
    Ok(data)
}

unsafe fn panum_list<'a>(list: *mut CandleObject) -> ArrayResult<&'a [u64]> {
    match &list.as_ref().ok_or("Missing array list")?.payload {
        ObjectPayload::List {
            elements,
            elements_are_references: false,
        } => Ok(elements),
        _ => Err("Invalid array list"),
    }
}

unsafe fn panum_shape(list: *mut CandleObject) -> ArrayResult<Vec<i64>> {
    Ok(panum_list(list)?.iter().map(|&v| v as i64).collect())
}

unsafe fn panum_array<'a>(object: *mut CandleObject) -> ArrayResult<&'a ArrayData> {
    object
        .as_ref()
        .and_then(|o| o.payload.as_array())
        .ok_or("Invalid array")
}

impl ArrayData {
    fn snapshot(&self) -> Arc<Vec<f64>> {
        Arc::clone(&self.data.read().unwrap())
    }

    fn update(&self, f: impl FnOnce(&mut [f64])) {
        let mut handle = self.data.write().unwrap();
        // Cached pages hold copies. Invalidate before modifying or detaching
        // the buffer; refills take the read lock and observe the new data.
        if self.read_tag.load(Ordering::Relaxed) != 0 {
            self.read_tag.store(0, Ordering::Release);
        }
        let copied = Arc::strong_count(&handle) > 1;
        f(Arc::make_mut(&mut handle).as_mut_slice());
        drop(handle);
        if copied {
            let mut heap = heap().lock().unwrap();
            heap.array_bytes_since_gc = heap.array_bytes_since_gc.saturating_add(self.size * 8);
        }
    }
}

fn panum_new(data: impl Into<Arc<Vec<f64>>>, shape: Vec<i64>) -> *mut CandleObject {
    let data = data.into();
    let array = ArrayData {
        read_tag: std::sync::atomic::AtomicU64::new(0),
        size: data.len(),
        data: RwLock::new(data),
        shape,
    };
    heap()
        .lock()
        .unwrap()
        .allocate(ObjectPayload::Array(Box::new(array)), TYPE_ARRAY)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_allocate(
    shape_list: *mut CandleObject,
    _dtype: u8,
) -> *mut CandleObject {
    let shape = panum_try!(panum_shape(shape_list));
    let size = panum_try!(panum_size(&shape));
    let mut data = panum_try!(panum_buffer(size));
    data.resize(size, 0.0);
    panum_new(data, shape)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_from_buffer(
    data_list: *mut CandleObject,
    shape_list: *mut CandleObject,
) -> *mut CandleObject {
    let shape = panum_try!(panum_shape(shape_list));
    let size = panum_try!(panum_size(&shape));
    let values = panum_try!(panum_list(data_list));
    if size != values.len() {
        return panum_error("Array buffer length does not match shape");
    }
    let data: Vec<_> = values.iter().map(|&bits| f64::from_bits(bits)).collect();
    panum_new(data, shape)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_size(array: *mut CandleObject) -> i64 {
    panum_try!(panum_array(array)).size as i64
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_ndim(array: *mut CandleObject) -> i64 {
    panum_try!(panum_array(array)).shape.len() as i64
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_dtype(array: *mut CandleObject) -> i64 {
    panum_try!(panum_array(array));
    2
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_shape(
    array: *mut CandleObject,
    list_type_id: u32,
) -> *mut CandleObject {
    let a = panum_try!(panum_array(array));
    let elements = a.shape.iter().map(|&d| d as u64).collect();
    heap().lock().unwrap().allocate(
        ObjectPayload::List {
            elements,
            elements_are_references: false,
        },
        list_type_id,
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_get_flat(array: *mut CandleObject, index: i64) -> f64 {
    let a = panum_try!(panum_array(array));
    if index < 0 || index as usize >= a.size {
        return panum_error("Array index out of range");
    }
    a.read_flat(index as usize)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_set_flat(array: *mut CandleObject, index: i64, value: f64) {
    let a = panum_try!(panum_array(array));
    if index < 0 || index as usize >= a.size {
        return panum_error("Array index out of range");
    }
    a.update(|data| data[index as usize] = value);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_copy(array: *mut CandleObject) -> *mut CandleObject {
    let a = panum_try!(panum_array(array));
    panum_new(a.snapshot(), a.shape.clone())
}

fn panum_init(data: &mut [f64], f: impl Fn(usize) -> f64 + Sync) {
    let write = |(i, v): (usize, &mut f64)| *v = f(i);
    let parallel = panum_install(
        data.len(),
        PANUM_PARALLEL,
        || {
            data.par_iter_mut()
                .enumerate()
                .with_min_len(PANUM_BLOCK)
                .for_each(write);
            true
        },
        || false,
    );
    if !parallel {
        data.iter_mut().enumerate().for_each(write);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_fill(
    array: *mut CandleObject,
    value: f64,
) -> *mut CandleObject {
    panum_try!(panum_array(array)).update(|data| panum_init(data, |_| value));
    array
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_iota(
    array: *mut CandleObject,
    start: f64,
    step: f64,
) -> *mut CandleObject {
    panum_try!(panum_array(array)).update(|data| panum_init(data, |i| start + i as f64 * step));
    array
}

unsafe fn panum_binary(
    left: *mut CandleObject,
    right: *mut CandleObject,
    op: impl Fn(f64, f64) -> f64 + Sync,
) -> *mut CandleObject {
    let a = panum_try!(panum_array(left));
    let b = panum_try!(panum_array(right));
    if a.shape != b.shape {
        return panum_error("Array shape mismatch");
    }
    let (x, y) = (a.snapshot(), b.snapshot());
    let apply = |(&u, &v): (&f64, &f64)| op(u, v);
    let data: Vec<f64> = panum_install(
        a.size,
        PANUM_PARALLEL,
        || {
            x.par_iter()
                .zip(y.par_iter())
                .with_min_len(PANUM_BLOCK)
                .map(apply)
                .collect()
        },
        || x.iter().zip(y.iter()).map(apply).collect(),
    );
    panum_new(data, a.shape.clone())
}

macro_rules! panum_binary_ffi {
    ($name:ident, $op:tt) => {
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name(left: *mut CandleObject,right: *mut CandleObject) -> *mut CandleObject {
            panum_binary(left,right,|a,b| a $op b)
        }
    };
}

panum_binary_ffi!(candle_array_add, +);
panum_binary_ffi!(candle_array_sub, -);
panum_binary_ffi!(candle_array_mul, *);
panum_binary_ffi!(candle_array_div, /);

// Keep block boundaries, SIMD lanes and merge order independent of worker count.
// Eight independent sums expose vectorization without reassociating with fast-math.
fn panum_sum_block(values: &[f64], f: impl Fn(usize, f64) -> f64) -> f64 {
    let mut lanes = [0.0; 8];
    let mut rows = values.chunks_exact(8);
    for (row, chunk) in rows.by_ref().enumerate() {
        for j in 0..8 {
            lanes[j] += f(row * 8 + j, chunk[j]);
        }
    }
    let mut sum: f64 = lanes.iter().sum();
    let start = values.len() - rows.remainder().len();
    for (i, &v) in rows.remainder().iter().enumerate() {
        sum += f(start + i, v);
    }
    sum
}

fn panum_blocks(
    data: &[f64],
    block: impl Fn(usize, &[f64]) -> f64 + Sync,
    identity: f64,
    merge: fn(f64, f64) -> f64,
) -> f64 {
    let apply = |(i, chunk): (usize, &[f64])| block(i * PANUM_BLOCK, chunk);
    panum_install(
        data.len(),
        // Small reductions cost less than scheduling another pool dispatch.
        // Keep chunk boundaries and merge order identical on both paths.
        256 * 1024,
        || {
            data.par_chunks(PANUM_BLOCK)
                .enumerate()
                .map(apply)
                .collect::<Vec<_>>()
                .into_iter()
                .fold(identity, merge)
        },
        || {
            data.chunks(PANUM_BLOCK)
                .enumerate()
                .map(apply)
                .fold(identity, merge)
        },
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_sum(array: *mut CandleObject) -> f64 {
    let a = panum_try!(panum_array(array)).snapshot();
    panum_blocks(&a, |_, x| panum_sum_block(x, |_, v| v), 0.0, |x, y| x + y)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_squared_deviations(
    array: *mut CandleObject,
    mean: f64,
) -> f64 {
    let a = panum_try!(panum_array(array)).snapshot();
    panum_blocks(
        &a,
        |_, x| panum_sum_block(x, |_, v| (v - mean) * (v - mean)),
        0.0,
        |x, y| x + y,
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_dot(
    left: *mut CandleObject,
    right: *mut CandleObject,
) -> f64 {
    let a = panum_try!(panum_array(left));
    let b = panum_try!(panum_array(right));
    if a.shape != b.shape {
        return panum_error("Array shape mismatch");
    }
    let (x, y) = (a.snapshot(), b.snapshot());
    panum_blocks(
        &x,
        |start, block| {
            let other = &y[start..start + block.len()];
            panum_sum_block(block, |i, v| v * other[i])
        },
        0.0,
        |x, y| x + y,
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_max(array: *mut CandleObject) -> f64 {
    let a = panum_try!(panum_array(array)).snapshot();
    panum_blocks(
        &a,
        |_, x| x.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        f64::NEG_INFINITY,
        f64::max,
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_min(array: *mut CandleObject) -> f64 {
    let a = panum_try!(panum_array(array)).snapshot();
    panum_blocks(
        &a,
        |_, x| x.iter().copied().fold(f64::INFINITY, f64::min),
        f64::INFINITY,
        f64::min,
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_convolve(
    array: *mut CandleObject,
    kernel: *mut CandleObject,
    mode: i64,
) -> *mut CandleObject {
    let a = panum_try!(panum_array(array));
    let b = panum_try!(panum_array(kernel));
    let (input, weights) = (a.snapshot(), b.snapshot());
    let plan = panum_try!(candle_stdlib::convolution::Convolution::new(
        &input, &a.shape, &weights, &b.shape, mode,
    ));
    let shape = plan.shape();
    let len = panum_try!(panum_size(&shape));
    let mut output = panum_try!(panum_buffer(len));
    output.resize(len, 0.0);
    // Keep each output tile hot across all coefficients. Inside a parallel
    // section, use the caller's worker and never start a second team.
    const TILE: usize = 2048;
    let split = len > TILE && panum_install(
        plan.work(), 512 * 1024,
        || {
            output.par_chunks_mut(TILE).enumerate()
                .for_each(|(i, dst)| plan.accumulate(i * TILE, dst));
            true
        },
        || false,
    );
    if !split {
        for (i, dst) in output.chunks_mut(TILE).enumerate() {
            plan.accumulate(i * TILE, dst);
        }
    }
    panum_new(output, shape)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_matmul(
    left: *mut CandleObject,
    right: *mut CandleObject,
) -> *mut CandleObject {
    panum_product(left, right, false)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_solve(left: *mut CandleObject, right: *mut CandleObject) -> *mut CandleObject {
    let a = panum_try!(panum_array(left));
    let b = panum_try!(panum_array(right));
    let out = panum_try!(candle_stdlib::panum::solve(&a.shape, &a.snapshot(), &b.shape, &b.snapshot()));
    panum_new(out, b.shape.to_vec())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_fast_matmul(left: *mut CandleObject, right: *mut CandleObject) -> *mut CandleObject {
    panum_product(left, right, true)
}

unsafe fn panum_product(left: *mut CandleObject, right: *mut CandleObject, fast: bool) -> *mut CandleObject {
    let a = panum_try!(panum_array(left));
    let b = panum_try!(panum_array(right));
    let ([m, k], [other, n]) = (a.shape.as_slice(), b.shape.as_slice()) else {
        return panum_error("matmul requires 2-D arrays");
    };
    if k != other {
        return panum_error("matmul inner dimensions differ");
    }
    let shape = vec![*m, *n];
    panum_try!(panum_size(&shape));
    let product = if fast { panum_matrix::fast_matmul } else { panum_matrix::matmul };
    let data = panum_try!(product(
        &a.snapshot(),
        &b.snapshot(),
        *m as usize,
        *k as usize,
        *n as usize,
    ));
    panum_new(data, shape)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_transpose(array: *mut CandleObject) -> *mut CandleObject {
    let a = panum_try!(panum_array(array));
    let [rows, cols] = a.shape.as_slice() else {
        return panum_error("transpose requires a 2-D array");
    };
    let data = panum_matrix::transpose(&a.snapshot(), *rows as usize, *cols as usize);
    panum_new(data, vec![*cols, *rows])
}

fn panum_view(
    source: Arc<Vec<f64>>,
    shape: &[i64],
    strides: &[i64],
    offset: i64,
) -> ArrayResult<Arc<Vec<f64>>> {
    let size = panum_size(shape)?;
    if strides.is_empty() {
        if offset != 0 || size != source.len() {
            return Err("Array reshape size mismatch");
        }
        return Ok(source);
    }
    if shape.len() != strides.len() {
        return Err("Array view stride rank mismatch");
    }
    if offset < 0 || offset as usize > source.len() {
        return Err("Array view out of range");
    }
    if size == 0 {
        return Ok(Arc::new(Vec::new()));
    }
    // Check extrema before allocating or indexing. Negative strides are valid.
    let (mut lo, mut hi) = (i128::from(offset), i128::from(offset));
    let mut contiguous = true;
    let mut step = 1;
    for (&dim, &stride) in shape.iter().zip(strides).rev() {
        let delta = i128::from(dim - 1) * i128::from(stride);
        lo += delta.min(0);
        hi += delta.max(0);
        if lo < 0 || hi >= source.len() as i128 {
            return Err("Array view out of range");
        }
        contiguous &= dim <= 1 || stride == step;
        step *= dim;
    }
    if contiguous && offset == 0 && size == source.len() {
        return Ok(source);
    }
    let mut result = panum_buffer(size)?;
    if contiguous {
        result.extend_from_slice(&source[offset as usize..offset as usize + size]);
        return Ok(Arc::new(result));
    }
    for mut i in 0..size {
        let mut pos = offset;
        for (&dim, &stride) in shape.iter().zip(strides).rev() {
            pos += (i % dim as usize) as i64 * stride;
            i /= dim as usize;
        }
        result.push(source[pos as usize]);
    }
    Ok(Arc::new(result))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_view(
    array: *mut CandleObject,
    new_shape_list: *mut CandleObject,
    strides_list: *mut CandleObject,
    view_offset: i64,
) -> *mut CandleObject {
    let a = panum_try!(panum_array(array));
    let shape = panum_try!(panum_shape(new_shape_list));
    let strides = panum_try!(panum_shape(strides_list));
    let data = panum_try!(panum_view(a.snapshot(), &shape, &strides, view_offset));
    panum_new(data, shape)
}

unsafe fn panum_map(array: *mut CandleObject, f: impl Fn(f64) -> f64 + Sync) -> *mut CandleObject {
    let a = panum_try!(panum_array(array));
    let (data, shape) = (a.snapshot(), a.shape.clone());
    let workers = panum_workers(data.len(), PANUM_BLOCK).min(data.len());
    let mut output = panum_try!(panum_buffer(data.len()));
    let apply =
        |src: &[f64], dst: &mut [std::mem::MaybeUninit<f64>], failure: Option<&ParallelFailure>| {
            for (i, (value, slot)) in src.iter().zip(dst).enumerate() {
                slot.write(f(*value));
                if parallel_callback_stopped(i, failure) {
                    return false;
                }
            }
            true
        };
    let slots = &mut output.spare_capacity_mut()[..data.len()];
    if workers < 2 {
        if !apply(&data, slots, None) {
            return ptr::null_mut();
        }
    } else {
        // Each worker locks its own disjoint output slice exactly once.
        let width = data.len().div_ceil(workers);
        let parts: Vec<_> = slots.chunks_mut(width).map(Mutex::new).collect();
        let results = run_parallel_team(workers, |id, failure| {
            let Some(part) = parts.get(id) else {
                return true;
            };
            let mut dst = part.lock().unwrap();
            let start = id * width;
            apply(&data[start..start + dst.len()], &mut dst, Some(failure))
        });
        let Some(done) = results else {
            set_typed_exception(TYPE_STATE_ERROR, "Could not start parallel array workers");
            return ptr::null_mut();
        };
        if !done.into_iter().all(|v| v) || candle_rt_exception_has() {
            return ptr::null_mut();
        }
    }
    // SAFETY: the complete input and output are equally long, and every
    // disjoint chunk finished without cancellation. All slots were written.
    unsafe { output.set_len(data.len()) };
    panum_new(output, shape)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_parallel_map(
    array: *mut CandleObject,
    function: extern "C" fn(f64) -> f64,
) -> *mut CandleObject {
    panum_map(array, |x| function(x))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_parallel_map_closure(
    array: *mut CandleObject,
    closure: *mut CandleObject,
) -> *mut CandleObject {
    let address = panum_try!(parallel_closure(closure));
    let call: extern "C" fn(usize, f64) -> f64 = std::mem::transmute(address);
    let environment = closure as usize;
    panum_map(array, |x| call(environment, x))
}

unsafe fn panum_reduce(
    array: *mut CandleObject,
    initial: f64,
    f: impl Fn(f64, f64) -> f64 + Sync,
) -> f64 {
    let data = panum_try!(panum_array(array)).snapshot();
    let workers = panum_workers(data.len(), PANUM_BLOCK).min(data.len());
    let fold = |mut acc: f64, values: &[f64], failure: Option<&ParallelFailure>| {
        for (i, &v) in values.iter().enumerate() {
            acc = f(acc, v);
            if parallel_callback_stopped(i, failure) {
                break;
            }
        }
        acc
    };
    if workers < 2 {
        return fold(initial, &data, None);
    }
    // Use the first item of each nonempty chunk as its seed. The caller's
    // initial value participates exactly once, even when it is not an identity.
    let parts = run_parallel_team(workers, |id, failure| {
        let start = id * data.len() / workers;
        let end = (id + 1) * data.len() / workers;
        fold(data[start], &data[start + 1..end], Some(failure))
    });
    let Some(parts) = parts else {
        set_typed_exception(TYPE_STATE_ERROR, "Could not start parallel array workers");
        return initial;
    };
    if candle_rt_exception_has() {
        return initial;
    }
    fold(initial, &parts, None)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_parallel_reduce(
    array: *mut CandleObject,
    function: extern "C" fn(f64, f64) -> f64,
    initial: f64,
) -> f64 {
    panum_reduce(array, initial, |x, y| function(x, y))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_parallel_reduce_closure(
    array: *mut CandleObject,
    closure: *mut CandleObject,
    initial: f64,
) -> f64 {
    let address = panum_try!(parallel_closure(closure));
    let call: extern "C" fn(usize, f64, f64) -> f64 = std::mem::transmute(address);
    let environment = closure as usize;
    panum_reduce(array, initial, |x, y| call(environment, x, y))
}
