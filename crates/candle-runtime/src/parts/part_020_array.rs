// Panum Array Runtime Implementation
// 15 primitive functions supporting 90% Candle-based panum library

use rayon::prelude::*;

// Helper functions

unsafe fn extract_shape_from_list(list: *mut CandleObject) -> Vec<i64> {
    if list.is_null() {
        return vec![];
    }
    match &(*list).payload {
        ObjectPayload::List { elements, .. } => {
            elements.iter().map(|&e| e as i64).collect()
        }
        _ => vec![],
    }
}

unsafe fn extract_data_from_list(list: *mut CandleObject) -> Vec<f64> {
    if list.is_null() {
        return vec![];
    }
    match &(*list).payload {
        ObjectPayload::List { elements, .. } => {
            elements.iter().map(|&e| f64::from_bits(e)).collect()
        }
        _ => vec![],
    }
}

fn compute_size(shape: &[i64]) -> usize {
    shape.iter().map(|&x| x as usize).product()
}

fn compute_strides(shape: &[i64]) -> Vec<i64> {
    let ndim = shape.len();
    let mut strides = vec![0i64; ndim];
    if ndim == 0 {
        return strides;
    }
    strides[ndim - 1] = 1;
    for i in (0..ndim - 1).rev() {
        strides[i] = strides[i + 1] * shape[i + 1];
    }
    strides
}

// Phase 1: Core primitives (7 functions)

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_allocate(
    shape_list: *mut CandleObject,
    _dtype: u8,
) -> *mut CandleObject {
    let shape = extract_shape_from_list(shape_list);
    let size = compute_size(&shape);
    let strides = compute_strides(&shape);
    let data = vec![0.0f64; size];
    let payload = ObjectPayload::Array {
        data,
        shape,
        strides,
        offset: 0,
        dtype: 2,
    };
    heap().lock().expect("heap lock").allocate(payload, TYPE_ARRAY)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_from_buffer(
    data_list: *mut CandleObject,
    shape_list: *mut CandleObject,
) -> *mut CandleObject {
    let data = extract_data_from_list(data_list);
    let shape = extract_shape_from_list(shape_list);
    let strides = compute_strides(&shape);
    let payload = ObjectPayload::Array {
        data,
        shape,
        strides,
        offset: 0,
        dtype: 2,
    };
    heap().lock().expect("heap lock").allocate(payload, TYPE_ARRAY)
}

/// Number of elements in the array (`Array.size`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_size(array: *mut CandleObject) -> i64 {
    if array.is_null() {
        return 0;
    }
    match &(*array).payload {
        ObjectPayload::Array { shape, .. } => compute_size(shape) as i64,
        _ => 0,
    }
}

/// Number of dimensions (`Array.ndim`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_ndim(array: *mut CandleObject) -> i64 {
    if array.is_null() {
        return 0;
    }
    match &(*array).payload {
        ObjectPayload::Array { shape, .. } => shape.len() as i64,
        _ => 0,
    }
}

/// dtype tag (`Array.dtype`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_dtype(array: *mut CandleObject) -> i64 {
    if array.is_null() {
        return 0;
    }
    match &(*array).payload {
        ObjectPayload::Array { dtype, .. } => *dtype as i64,
        _ => 0,
    }
}

/// `Array.shape` as a `List<int>` of the given specialized list type.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_shape(
    array: *mut CandleObject,
    list_type_id: u32,
) -> *mut CandleObject {
    let mut elements = Vec::new();
    if !array.is_null() {
        if let ObjectPayload::Array { shape, .. } = &(*array).payload {
            for value in shape {
                elements.push(encode_int(*value));
            }
        }
    }
    heap()
        .lock()
        .expect("heap lock")
        .allocate(ObjectPayload::List { elements, elements_are_references: false }, list_type_id)
}

