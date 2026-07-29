# Panum 自举实现 - CIR 指令清单

## 设计哲学

**最小原语集**：只添加 15 个 CIR 指令，其余 90% 功能用纯 Candle 实现。

## 需要添加到 `crates/candle-cir/src/lib.rs` 的指令

### 1. 内存管理（2 个指令）

```rust
/// 分配多维数组内存
ArrayAllocate {
    result: ValueId,
    type_id: u32,              // Array<T> 类型 ID
    shape: Vec<ValueId>,       // 动态形状（List<int>）
    dtype: u8,                 // 0=int, 1=float, 2=double, 3=bool, 4=complex
},

/// 从缓冲区创建数组（零拷贝）
ArrayFromBuffer {
    result: ValueId,
    type_id: u32,
    data: ValueId,             // List<T>
    shape: ValueId,            // List<int>
},
```

### 2. 元素访问（2 个指令）

```rust
/// 获取元素（扁平索引）
ArrayGetFlat {
    result: ValueId,
    array: ValueId,
    index: ValueId,            // int
},

/// 设置元素（扁平索引）
ArraySetFlat {
    array: ValueId,
    index: ValueId,
    value: ValueId,
},
```

### 3. 并行元素级运算（4 个指令，SIMD 优化）

```rust
/// 并行加法（SIMD AVX2/AVX-512）
ArrayAdd {
    result: ValueId,
    left: ValueId,
    right: ValueId,
},

/// 并行减法
ArraySub {
    result: ValueId,
    left: ValueId,
    right: ValueId,
},

/// 并行乘法
ArrayMul {
    result: ValueId,
    left: ValueId,
    right: ValueId,
},

/// 并行除法
ArrayDiv {
    result: ValueId,
    left: ValueId,
    right: ValueId,
},
```

### 4. 并行规约（3 个指令）

```rust
/// 并行求和（Rayon parallel reduce）
ArraySum {
    result: ValueId,
    array: ValueId,
},

/// 并行求最大值
ArrayMax {
    result: ValueId,
    array: ValueId,
},

/// 并行求最小值
ArrayMin {
    result: ValueId,
    array: ValueId,
},
```

### 5. 线性代数（1 个指令，调用 BLAS）

```rust
/// 矩阵乘法（OpenBLAS GEMM）
ArrayMatmul {
    result: ValueId,
    left: ValueId,             // m x k
    right: ValueId,            // k x n
},
```

### 6. 高阶函数（2 个指令）

```rust
/// 并行 map（Rayon par_iter）
ArrayParallelMap {
    result: ValueId,
    array: ValueId,
    function: String,          // Lambda 函数名
    result_type: CirType,
},

/// 并行 reduce
ArrayParallelReduce {
    result: ValueId,
    array: ValueId,
    function: String,          // 二元函数名
    initial: ValueId,
},
```

### 7. 视图操作（1 个指令）

```rust
/// 创建零拷贝视图
ArrayView {
    result: ValueId,
    array: ValueId,
    new_shape: ValueId,        // List<int>
    strides: ValueId,          // List<int>
    offset: ValueId,           // int
},
```

---

## 总计：15 个 CIR 指令

| 类别 | 指令数 | 说明 |
|------|--------|------|
| 内存管理 | 2 | ArrayAllocate, ArrayFromBuffer |
| 元素访问 | 2 | ArrayGetFlat, ArraySetFlat |
| 元素级运算 | 4 | ArrayAdd, ArraySub, ArrayMul, ArrayDiv |
| 规约运算 | 3 | ArraySum, ArrayMax, ArrayMin |
| 线性代数 | 1 | ArrayMatmul (BLAS) |
| 高阶函数 | 2 | ArrayParallelMap, ArrayParallelReduce |
| 视图操作 | 1 | ArrayView |
| **总计** | **15** | **最小原语集** |

---

## 实现优先级

### Phase 1：核心原语（7 个，最优先）
1. `ArrayAllocate` - 分配内存
2. `ArrayFromBuffer` - 从列表创建
3. `ArrayGetFlat` - 读元素
4. `ArraySetFlat` - 写元素
5. `ArrayAdd` - 加法
6. `ArraySum` - 求和
7. `ArrayParallelMap` - 高阶函数

**有了这 7 个，就能运行基本示例！**

### Phase 2：完整运算（+5 个）
8. `ArraySub` - 减法
9. `ArrayMul` - 乘法
10. `ArrayDiv` - 除法
11. `ArrayMax` - 最大值
12. `ArrayMin` - 最小值

**有了这 12 个，统计分析就能完全工作！**

### Phase 3：高级功能（+3 个）
13. `ArrayMatmul` - 矩阵乘法
14. `ArrayParallelReduce` - 规约
15. `ArrayView` - 零拷贝视图

**全部 15 个，panum 完全可用！**

---

## Rust Runtime 实现示例

