//! Rust implementations imported by Candle `ellipsis` declarations.
//!
//! These functions deliberately use the Rust ABI. There is no `extern "C"`
//! declaration in this extension library.

#[unsafe(no_mangle)]
pub extern "Rust" fn rust_add(left: i64, right: i64) -> i64 {
    left + right
}

#[unsafe(no_mangle)]
pub extern "Rust" fn rust_hypotenuse_squared(x: f64, y: f64) -> f64 {
    x * x + y * y
}

#[unsafe(no_mangle)]
pub extern "Rust" fn rust_is_even(value: i64) -> bool {
    value % 2 == 0
}

#[unsafe(no_mangle)]
pub extern "Rust" fn rust_next_char(value: u32) -> u32 {
    char::from_u32(value)
        .and_then(|character| char::from_u32(character as u32 + 1))
        .map_or(value, |character| character as u32)
}

#[unsafe(no_mangle)]
pub extern "Rust" fn rust_record(value: i64) {
    // A visible side effect proves that a void Rust ABI function was invoked.
    eprintln!("rust_record:{value}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exported_implementations_work_in_rust() {
        assert_eq!(rust_add(20, 22), 42);
        assert_eq!(rust_hypotenuse_squared(3.0, 4.0), 25.0);
        assert!(rust_is_even(42));
        assert_eq!(rust_next_char('A' as u32), 'B' as u32);
    }
}
