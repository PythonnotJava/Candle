use crate::{Value, Result, Error};

/// Candle Map 包装
///
/// 提供对 Candle 映射的 Rust 友好访问接口。
pub struct CandleMap {
    value: Value,
}

impl CandleMap {
    /// 从 Value 创建（内部使用）
    pub(crate) fn from_value(value: Value) -> Self {
        CandleMap { value }
    }

    /// 转换为 Value
    pub fn into_value(self) -> Value {
        self.value
    }

    /// 获取映射中键值对的数量
    ///
    /// # 示例
    ///
    /// ```no_run
    /// # use candle::Runtime;
    /// let mut rt = Runtime::new();
    /// let map = rt.create_map::<String, i64>();
    /// let candle_map = map.as_map().unwrap();
    /// assert_eq!(candle_map.len(), 0);
    /// ```
    pub fn len(&self) -> usize {
        unsafe {
            candle_rt_map_length(self.value.as_raw()) as usize
        }
    }

    /// 检查是否为空映射
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 获取指定键对应的值
    ///
    /// # 错误
    ///
    /// 键不存在时返回错误
    ///
    /// # 示例
    ///
    /// ```no_run
    /// # use candle::{Runtime, Value};
    /// let mut rt = Runtime::new();
    /// let map = rt.create_map::<String, i64>();
    /// let mut candle_map = map.as_map().unwrap();
    /// let key = Value::string("answer");
    /// let val = Value::int(42);
    /// candle_map.set(key.clone(), val);
    /// assert_eq!(candle_map.get(&key).unwrap().as_int().unwrap(), 42);
    /// ```
    pub fn get(&self, key: &Value) -> Result<Value> {
        unsafe {
            let result = candle_rt_map_get(
                self.value.as_raw(),
                key.as_raw()
            );
            if result == 0 {
                return Err(Error::KeyNotFound);
            }
            Ok(Value::from_raw(result))
        }
    }

    /// 设置键值对
    ///
    /// 如果键已存在，则替换旧值
    pub fn set(&mut self, key: Value, value: Value) {
        unsafe {
            candle_rt_map_set(
                self.value.as_raw(),
                key.into_raw(),
                value.into_raw()
            );
        }
    }

    /// 检查是否包含指定键
    pub fn contains_key(&self, key: &Value) -> bool {
        unsafe {
            candle_rt_map_contains_key(
                self.value.as_raw(),
                key.as_raw()
            )
        }
    }

    /// 移除指定键及其对应的值
    ///
    /// # 返回
    ///
    /// 如果找到并移除了键返回 true，否则返回 false
    pub fn remove(&mut self, key: &Value) -> bool {
        unsafe {
            candle_rt_map_remove(
                self.value.as_raw(),
                key.as_raw()
            )
        }
    }

    /// 获取所有键的列表
    pub fn keys(&self) -> Value {
        unsafe {
            let keys_ptr = candle_rt_map_keys(
                self.value.as_raw(),
                0 // type_id 占位
            );
            Value::from_raw(keys_ptr)
        }
    }

    /// 获取所有值的列表
    pub fn values(&self) -> Value {
        unsafe {
            let values_ptr = candle_rt_map_values(
                self.value.as_raw(),
                0 // type_id 占位
            );
            Value::from_raw(values_ptr)
        }
    }

    /// 使用字符串键获取值（便捷方法）
    pub fn get_str(&self, key: &str) -> Result<Value> {
        let key_val = Value::string(key);
        self.get(&key_val)
    }

    /// 使用字符串键设置值（便捷方法）
    pub fn set_str(&mut self, key: &str, value: Value) {
        let key_val = Value::string(key);
        self.set(key_val, value);
    }

    /// 检查是否包含字符串键（便捷方法）
    pub fn contains_str(&self, key: &str) -> bool {
        let key_val = Value::string(key);
        self.contains_key(&key_val)
    }

    /// 移除字符串键（便捷方法）
    pub fn remove_str(&mut self, key: &str) -> bool {
        let key_val = Value::string(key);
        self.remove(&key_val)
    }
}

impl std::fmt::Debug for CandleMap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CandleMap(len={})", self.len())
    }
}

// 外部函数声明
extern "C" {
    fn candle_rt_map_length(ptr: i64) -> i64;
    fn candle_rt_map_get(ptr: i64, key: i64) -> i64;
    fn candle_rt_map_set(ptr: i64, key: i64, value: i64);
    fn candle_rt_map_contains_key(ptr: i64, key: i64) -> bool;
    fn candle_rt_map_remove(ptr: i64, key: i64) -> bool;
    fn candle_rt_map_keys(ptr: i64, type_id: u32) -> i64;
    fn candle_rt_map_values(ptr: i64, type_id: u32) -> i64;
}