fn encode_int(value: i64) -> u64 {
    value as u64
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_get_flat(
    array: *mut CandleObject,
    index: i64,
) -> f64 {
    if array.is_null() {
        return 0.0;
    }
    match &(*array).payload {
        ObjectPayload::Array { data, offset, .. } => {
            let idx = (*offset as i64 + index) as usize;
            if idx < data.len() {
                data[idx]
            } else {
                0.0
            }
        }
        _ => 0.0,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_set_flat(
    array: *mut CandleObject,
    index: i64,
    value: f64,
) {
    if array.is_null() {
        return;
    }
    match &mut (*array).payload {
        ObjectPayload::Array { data, offset, .. } => {
            let idx = (*offset as i64 + index) as usize;
            if idx < data.len() {
                data[idx] = value;
            }
        }
        _ => {}
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_add(
    left: *mut CandleObject,
    right: *mut CandleObject,
) -> *mut CandleObject {
    if left.is_null() || right.is_null() {
        return std::ptr::null_mut();
    }
    let (left_data, left_shape, left_strides, left_offset) = match &(*left).payload {
        ObjectPayload::Array { data, shape, strides, offset, .. } => {
            (data.clone(), shape.clone(), strides.clone(), *offset)
        }
        _ => return std::ptr::null_mut(),
    };
    let (right_data, _right_shape, _right_strides, right_offset) = match &(*right).payload {
        ObjectPayload::Array { data, shape, strides, offset, .. } => {
            (data.clone(), shape.clone(), strides.clone(), *offset)
        }
        _ => return std::ptr::null_mut(),
    };
    let size = compute_size(&left_shape);
    let result_data: Vec<f64> = (0..size)
        .into_par_iter()
        .map(|i| {
            let li = left_offset + i;
            let ri = right_offset + i;
            left_data[li] + right_data[ri]
        })
        .collect();
    let payload = ObjectPayload::Array {
        data: result_data,
        shape: left_shape,
        strides: left_strides,
        offset: 0,
        dtype: 2,
    };
    heap().lock().expect("heap lock").allocate(payload, TYPE_ARRAY)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_sum(array: *mut CandleObject) -> f64 {
    if array.is_null() {
        return 0.0;
    }
    match &(*array).payload {
        ObjectPayload::Array { data, shape, offset, .. } => {
            let size = compute_size(shape);
            let start = *offset;
            let end = start + size;
            data[start..end].par_iter().sum()
        }
        _ => 0.0,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_parallel_map(
    array: *mut CandleObject,
    function: extern "C" fn(f64) -> f64,
) -> *mut CandleObject {
    if array.is_null() {
        return std::ptr::null_mut();
    }
    let (data, shape, strides, offset, dtype) = match &(*array).payload {
        ObjectPayload::Array { data, shape, strides, offset, dtype } => {
            (data.clone(), shape.clone(), strides.clone(), *offset, *dtype)
        }
        _ => return std::ptr::null_mut(),
    };
    let size = compute_size(&shape);
    let result_data: Vec<f64> = (0..size)
        .into_par_iter()
        .map(|i| function(data[offset + i]))
        .collect();
    let payload = ObjectPayload::Array {
        data: result_data,
        shape,
        strides,
        offset: 0,
        dtype,
    };
    heap().lock().expect("heap lock").allocate(payload, TYPE_ARRAY)
}

/// `_parallel_map` with a Candle closure.
///
/// The closure ABI is `extern "C" fn(closure_ptr, arg) -> ret`, exactly what
/// `CallIndirect` emits, so the runtime can apply it without knowing the
/// lambda's name. The bare function-pointer variant above stays for the case
/// where no captures are involved.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_parallel_map_closure(
    array: *mut CandleObject,
    closure: *mut CandleObject,
) -> *mut CandleObject {
    if array.is_null() || closure.is_null() {
        return std::ptr::null_mut();
    }
    let function = match &(*closure).payload {
        ObjectPayload::Closure { function, .. } => *function,
        _ => return std::ptr::null_mut(),
    };
    let (data, shape, strides, offset, dtype) = match &(*array).payload {
        ObjectPayload::Array { data, shape, strides, offset, dtype } => {
            (data.clone(), shape.clone(), strides.clone(), *offset, *dtype)
        }
        _ => return std::ptr::null_mut(),
    };
    let size = compute_size(&shape);
    let call: extern "C" fn(usize, f64) -> f64 = std::mem::transmute(function);
    // `usize` (not the pointer) so rayon's closure stays `Send`/`Sync`.
    let closure_address = closure as usize;
    let result_data: Vec<f64> = (0..size)
        .into_par_iter()
        .map(|i| call(closure_address, data[offset + i]))
        .collect();
    let payload = ObjectPayload::Array {
        data: result_data,
        shape,
        strides,
        offset: 0,
        dtype,
    };
    heap().lock().expect("heap lock").allocate(payload, TYPE_ARRAY)
}

// Phase 2: Complete operations (5 functions)

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_sub(
    left: *mut CandleObject,
    right: *mut CandleObject,
) -> *mut CandleObject {
    if left.is_null() || right.is_null() {
        return std::ptr::null_mut();
    }
    let (left_data, left_shape, left_strides, left_offset) = match &(*left).payload {
        ObjectPayload::Array { data, shape, strides, offset, .. } => {
            (data.clone(), shape.clone(), strides.clone(), *offset)
        }
        _ => return std::ptr::null_mut(),
    };
    let (right_data, _, _, right_offset) = match &(*right).payload {
        ObjectPayload::Array { data, shape, strides, offset, .. } => {
            (data.clone(), shape.clone(), strides.clone(), *offset)
        }
        _ => return std::ptr::null_mut(),
    };
    let size = compute_size(&left_shape);
    let result_data: Vec<f64> = (0..size)
        .into_par_iter()
        .map(|i| left_data[left_offset + i] - right_data[right_offset + i])
        .collect();
    let payload = ObjectPayload::Array {
        data: result_data,
        shape: left_shape,
        strides: left_strides,
        offset: 0,
        dtype: 2,
    };
    heap().lock().expect("heap lock").allocate(payload, TYPE_ARRAY)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_mul(
    left: *mut CandleObject,
    right: *mut CandleObject,
) -> *mut CandleObject {
    if left.is_null() || right.is_null() {
        return std::ptr::null_mut();
    }
    let (left_data, left_shape, left_strides, left_offset) = match &(*left).payload {
        ObjectPayload::Array { data, shape, strides, offset, .. } => {
            (data.clone(), shape.clone(), strides.clone(), *offset)
        }
        _ => return std::ptr::null_mut(),
    };
    let (right_data, _, _, right_offset) = match &(*right).payload {
        ObjectPayload::Array { data, shape, strides, offset, .. } => {
            (data.clone(), shape.clone(), strides.clone(), *offset)
        }
        _ => return std::ptr::null_mut(),
    };
    let size = compute_size(&left_shape);
    let result_data: Vec<f64> = (0..size)
        .into_par_iter()
        .map(|i| left_data[left_offset + i] * right_data[right_offset + i])
        .collect();
    let payload = ObjectPayload::Array {
        data: result_data,
        shape: left_shape,
        strides: left_strides,
        offset: 0,
        dtype: 2,
    };
    heap().lock().expect("heap lock").allocate(payload, TYPE_ARRAY)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_div(
    left: *mut CandleObject,
    right: *mut CandleObject,
) -> *mut CandleObject {
    if left.is_null() || right.is_null() {
        return std::ptr::null_mut();
    }
    let (left_data, left_shape, left_strides, left_offset) = match &(*left).payload {
        ObjectPayload::Array { data, shape, strides, offset, .. } => {
            (data.clone(), shape.clone(), strides.clone(), *offset)
        }
        _ => return std::ptr::null_mut(),
    };
    let (right_data, _, _, right_offset) = match &(*right).payload {
        ObjectPayload::Array { data, shape, strides, offset, .. } => {
            (data.clone(), shape.clone(), strides.clone(), *offset)
        }
        _ => return std::ptr::null_mut(),
    };
    let size = compute_size(&left_shape);
    let result_data: Vec<f64> = (0..size)
        .into_par_iter()
        .map(|i| left_data[left_offset + i] / right_data[right_offset + i])
        .collect();
    let payload = ObjectPayload::Array {
        data: result_data,
        shape: left_shape,
        strides: left_strides,
        offset: 0,
        dtype: 2,
    };
    heap().lock().expect("heap lock").allocate(payload, TYPE_ARRAY)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_max(array: *mut CandleObject) -> f64 {
    if array.is_null() {
        return 0.0;
    }
    match &(*array).payload {
        ObjectPayload::Array { data, shape, offset, .. } => {
            let size = compute_size(shape);
            let start = *offset;
            let end = start + size;
            data[start..end]
                .par_iter()
                .copied()
                .reduce(|| f64::NEG_INFINITY, f64::max)
        }
        _ => 0.0,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_min(array: *mut CandleObject) -> f64 {
    if array.is_null() {
        return 0.0;
    }
    match &(*array).payload {
        ObjectPayload::Array { data, shape, offset, .. } => {
            let size = compute_size(shape);
            let start = *offset;
            let end = start + size;
            data[start..end]
                .par_iter()
                .copied()
                .reduce(|| f64::INFINITY, f64::min)
        }
        _ => 0.0,
    }
}

// Phase 3: Advanced features (3 functions)

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_matmul(
    left: *mut CandleObject,
    right: *mut CandleObject,
) -> *mut CandleObject {
    if left.is_null() || right.is_null() {
        return std::ptr::null_mut();
    }
    let (left_data, left_shape) = match &(*left).payload {
        ObjectPayload::Array { data, shape, .. } => (data.clone(), shape.clone()),
        _ => return std::ptr::null_mut(),
    };
    let (right_data, right_shape) = match &(*right).payload {
        ObjectPayload::Array { data, shape, .. } => (data.clone(), shape.clone()),
        _ => return std::ptr::null_mut(),
    };
    if left_shape.len() != 2 || right_shape.len() != 2 {
        return std::ptr::null_mut();
    }
    let m = left_shape[0] as usize;
    let k = left_shape[1] as usize;
    let n = right_shape[1] as usize;
    if k != right_shape[0] as usize {
        return std::ptr::null_mut();
    }
    let mut result_data = vec![0.0f64; m * n];
    for i in 0..m {
        for j in 0..n {
            let mut sum = 0.0;
            for p in 0..k {
                sum += left_data[i * k + p] * right_data[p * n + j];
            }
            result_data[i * n + j] = sum;
        }
    }
    let result_shape = vec![m as i64, n as i64];
    let result_strides = compute_strides(&result_shape);
    let payload = ObjectPayload::Array {
        data: result_data,
        shape: result_shape,
        strides: result_strides,
        offset: 0,
        dtype: 2,
    };
    heap().lock().expect("heap lock").allocate(payload, TYPE_ARRAY)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_parallel_reduce(
    array: *mut CandleObject,
    function: extern "C" fn(f64, f64) -> f64,
    initial: f64,
) -> f64 {
    if array.is_null() {
        return initial;
    }
    match &(*array).payload {
        ObjectPayload::Array { data, shape, offset, .. } => {
            let size = compute_size(shape);
            let start = *offset;
            let end = start + size;
            data[start..end]
                .par_iter()
                .copied()
                .reduce(|| initial, |a, b| function(a, b))
        }
        _ => initial,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_array_view(
    array: *mut CandleObject,
    new_shape_list: *mut CandleObject,
    strides_list: *mut CandleObject,
    view_offset: i64,
) -> *mut CandleObject {
    if array.is_null() {
        return std::ptr::null_mut();
    }
    let (data, _, _, base_offset, dtype) = match &(*array).payload {
        ObjectPayload::Array { data, shape, strides, offset, dtype } => {
            (data.clone(), shape.clone(), strides.clone(), *offset, *dtype)
        }
        _ => return std::ptr::null_mut(),
    };
    let new_shape = extract_shape_from_list(new_shape_list);
    let new_strides = extract_shape_from_list(strides_list);
    let new_offset = base_offset + view_offset as usize;
    let payload = ObjectPayload::Array {
        data,
        shape: new_shape,
        strides: new_strides,
        offset: new_offset,
        dtype,
    };
    heap().lock().expect("heap lock").allocate(payload, TYPE_ARRAY)
}
