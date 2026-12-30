// The Cpu facade passes typed lists. The caller keeps them rooted throughout
// the native call. The kernels only read the slices and never call into Candle.
fn cpu_values(list: Option<&CandleObject>) -> Option<&[f64]> {
    let ObjectPayload::List {
        elements,
        elements_are_references: false,
    } = &list?.payload
    else {
        return None;
    };
    if elements.is_empty() {
        return Some(&[]);
    }
    // SAFETY: List<double> stores each value's f64::to_bits() in a u64 slot.
    // Both types are 64 bits, all bit patterns are valid, and the view has
    // the same lifetime as the original immutable borrow.
    const {
        assert!(align_of::<u64>() >= align_of::<f64>());
    }
    Some(unsafe { slice::from_raw_parts(elements.as_ptr().cast::<f64>(), elements.len()) })
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_cpu_arch() -> *mut CandleObject {
    heap_string(candle_cpu::ARCH.to_owned())
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_cpu_logical_cores() -> i64 {
    candle_cpu::logical_cores() as i64
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_cpu_features(list_type_id: u32) -> *mut CandleObject {
    std_list(
        candle_cpu::features()
            .iter()
            .map(|&name| name.to_owned())
            .collect(),
        list_type_id,
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_cpu_has(feature: *mut CandleObject) -> bool {
    candle_cpu::has(&std_string(feature))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_cpu_backend() -> *mut CandleObject {
    heap_string(candle_cpu::backend().to_owned())
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_cpu_lanes() -> i64 {
    candle_cpu::lanes() as i64
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_cpu_sum(list: *mut CandleObject) -> f64 {
    match cpu_values(unsafe { list.as_ref() }) {
        Some(values) => candle_cpu::sum(values),
        None => {
            set_typed_exception(TYPE_TYPE_ASSERTION_ERROR, "Expected List<double>");
            0.0
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_cpu_nonzero_indices(
    list: *mut CandleObject,
    type_id: u32,
) -> *mut CandleObject {
    let Some(data) = cpu_values(unsafe { list.as_ref() }) else {
        set_typed_exception(TYPE_TYPE_ASSERTION_ERROR, "Expected List<double>");
        return ptr::null_mut();
    };
    let mut elements = Vec::new();
    candle_cpu::for_each_nonzero(data, |i, _| elements.push(i as u64));
    heap().lock().unwrap().allocate(
        ObjectPayload::List {
            elements,
            elements_are_references: false,
        },
        type_id,
    )
}

fn cpu_pair(
    a: Option<&CandleObject>,
    b: Option<&CandleObject>,
    kernel: fn(&[f64], &[f64]) -> f64,
) -> f64 {
    let (Some(a), Some(b)) = (cpu_values(a), cpu_values(b)) else {
        set_typed_exception(TYPE_TYPE_ASSERTION_ERROR, "Expected List<double>");
        return 0.0;
    };
    if a.len() != b.len() {
        set_typed_exception(TYPE_RANGE_ERROR, "CPU kernel requires equal lengths");
        return 0.0;
    }
    kernel(a, b)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_cpu_dot(a: *mut CandleObject, b: *mut CandleObject) -> f64 {
    unsafe { cpu_pair(a.as_ref(), b.as_ref(), candle_cpu::dot) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_cpu_squared_distance(
    a: *mut CandleObject,
    b: *mut CandleObject,
) -> f64 {
    unsafe { cpu_pair(a.as_ref(), b.as_ref(), candle_cpu::squared_distance) }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_cpu_pop_count(word: i64) -> i64 {
    candle_cpu::popcount(word as u64) as i64
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_cpu_leading_zeros(word: i64) -> i64 {
    word.leading_zeros() as i64
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_cpu_trailing_zeros(word: i64) -> i64 {
    word.trailing_zeros() as i64
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_cpu_rotate_left(word: i64, count: i64) -> i64 {
    word.rotate_left(count as u32)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_cpu_rotate_right(word: i64, count: i64) -> i64 {
    word.rotate_right(count as u32)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_cpu_reverse_bits(word: i64) -> i64 {
    word.reverse_bits()
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_cpu_byte_swap(word: i64) -> i64 {
    word.swap_bytes()
}

// ---------------------------------------------------------------------------
// Elementwise SIMD kernels.
//
// Each returns a fresh `List<double>` allocated with `type_id`, so the Candle
// side gets a normal typed list back. Inputs are borrowed slices (see
// `cpu_values`) and must be equal length for the binary ones.
// ---------------------------------------------------------------------------

/// Transfer the owned result into a Candle list so conversion can reuse its allocation.
///
/// `List<double>` stores each value's `f64::to_bits()` in a `u64` slot, which
/// is what `cpu_values` reads back.
fn heap_double_list(values: Vec<f64>, type_id: u32) -> *mut CandleObject {
    let elements: Vec<u64> = values.into_iter().map(f64::to_bits).collect();
    heap().lock().unwrap().allocate(
        ObjectPayload::List {
            elements,
            elements_are_references: false,
        },
        type_id,
    )
}

/// Shared body for the binary elementwise kernels.
fn cpu_elementwise(
    a: Option<&CandleObject>,
    b: Option<&CandleObject>,
    type_id: u32,
    kernel: fn(&mut [f64], &[f64], &[f64]) -> usize,
) -> *mut CandleObject {
    let (Some(a), Some(b)) = (cpu_values(a), cpu_values(b)) else {
        set_typed_exception(TYPE_TYPE_ASSERTION_ERROR, "Expected List<double>");
        return ptr::null_mut();
    };
    if a.len() != b.len() {
        set_typed_exception(TYPE_RANGE_ERROR, "CPU kernel requires equal lengths");
        return ptr::null_mut();
    }
    let mut out = vec![0.0; a.len()];
    kernel(&mut out, a, b);
    heap_double_list(out, type_id)
}

/// Shared body for the unary elementwise kernels.
fn cpu_elementwise_unary(
    a: Option<&CandleObject>,
    type_id: u32,
    kernel: fn(&mut [f64], &[f64]) -> usize,
) -> *mut CandleObject {
    let Some(a) = cpu_values(a) else {
        set_typed_exception(TYPE_TYPE_ASSERTION_ERROR, "Expected List<double>");
        return ptr::null_mut();
    };
    let mut out = vec![0.0; a.len()];
    kernel(&mut out, a);
    heap_double_list(out, type_id)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_cpu_add(
    a: *mut CandleObject,
    b: *mut CandleObject,
    type_id: u32,
) -> *mut CandleObject {
    cpu_elementwise(unsafe { a.as_ref() }, unsafe { b.as_ref() }, type_id, candle_cpu::add_into)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_cpu_sub(
    a: *mut CandleObject,
    b: *mut CandleObject,
    type_id: u32,
) -> *mut CandleObject {
    cpu_elementwise(unsafe { a.as_ref() }, unsafe { b.as_ref() }, type_id, candle_cpu::sub_into)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_cpu_mul(
    a: *mut CandleObject,
    b: *mut CandleObject,
    type_id: u32,
) -> *mut CandleObject {
    cpu_elementwise(unsafe { a.as_ref() }, unsafe { b.as_ref() }, type_id, candle_cpu::mul_into)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_cpu_div(
    a: *mut CandleObject,
    b: *mut CandleObject,
    type_id: u32,
) -> *mut CandleObject {
    cpu_elementwise(unsafe { a.as_ref() }, unsafe { b.as_ref() }, type_id, candle_cpu::div_into)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_cpu_scale(
    a: *mut CandleObject,
    factor: f64,
    type_id: u32,
) -> *mut CandleObject {
    let Some(a) = cpu_values(unsafe { a.as_ref() }) else {
        set_typed_exception(TYPE_TYPE_ASSERTION_ERROR, "Expected List<double>");
        return ptr::null_mut();
    };
    let mut out = vec![0.0; a.len()];
    candle_cpu::scale_into(&mut out, a, factor);
    heap_double_list(out, type_id)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_cpu_axpy(
    y: *mut CandleObject,
    factor: f64,
    x: *mut CandleObject,
    type_id: u32,
) -> *mut CandleObject {
    let (Some(y), Some(x)) = (cpu_values(unsafe { y.as_ref() }), cpu_values(unsafe { x.as_ref() }))
    else {
        set_typed_exception(TYPE_TYPE_ASSERTION_ERROR, "Expected List<double>");
        return ptr::null_mut();
    };
    if y.len() != x.len() {
        set_typed_exception(TYPE_RANGE_ERROR, "CPU kernel requires equal lengths");
        return ptr::null_mut();
    }
    let mut out = vec![0.0; y.len()];
    candle_cpu::axpy_into(&mut out, y, factor, x);
    heap_double_list(out, type_id)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_cpu_fill(
    length: i64,
    value: f64,
    type_id: u32,
) -> *mut CandleObject {
    if length < 0 {
        set_typed_exception(TYPE_RANGE_ERROR, "CPU fill requires a non-negative length");
        return ptr::null_mut();
    }
    let Ok(length) = usize::try_from(length) else {
        set_typed_exception(TYPE_RANGE_ERROR, "CPU fill size exceeds available capacity");
        return ptr::null_mut();
    };
    let mut out = Vec::new();
    if out.try_reserve_exact(length).is_err() {
        set_typed_exception(TYPE_RANGE_ERROR, "CPU fill size exceeds available capacity");
        return ptr::null_mut();
    }
    // Initialize in one pass without first filling the entire vector with zeros.
    out.resize(length, value);
    heap_double_list(out, type_id)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_cpu_abs(
    a: *mut CandleObject,
    type_id: u32,
) -> *mut CandleObject {
    cpu_elementwise_unary(unsafe { a.as_ref() }, type_id, candle_cpu::abs_into)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_cpu_sqrt(
    a: *mut CandleObject,
    type_id: u32,
) -> *mut CandleObject {
    cpu_elementwise_unary(unsafe { a.as_ref() }, type_id, candle_cpu::sqrt_into)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_cpu_clamp(
    a: *mut CandleObject,
    low: f64,
    high: f64,
    type_id: u32,
) -> *mut CandleObject {
    let Some(a) = cpu_values(unsafe { a.as_ref() }) else {
        set_typed_exception(TYPE_TYPE_ASSERTION_ERROR, "Expected List<double>");
        return ptr::null_mut();
    };
    if low.is_nan() || high.is_nan() || low > high {
        set_typed_exception(TYPE_RANGE_ERROR, "CPU clamp requires ordered bounds");
        return ptr::null_mut();
    }
    let mut out = vec![0.0; a.len()];
    candle_cpu::clamp_into(&mut out, a, low, high);
    heap_double_list(out, type_id)
}

#[cfg(test)]
mod cpu_abi_tests {
    use super::*;

    #[test]
    fn scalar_slots_are_borrowed_as_f64_and_references_are_rejected() {
        let values = vec![0.5f64.to_bits(), (-1.25f64).to_bits(), (-0.0f64).to_bits()];
        let original = values.as_ptr();
        let mut list = CandleObject {
            type_id: 100,
            marked: false,
            payload: ObjectPayload::List {
                elements: values,
                elements_are_references: false,
            },
        };
        let borrowed = cpu_values(Some(&list)).unwrap();
        assert_eq!(borrowed.as_ptr().cast::<u64>(), original);
        assert_eq!(borrowed[2].to_bits(), (-0.0f64).to_bits());
        assert_eq!(unsafe { candle_rt_cpu_sum(&mut list) }, -0.75);
        if let ObjectPayload::List {
            elements_are_references,
            ..
        } = &mut list.payload
        {
            *elements_are_references = true;
        }
        assert!(cpu_values(Some(&list)).is_none());
        assert!(cpu_values(None).is_none());
    }
}
