// Aliases for compatibility with generated code

#[unsafe(no_mangle)]
pub extern "C" fn String__codePointAt(value: *mut CandleObject, index: i64) -> i64 {
    unsafe { candle_rt_string_code_point_at(value, index) as i64 }
}

#[unsafe(no_mangle)]
pub extern "C" fn String__substring(
    value: *mut CandleObject,
    start: i64,
    end: i64,
) -> i64 {
    unsafe { candle_rt_string_substring(value, start, end) as i64 }
}

#[unsafe(no_mangle)]
pub extern "C" fn List____set__(value: *mut CandleObject, index: i64, element: i64) {
    unsafe { candle_rt_list_set(value, index, element as u64) };
}
