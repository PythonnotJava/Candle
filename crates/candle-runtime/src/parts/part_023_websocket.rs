use candle_stdlib::websocket;

// Only Rust-owned inputs cross blocking_io. Managed results are allocated
// after rejoining the GC barrier, including on failed handshakes.
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_ws_connect(
    url: *mut CandleObject,
    timeout: i64,
    limit: i64,
) -> i64 {
    let url = std_string(url);
    blocking_io(|| websocket::connect(&url, timeout, limit))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_ws_bind(
    host: *mut CandleObject,
    port: i64,
    timeout: i64,
    limit: i64,
) -> i64 {
    let host = std_string(host);
    blocking_io(|| websocket::bind(&host, port, timeout, limit))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_ws_port(id: i64) -> i64 {
    websocket::port(id)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_ws_accept(id: i64) -> i64 {
    blocking_io(|| websocket::accept(id))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_ws_open(id: i64) -> bool {
    websocket::is_open(id)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_ws_send_text(id: i64, text: *mut CandleObject) -> bool {
    let text = std_string(text);
    blocking_io(|| websocket::send_text(id, text))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_ws_send_bytes(
    id: i64,
    opcode: i64,
    bytes: *mut CandleObject,
) -> bool {
    let bytes = std_bytes(bytes);
    blocking_io(|| websocket::send_bytes(id, opcode, bytes))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_ws_receive(id: i64) -> *mut CandleObject {
    let kind = blocking_io(|| websocket::receive(id));
    heap_string(kind.to_owned())
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_ws_take_text() -> *mut CandleObject {
    heap_string(websocket::take_text())
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_ws_take_bytes(type_id: u32) -> *mut CandleObject {
    std_bytes_list(websocket::take_bytes().into_iter(), type_id)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_ws_close_code() -> i64 {
    websocket::close_code()
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_ws_close(id: i64, code: i64, reason: *mut CandleObject) -> bool {
    let reason = std_string(reason);
    blocking_io(|| websocket::close(id, code, reason))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_ws_last_error() -> *mut CandleObject {
    heap_string(websocket::last_error())
}
