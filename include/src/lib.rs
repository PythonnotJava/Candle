//! Candle 编程语言的 Rust 绑定
//!
//! 允许在 Rust 应用中嵌入和执行 Candle 脚本。
//!
//! # 示例
//!
//! ```no_run
//! use candle::{Runtime, Value};
//!
//! fn main() -> candle::Result<()> {
//!     // 创建运行时
//!     let mut rt = Runtime::new();
//!
//!     // 执行简单表达式
//!     let result = rt.eval("1 + 2")?;
//!     println!("1 + 2 = {}", result.as_int()?);
//!
//!     // 执行脚本
//!     rt.eval(r#"
//!         int fibonacci(int n) {
//!             if (n <= 1) return n;
//!             return fibonacci(n - 1) + fibonacci(n - 2);
//!         }
//!     "#)?;
//!
//!     // 调用函数
//!     let fib = rt.get_global("fibonacci").expect("fibonacci not found");
//!     let result = rt.call(fib, &[Value::int(10)])?;
//!     println!("fibonacci(10) = {}", result.as_int()?);
//!
//!     Ok(())
//! }
//! ```

mod error;
mod runtime;
mod value;
mod string;
mod list;
mod map;

pub use error::{Error, Result};
pub use runtime::Runtime;
pub use value::{Value, ValueType};
pub use string::CandleString;
pub use list::CandleList;
pub use map::CandleMap;

/// Candle 版本
pub const VERSION: &str = "1.0.0";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_version() {
        assert_eq!(VERSION, "1.0.0");
    }
}
