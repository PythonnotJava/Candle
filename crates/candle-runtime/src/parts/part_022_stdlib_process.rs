// ------------------------------- stdlib bridge: streaming HTTP (SSE)
//
// The reader itself lives in `candle-stdlib::streamx` so the interpreter and
// the native backend share one implementation; these are only the FFI edges.

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_http_stream_start(
    url: *mut CandleObject,
    body: *mut CandleObject,
    headers: *mut CandleObject,
) -> i64 {
    candle_stdlib::streamx::start(&std_string(url), "POST", &std_string(body), &std_string(headers))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_http_stream_start_get(
    url: *mut CandleObject,
    headers: *mut CandleObject,
) -> i64 {
    candle_stdlib::streamx::start(&std_string(url), "GET", "", &std_string(headers))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_http_stream_start_token(
    url: *mut CandleObject,
    body: *mut CandleObject,
    headers: *mut CandleObject,
    token: i64,
) -> i64 {
    candle_stdlib::streamx::start_with_token(
        &std_string(url),
        "POST",
        &std_string(body),
        &std_string(headers),
        token,
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_http_stream_start_get_token(
    url: *mut CandleObject,
    headers: *mut CandleObject,
    token: i64,
) -> i64 {
    candle_stdlib::streamx::start_with_token(&std_string(url), "GET", "", &std_string(headers), token)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_http_stream_poll(handle: i64) -> *mut CandleObject {
    heap_string(candle_stdlib::streamx::poll(handle))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_http_stream_poll_chunk(handle: i64) -> *mut CandleObject {
    heap_string(candle_stdlib::streamx::poll_chunk(handle))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_http_stream_pending_chunks(handle: i64) -> i64 {
    candle_stdlib::streamx::pending_chunks(handle)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_http_stream_pending(handle: i64) -> i64 {
    candle_stdlib::streamx::pending(handle)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_http_stream_done(handle: i64) -> i64 {
    i64::from(candle_stdlib::streamx::done(handle))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_http_stream_stop(handle: i64) {
    candle_stdlib::streamx::stop(handle);
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_http_stream_status(handle: i64) -> *mut CandleObject {
    heap_string(candle_stdlib::streamx::status(handle))
}
