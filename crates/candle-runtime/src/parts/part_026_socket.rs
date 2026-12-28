use candle_stdlib::socket as net_socket;

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_socket_connect(v0: *mut CandleObject, v1: i64, v2: i64) -> i64 {
    let v0 = std_string(v0);
    blocking_io(|| net_socket::connect(&v0, v1, v2))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_socket_bind(
    v0: *mut CandleObject,
    v1: i64,
    v2: i64,
    v3: bool,
) -> i64 {
    let v0 = std_string(v0);
    blocking_io(|| net_socket::bind(&v0, v1, v2, v3))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_socket_accept(v0: i64) -> i64 {
    blocking_io(|| net_socket::accept(v0))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_socket_read(
    v0: i64,
    v1: i64,
    v2: bool,
    type_id: u32,
) -> *mut CandleObject {
    std_bytes_list(
        blocking_io(|| net_socket::read(v0, v1, v2)).into_iter(),
        type_id,
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_socket_write(v0: i64, v1: *mut CandleObject) -> i64 {
    let v1 = std_bytes(v1);
    blocking_io(|| net_socket::write(v0, &v1))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_socket_send_to(
    v0: i64,
    v1: *mut CandleObject,
    v2: i64,
    v3: *mut CandleObject,
) -> i64 {
    let v1 = std_string(v1);
    let v3 = std_bytes(v3);
    blocking_io(|| net_socket::send_to(v0, &v1, v2, &v3))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_socket_receive(v0: i64, type_id: u32) -> *mut CandleObject {
    std_bytes_list(blocking_io(|| net_socket::receive(v0)).into_iter(), type_id)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_socket_host(v0: i64, v1: i64) -> *mut CandleObject {
    heap_string(net_socket::host(v0, v1))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_socket_port(v0: i64, v1: i64) -> i64 {
    net_socket::port(v0, v1)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_socket_set_timeout(v0: i64, v1: i64) -> bool {
    net_socket::set_timeout(v0, v1)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_socket_no_delay(v0: i64, v1: bool) -> bool {
    net_socket::no_delay(v0, v1)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_socket_finish(v0: i64) -> bool {
    blocking_io(|| net_socket::finish(v0))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_socket_close(v0: i64) {
    blocking_io(|| net_socket::close(v0))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_socket_error() -> *mut CandleObject {
    heap_string(net_socket::error())
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_socket_timeout_error() -> bool {
    net_socket::timeout_error()
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_socket_ok() -> bool {
    net_socket::ok()
}
