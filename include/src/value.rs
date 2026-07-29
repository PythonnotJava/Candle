use crate::{CandleString, CandleList, CandleMap, Error, Result};
use std::fmt;

/// Candle 值类型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueType {
    /// 空值
    Null,
    /// 布尔值
    Bool,
    /// 整数
    Int,
    /// 浮点数
    Float,
    /// 字符
    Char,
    /// 字符串
    String,
    /// 列表
    List,
    /// 映射
    Map,
    /// 集合
    Set,
    /// 对象
    Object,
    /// 函数
    Function,
}

/// Candle 值
///
/// 表示 Candle 运行时中的任意值。
/// 使用引用计数和 GC 进行内存管理。
pub struct Value {
    raw: i64,
}

impl Value {
    /// 从原始指针创建值（内部使用）
    pub(crate) fn from_raw(raw: i64) -> Self {
        if raw != 0 {
            unsafe {
                candle_rt_gc_add_root(raw);
            }
        }
        Value { raw }
    }

    /// 获取原始指针（内部使用）
    pub(crate) fn as_raw(&self) -> i64 {
        self.raw
    }

    /// 转换为原始指针并消费 self（内部使用）
    pub(crate) fn into_raw(self) -> i64 {
        let raw = self.raw;
        std::mem::forget(self);
        raw
    }

    /// 创建 null 值
    ///
    /// # 示例
    ///
    /// ```no_run
    /// use candle::Value;
    /// let val = Value::null();
    /// assert!(val.is_null());
    /// ```
    pub fn null() -> Self {
        Value::from_raw(0)
    }

    /// 创建布尔值
    ///
    /// # 示例
    ///
    /// ```no_run
    /// use candle::Value;
    /// let val = Value::bool(true);
    /// ```
    pub fn bool(b: bool) -> Self {
        Value::from_raw(b as i64)
    }

    /// 创建整数值
    ///
    /// # 示例
    ///
    /// ```no_run
    /// use candle::Value;
    /// let val = Value::int(42);
    /// ```
    pub fn int(i: i64) -> Self {
        Value::from_raw(i)
    }

    /// 创建字符串值
    ///
    /// # 示例
    ///
    /// ```no_run
    /// use candle::Value;
    /// let val = Value::string("Hello");
    /// ```
    pub fn string(s: &str) -> Self {
        unsafe {
            let ptr = candle_rt_string_from_utf8(
                s.as_ptr() as *const i8,
                s.len()
            );
            Value::from_raw(ptr)
        }
    }

    /// 获取值的类型
    ///
    /// # 示例
    ///
    /// ```no_run
    /// use candle::{Value, ValueType};
    /// let val = Value::int(42);
    /// assert_eq!(val.value_type(), ValueType::Int);
    /// ```
    pub fn value_type(&self) -> ValueType {
        unsafe {
            let type_id = candle_rt_value_type(self.raw);
            match type_id {
                0 => ValueType::Null,
                1 => ValueType::Bool,
                2 => ValueType::Int,
                3 => ValueType::Float,
                4 => ValueType::Char,
                5 => ValueType::String,
                6 => ValueType::List,
                7 => ValueType::Map,
                8 => ValueType::Set,
                9 => ValueType::Object,
                10 => ValueType::Function,
                _ => ValueType::Null,
            }
        }
    }

    /// 检查是否为 null
    pub fn is_null(&self) -> bool {
        self.raw == 0
    }

    /// 检查是否为布尔值
    pub fn is_bool(&self) -> bool {
        matches!(self.value_type(), ValueType::Bool)
    }

    /// 检查是否为整数
    pub fn is_int(&self) -> bool {
        matches!(self.value_type(), ValueType::Int)
    }

    /// 检查是否为字符串
    pub fn is_string(&self) -> bool {
        matches!(self.value_type(), ValueType::String)
    }

    /// 检查是否为列表
    pub fn is_list(&self) -> bool {
        matches!(self.value_type(), ValueType::List)
    }

    /// 检查是否为映射
    pub fn is_map(&self) -> bool {
        matches!(self.value_type(), ValueType::Map)
    }

    /// 转换为布尔值
    ///
    /// # 错误
    ///
    /// 如果值不是布尔类型，返回类型错误
    pub fn as_bool(&self) -> Result<bool> {
        match self.value_type() {
            ValueType::Bool => Ok(self.raw != 0),
            ty => Err(Error::TypeError {
                expected: "bool",
                actual: ty,
            }),
        }
    }

    /// 转换为整数
    ///
    /// # 错误
    ///
    /// 如果值不是整数类型，返回类型错误
    pub fn as_int(&self) -> Result<i64> {
        match self.value_type() {
            ValueType::Int => Ok(self.raw),
            ty => Err(Error::TypeError {
                expected: "int",
                actual: ty,
            }),
        }
    }

    /// 转换为字符串
    ///
    /// # 错误
    ///
    /// 如果值不是字符串类型，返回类型错误
    pub fn as_string(&self) -> Result<CandleString> {
        match self.value_type() {
            ValueType::String => Ok(CandleString::from_value(self.clone())),
            ty => Err(Error::TypeError {
                expected: "String",
                actual: ty,
            }),
        }
    }

    /// 转换为列表
    ///
    /// # 错误
    ///
    /// 如果值不是列表类型，返回类型错误
    pub fn as_list(&self) -> Result<CandleList> {
        match self.value_type() {
            ValueType::List => Ok(CandleList::from_value(self.clone())),
            ty => Err(Error::TypeError {
                expected: "List",
                actual: ty,
            }),
        }
    }

    /// 转换为映射
    ///
    /// # 错误
    ///
    /// 如果值不是映射类型，返回类型错误
    pub fn as_map(&self) -> Result<CandleMap> {
        match self.value_type() {
            ValueType::Map => Ok(CandleMap::from_value(self.clone())),
            ty => Err(Error::TypeError {
                expected: "Map",
                actual: ty,
            }),
        }
    }
}

impl Clone for Value {
    fn clone(&self) -> Self {
        Value::from_raw(self.raw)
    }
}

impl Drop for Value {
    fn drop(&mut self) {
        if self.raw != 0 {
            unsafe {
                candle_rt_gc_remove_root(self.raw);
            }
        }
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Value({:?}, ptr={})", self.value_type(), self.raw)
    }
}

// 外部函数声明
extern "C" {
    fn candle_rt_gc_add_root(ptr: i64);
    fn candle_rt_gc_remove_root(ptr: i64);
    fn candle_rt_string_from_utf8(ptr: *const i8, len: usize) -> i64;
    fn candle_rt_value_type(ptr: i64) -> i32;
}
