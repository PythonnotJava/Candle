fn set_io_exception(error: &std::io::Error, path: &str) {
    let kind = match error.kind() {
        std::io::ErrorKind::NotFound => 31,
        std::io::ErrorKind::PermissionDenied => 32,
        std::io::ErrorKind::AlreadyExists => 34,
        _ => 29,
    };
    set_typed_exception(kind, &format!("{path}: {error}"));
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_stdout_write(value: *mut CandleObject, newline: bool) {
    if let Some(bytes) = managed_string_bytes(value) {
        let mut out = std::io::stdout();
        let _ = out.write_all(&bytes);
        if newline {
            let _ = out.write_all(b"\n");
        }
        let _ = out.flush();
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_stderr_write(value: *mut CandleObject, newline: bool) {
    if let Some(bytes) = managed_string_bytes(value) {
        let mut out = std::io::stderr();
        let _ = out.write_all(&bytes);
        if newline {
            let _ = out.write_all(b"\n");
        }
        let _ = out.flush();
    }
}
