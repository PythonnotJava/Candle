use std::fmt;
use crate::ValueType;

/// Candle 错误类型
#[derive(Debug)]
pub enum Error {
    /// 编译错误
    CompileError(String),

    /// 运行时异常
    Exception(crate::Value),

    /// 类型错误
    TypeError {
        expected: &'static str,
        actual: ValueType,
    },

    /// 索引越界
    IndexOutOfBounds {
        index: i64,
        length: usize,
    },

    /// 键不存在
    KeyNotFound,

    /// 空值错误
    NullValue,

    /// 其他错误
    Other(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::CompileError(msg) => write!(f, "编译错误: {}", msg),
            Error::Exception(val) => write!(f, "运行时异常: {:?}", val),
            Error::TypeError { expected, actual } => {
                write!(f, "类型错误: 期望 {}, 实际 {:?}", expected, actual)
            }
            Error::IndexOutOfBounds { index, length } => {
                write!(f, "索引越界: {} (长度: {})", index, length)
            }
            Error::KeyNotFound => write!(f, "键不存在"),
            Error::NullValue => write!(f, "空值"),
            Error::Other(msg) => write!(f, "{}", msg),
        }
    }
}

impl std::error::Error for Error {}

/// Result 类型别名
pub type Result<T> = std::result::Result<T, Error>;