### 位置：`crates/candle-runtime/src/parts/part_020_array.rs`

```rust
use ndarray::{Array, ArrayD, IxDyn};
use rayon::prelude::*;

/// 分配数组
#[no_mangle]
pub extern "C" fn candle_array_allocate(
    shape_ptr: *const i64,
    shape_len: usize,
    dtype: u8
) -> *mut GcObject {
    let shape: Vec<usize> = unsafe {
        std::slice::from_raw_parts(shape_ptr, shape_len)
            .iter()
            .map(|&x| x as usize)
            .collect()
    };
    
    let arr = ArrayD::<f64>::zeros(IxDyn(&shape));
    
    // 包装为 GcObject
    gc_allocate_array(arr)
}

/// 并行加法（SIMD 优化）
#[no_mangle]
pub extern "C" fn candle_array_add(
    left: *mut GcObject,
    right: *mut GcObject
) -> *mut GcObject {
    let left_arr = unsafe { extract_array(left) };
    let right_arr = unsafe { extract_array(right) };
    
    // 使用 ndarray 的并行加法（自动 SIMD）
    let result = &left_arr + &right_arr;
    
    gc_allocate_array(result)
}

/// 并行求和（Rayon）
#[no_mangle]
pub extern "C" fn candle_array_sum(
    array: *mut GcObject
) -> f64 {
    let arr = unsafe { extract_array(array) };
    
    // 并行求和
    arr.as_slice()
        .unwrap()
        .par_iter()
        .sum()
}

/// 并行 map
#[no_mangle]
pub extern "C" fn candle_array_parallel_map(
    array: *mut GcObject,
    func: extern "C" fn(f64) -> f64
) -> *mut GcObject {
    let arr = unsafe { extract_array(array) };
    
    // 并行 map
    let result: Vec<f64> = arr.as_slice()
        .unwrap()
        .par_iter()
        .map(|&x| func(x))
        .collect();
    
    let result_arr = ArrayD::from_shape_vec(
        arr.raw_dim(),
        result
    ).unwrap();
    
    gc_allocate_array(result_arr)
}
```

---

## 性能预期

| 操作 | 数据规模 | 性能 |
|------|----------|------|
| 元素级加法 | 1M 元素 | ~1ms (SIMD) |
| 并行求和 | 1M 元素 | ~0.5ms (Rayon) |
| 矩阵乘法 | 1000x1000 | ~3ms (OpenBLAS) |
| Parallel map | 1M 元素 | ~2ms (Rayon) |

**关键优化**：
- SIMD (AVX2/AVX-512) 用于元素级运算
- Rayon 线程池用于并行规约
- OpenBLAS 用于矩阵乘法
- 零拷贝视图避免内存分配

---

## 编译器集成

### 1. 语义分析 (`candle-semantic`)

识别 `Array<T>` 类型：

```rust
// 在类型检查时
if class_name == "Array" {
    return Type::Array {
        element_type: Box::new(element_ty),
        ndim: None,  // 动态维度
    };
}
```

### 2. CIR 生成 (`candle-cir/src/lower.rs`)

识别 `@builtin` 方法：

```rust
match (receiver_type, method_name) {
    (Type::Array { .. }, "_raw_add") => {
        emit(Instruction::ArrayAdd {
            result: result_id,
            left: receiver_value,
            right: args[0],
        });
    }
    (Type::Array { .. }, "_raw_sum") => {
        emit(Instruction::ArraySum {
            result: result_id,
            array: receiver_value,
        });
    }
    // ... 其他原语
}
```

### 3. LLVM 代码生成 (`candle-codegen-llvm`)

生成 runtime 调用：

```rust
Instruction::ArrayAdd { result, left, right } => {
    let func = self.get_runtime_func("candle_array_add");
    let call = self.builder.build_call(
        func,
        &[left_val, right_val],
        "array_add"
    );
    self.values[result] = call.try_as_basic_value().left().unwrap();
}
```

---

## 自举成果对比

### 传统方式（全部 Rust）
- ❌ 600 个方法都用 Rust 实现
- ❌ 需要 600 个 CIR 指令
- ❌ Candle 只是接口层

### 自举方式（Candle + 最小 Rust）
- ✅ 只有 15 个 Rust 原语
- ✅ 只需 15 个 CIR 指令
- ✅ 90% 功能用 Candle 实现
- ✅ 展示语言表达能力
- ✅ 代码可读性强

---

## 示例：自举 vs 传统

### 传统方式
```candle
// 标准差 - 需要 @builtin
@builtin
float std() { ellipsis; }  // 调用 Rust
```

### 自举方式
```candle
// 标准差 - 纯 Candle 实现！
float std({int ddof = 0}) {
    T avg = this.mean();
    Array<T> centered = this.add(-avg);
    Array<T> squared = centered.mul(centered);
    return squared.sum().sqrt() / (this.size - ddof);
}
```

**这才是真正的自举！** 🎉
