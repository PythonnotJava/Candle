# Candle FFI：`ellipsis` Rust ABI

`ellipsis` 顶层函数声明表示：函数签名由 Candle 检查，函数实现由用户链接的 Rust `staticlib` 提供。

## 1. 设计边界

用户扩展只使用 Rust ABI：

```rust
#[unsafe(no_mangle)]
pub extern "Rust" fn rust_add(left: i64, right: i64) -> i64 {
    left + right
}
```

不需要也不允许为 Ellipsis 扩展编写：

- `extern "C"` 函数；
- C 头文件；
- C 源文件；
- 面向用户的 C ABI wrapper。

`#[unsafe(no_mangle)]` 只负责提供稳定的链接符号名；函数调用约定仍是 Rust ABI。

Rust ABI 不承诺跨 Rust 版本稳定。扩展库应使用与 Candle Runtime 和 `candlec` 相同的 Rust toolchain 构建。

## 2. Candle 声明

```candle
ellipsis int rust_add(int left, int right);
ellipsis double rust_square(double value);
ellipsis bool rust_is_even(int value);
ellipsis char rust_next_char(char value);
ellipsis void rust_record(int value);
```

编译流程：

1. Parser 将声明标记为 external function；
2. Semantic 检查 Rust ABI 安全签名；
3. CIR 记录 external signature，不生成函数体；
4. LLVM 生成 `declare` 和普通直接调用；
5. Toolchain 通过 `--rust-lib` 链接 Rust `staticlib`。

## 3. 构建

```powershell
target/debug/candlec build app.candle `
  --rust-lib path/to/rust_extension.lib `
  -o app.exe
```

`--rust-lib` 可以重复指定。Linux/macOS 使用 Rust `staticlib` 生成的 `.a` 文件。

## 4. 第一版类型映射

| Candle | LLVM | Rust |
|---|---|---|
| `int` | `i64` | `i64` |
| `double` | `double` | `f64` |
| `bool` | `i1` | `bool` |
| `char` | `i32` | `u32`（Unicode scalar） |
| `void` | `void` | `()` |

第一版主动拒绝：

- `String`、对象、集合、函数值；
- async、sync*/async* external function；
- 泛型 external function；
- named、required、default parameters。

Rust 的 `String`、`Vec<T>` 和任意 Rust 对象布局都不稳定，不能直接伪装成 Candle 托管对象。后续如需这些类型，应提供 Rust SDK handle/wrapper，而不是退回 C ABI。

## 5. `ellipsis;` 语句与 external declaration

二者语义不同：

```candle
// Rust ABI external declaration：没有 Candle 函数体。
ellipsis int rust_add(int left, int right);

int pending() {
    // 运行时未实现占位语句：执行时抛出 UnimplementedError。
    ellipsis;
    return 0;
}
```

## 6. Interpreter

Rust `staticlib` 只参与 Native 链接。Interpreter 调用 external function 时明确报错：

```text
ellipsis Rust ABI function `<name>` is available only in the native backend
```

## 7. 与内部 Runtime ABI 的关系

“Ellipsis FFI 只使用 Rust ABI”已经实现。

编译器生成代码调用 Candle Runtime 时，目前仍存在内部 `extern "C"` ABI，例如 GC、String、Future、Stream 和 IO runtime calls。它们是编译器内部 ABI，不是开放给用户的 Ellipsis FFI。

如果目标是连内部 Runtime ABI 也全部迁移为 Rust ABI，需要单独迁移所有 LLVM Runtime declarations、Rust Runtime exports 和平台链接逻辑；这不是当前 Ellipsis 用户扩展所必需的。

## 8. 完整示例

参见：

```text
examples/ellipsis_demo/
```

运行：

```powershell
powershell -ExecutionPolicy Bypass -File examples/ellipsis_demo/test.ps1
```

示例覆盖 `int`、`double`、`bool`、`char`、`void`，并验证 Rust staticlib 的真实链接和调用。
