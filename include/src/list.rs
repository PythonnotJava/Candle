use crate::{Value, Result, Error};

/// Candle List 包装
///
/// 提供对 Candle 列表的 Rust 友好访问接口。
pub struct CandleList {
    value: Value,
}

impl CandleList {
    /// 从 Value 创建（内部使用）
    pub(crate) fn from_value(value: Value) -> Self {
        CandleList { value }
    }

    /// 转换为 Value
    pub fn into_value(self) -> Value {
        self.value
    }

    /// 获取列表长度
    ///
    /// # 示例
    ///
    /// ```no_run
    /// # use candle::Runtime;
    /// let mut rt = Runtime::new();
    /// let list = rt.create_list::<i64>();
    /// let candle_list = list.as_list().unwrap();
    /// assert_eq!(candle_list.len(), 0);
    /// ```
    pub fn len(&self) -> usize {
        unsafe {
            candle_rt_list_length(self.value.as_raw()) as usize
        }
    }

    /// 检查是否为空列表
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 添加元素到列表末尾
    ///
    /// # 示例
    ///
    /// ```no_run
    /// # use candle::{Runtime, Value};
    /// let mut rt = Runtime::new();
    /// let list = rt.create_list::<i64>();
    /// let mut candle_list = list.as_list().unwrap();
    /// candle_list.add(Value::int(42));
    /// assert_eq!(candle_list.len(), 1);
    /// ```
    pub fn add(&mut self, element: Value) {
        unsafe {
            candle_rt_list_add(
                self.value.as_raw(),
                element.into_raw()
            );
        }
    }

    /// 获取指定索引的元素
    ///
    /// # 错误
    ///
    /// 索引越界时返回错误
    pub fn get(&self, index: usize) -> Result<Value> {
        if index >= self.len() {
            return Err(Error::IndexOutOfBounds {
                index: index as i64,
                length: self.len(),
            });
        }

        unsafe {
            let result = candle_rt_list_get(
                self.value.as_raw(),
                index as i64
            );
            Ok(Value::from_raw(result))
        }
    }

    /// 设置指定索引的元素
    ///
    /// # 错误
    ///
    /// 索引越界时返回错误
    pub fn set(&mut self, index: usize, element: Value) -> Result<()> {
        if index >= self.len() {
            return Err(Error::IndexOutOfBounds {
                index: index as i64,
                length: self.len(),
            });
        }

        unsafe {
            candle_rt_list_set(
                self.value.as_raw(),
                index as i64,
                element.into_raw()
            );
        }
        Ok(())
    }

    /// 检查列表是否包含指定元素
    pub fn contains(&self, element: &Value) -> bool {
        unsafe {
            candle_rt_list_contains(
                self.value.as_raw(),
                element.as_raw()
            )
        }
    }

    /// 移除首个匹配的元素
    ///
    /// # 返回
    ///
    /// 如果找到并移除了元素返回 true，否则返回 false
    pub fn remove(&mut self, element: &Value) -> bool {
        unsafe {
            candle_rt_list_remove(
                self.value.as_raw(),
                element.as_raw()
            )
        }
    }

    /// 转换为 Vec<Value>
    ///
    /// # 示例
    ///
    /// ```no_run
    /// # use candle::{Runtime, Value};
    /// let mut rt = Runtime::new();
    /// let list = rt.create_list::<i64>();
    /// let mut candle_list = list.as_list().unwrap();
    /// candle_list.add(Value::int(1));
    /// candle_list.add(Value::int(2));
    /// let vec = candle_list.to_vec();
    /// assert_eq!(vec.len(), 2);
    /// ```
    pub fn to_vec(&self) -> Vec<Value> {
        let len = self.len();
        let mut result = Vec::with_capacity(len);
        for i in 0..len {
            if let Ok(val) = self.get(i) {
                result.push(val);
            }
        }
        result
    }

    /// 创建迭代器
    pub fn iter(&self) -> CandleListIter {
        CandleListIter {
            list: self,
            index: 0,
        }
    }
}

/// Candle List 迭代器
pub struct CandleListIter<'a> {
    list: &'a CandleList,
    index: usize,
}

impl<'a> Iterator for CandleListIter<'a> {
    type Item = Value;

    fn next(&mut self) -> Option<Self::Item> {
        if self.index < self.list.len() {
            let val = self.list.get(self.index).ok()?;
            self.index += 1;
            Some(val)
        } else {
            None
        }
    }
}

impl std::fmt::Debug for CandleList {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CandleList(len={})", self.len())
    }
}

// 外部函数声明
extern "C" {
    fn candle_rt_list_length(ptr: i64) -> i64;
    fn candle_rt_list_add(ptr: i64, element: i64);
    fn candle_rt_list_get(ptr: i64, index: i64) -> i64;
    fn candle_rt_list_set(ptr: i64, index: i64, element: i64);
    fn candle_rt_list_contains(ptr: i64, element: i64) -> bool;
    fn candle_rt_list_remove(ptr: i64, element: i64) -> bool;
}
