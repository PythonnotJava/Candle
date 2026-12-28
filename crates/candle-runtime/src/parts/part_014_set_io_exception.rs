fn set_io_exception(error: &std::io::Error, path: &str) {
    let kind = match error.kind() {
        std::io::ErrorKind::NotFound => 31,
        std::io::ErrorKind::PermissionDenied => 32,
        std::io::ErrorKind::AlreadyExists => 34,
        _ => 29,
    };
    set_typed_exception(kind, &format!("{path}: {error}"));
}
fn console_write(value: *mut CandleObject, newline: bool, to_error: bool) {
    // Copy the managed bytes before parking a worker at a GC safepoint.
    if let Some(bytes) = managed_string_bytes(value) {
        if let Err(error) = blocking_io(|| candle_stdlib::console::write(&bytes, newline, to_error)) {
            set_typed_exception(29, &error.to_string());
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_stdout_write(value: *mut CandleObject, newline: bool) {
    console_write(value, newline, false);
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_stderr_write(value: *mut CandleObject, newline: bool) {
    console_write(value, newline, true);
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_stdin_read_line() -> *mut CandleObject {
    match blocking_io(candle_stdlib::console::read_line) {
        Ok(Some(line)) => heap_string(line),
        Ok(None) => std::ptr::null_mut(),
        Err(error) => {
            set_typed_exception(29, &error.to_string());
            std::ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_console_terminal(stream: i64) -> bool {
    candle_stdlib::console::is_terminal(stream)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_console_color(to_error: bool) -> bool {
    candle_stdlib::console::supports_color(to_error)
}
