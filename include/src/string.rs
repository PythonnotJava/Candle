use crate::{Value, Result};
use std::fmt;

/// Candle String 包装
///
/// 提供对 Candle 字符串的 Rust 友好访问接口。
pub struct CandleString {
    value: Value,
}

impl CandleString {
    /// 从 Value 创建（内部使用）
    pub(crate) fn from_value(value: Value) -> Self {
        CandleString { value }
    }

    /// 转换为 Value
    pub fn into_value(self) -> Value {
        self.value
    }

    /// 获取字符串长度（Unicode 标量值数量）
    ///
    /// # 示例
    ///
    /// ```no_run
    /// # use candle::Value;
    /// let s = Value::string("Hello");
    /// let candle_str = s.as_string().unwrap();
    /// assert_eq!(candle_str.len(), 5);
    /// ```
    pub fn len(&self) -> usize {
        unsafe {
            candle_rt_string_length(self.value.as_raw()) as usize
        }
    }

    /// 检查是否为空字符串
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 转换为 Rust String
    ///
    /// # 示例
    ///
    /// ```no_run
    /// # use candle::Value;
    /// let s = Value::string("Hello, Candle!");
    /// let candle_str = s.as_string().unwrap();
    /// assert_eq!(candle_str.to_string(), "Hello, Candle!");
    /// ```
    pub fn to_string(&self) -> String {
        unsafe {
            // 获取 UTF-8 字节指针和长度
            let len = self.len();
            if len == 0 {
                return String::new();
            }

            // 注意：这里假设运行时提供了获取 UTF-8 字节的接口
            // 实际实现可能需要调整
            let mut buffer = vec![0u8; len];
            candle_rt_string_to_utf8(
                self.value.as_raw(),
                buffer.as_mut_ptr() as *mut i8,
                len
            );

            String::from_utf8_lossy(&buffer).to_string()
        }
    }

    /// 获取子字符串
    ///
    /// # 参数
    ///
    /// * `start` - 起始位置（包含）
    /// * `end` - 结束位置（不包含）
    ///
    /// # 示例
    ///
    /// ```no_run
    /// # use candle::Value;
    /// let s = Value::string("Hello, World!");
    /// let candle_str = s.as_string().unwrap();
    /// let sub = candle_str.substring(0, 5).unwrap();
    /// assert_eq!(sub.to_string(), "Hello");
    /// ```
    pub fn substring(&self, start: usize, end: usize) -> Result<CandleString> {
        unsafe {
            let result = candle_rt_string_substring(
                self.value.as_raw(),
                start as i64,
                end as i64
            );
            Ok(CandleString::from_value(Value::from_raw(result)))
        }
    }

    /// 检查是否包含子串
    pub fn contains(&self, needle: &str) -> bool {
        unsafe {
            let needle_val = Value::string(needle);
            candle_rt_string_contains(
                self.value.as_raw(),
                needle_val.as_raw()
            )
        }
    }

    /// 检查是否以指定前缀开头
    pub fn starts_with(&self, prefix: &str) -> bool {
        unsafe {
            let prefix_val = Value::string(prefix);
            candle_rt_string_starts_with(
                self.value.as_raw(),
                prefix_val.as_raw()
            )
        }
    }

    /// 检查是否以指定后缀结尾
    pub fn ends_with(&self, suffix: &str) -> bool {
        unsafe {
            let suffix_val = Value::string(suffix);
            candle_rt_string_ends_with(
                self.value.as_raw(),
                suffix_val.as_raw()
            )
        }
    }

    /// 获取指定索引处的字符
    pub fn char_at(&self, index: usize) -> Result<char> {
        unsafe {
            let code = candle_rt_string_code_point_at(
                self.value.as_raw(),
                index as i64
            );
            if code < 0 {
                return Err(crate::Error::IndexOutOfBounds {
                    index: index as i64,
                    length: self.len(),
                });
            }
            Ok(char::from_u32(code as u32).unwrap_or('\0'))
        }
    }
}

impl fmt::Display for CandleString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.to_string())
    }
}

impl fmt::Debug for CandleString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CandleString({:?})", self.to_string())
    }
}

// 外部函数声明
extern "C" {
    fn candle_rt_string_length(ptr: i64) -> i64;
    fn candle_rt_string_to_utf8(ptr: i64, buf: *mut i8, len: usize);
    fn candle_rt_string_substring(ptr: i64, start: i64, end: i64) -> i64;
    fn candle_rt_string_contains(ptr: i64, needle: i64) -> bool;
    fn candle_rt_string_starts_with(ptr: i64, prefix: i64) -> bool;
    fn candle_rt_string_ends_with(ptr: i64, suffix: i64) -> bool;
    fn candle_rt_string_code_point_at(ptr: i64, index: i64) -> i64;
}
