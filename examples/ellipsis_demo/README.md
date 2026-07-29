# Ellipsis Rust ABI demo

这个示例演示 Candle 如何通过 `ellipsis` 声明调用 Rust `staticlib` 中的函数。

## 目录结构

```text
ellipsis_demo/
├─ ellipsis_demo.candle              # Candle external declarations 与调用
├─ build.ps1                # 构建 Rust staticlib 和 Candle 可执行文件
├─ test.ps1                 # 正向与负向端到端测试
└─ rust_lib/
   ├─ Cargo.toml            # crate-type = staticlib
   └─ src/lib.rs            # extern "Rust" 实现
```

## Rust 端

```rust
#[unsafe(no_mangle)]
pub extern "Rust" fn rust_add(left: i64, right: i64) -> i64 {
    left + right
}
```

这里没有 `extern "C"`、C 头文件或 C wrapper。`no_mangle` 提供稳定链接符号，调用约定是 Rust ABI。

## Candle 端

```candle
ellipsis int rust_add(int left, int right);

int main() {
    return rust_add(20, 22);
}
```

本示例覆盖以下映射：

| Candle | Rust |
|---|---|
| `int` | `i64` |
| `double` | `f64` |
| `bool` | `bool` |
| `char` | `u32` |
| `void` | `()` |

托管 `String`、对象、集合、异步函数和泛型目前会被 Semantic 明确拒绝，防止直接依赖不稳定的 Rust 对象布局。

## 构建

```powershell
powershell -ExecutionPolicy Bypass -File examples/ellipsis_demo/build.ps1
```

等价的手动链接命令：

```powershell
cargo build --manifest-path examples/ellipsis_demo/rust_lib/Cargo.toml

target/debug/candlec build examples/ellipsis_demo/ellipsis_demo.candle `
  --rust-lib examples/ellipsis_demo/rust_lib/target/debug/ellipsis_demo_rust.lib `
  -o examples/ellipsis_demo/ellipsis_demo.exe
```

Linux/macOS 上 Rust staticlib 文件名为 `libellipsis_demo_rust.a`。

## 测试

```powershell
powershell -ExecutionPolicy Bypass -File examples/ellipsis_demo/test.ps1
```

测试会验证：

1. Rust 函数自身单测通过；
2. Rust 源码没有 `extern "C"`；
3. Candle 通过 `--rust-lib` 成功链接并调用；
4. stdout 为 `42 / 25 / true / B`；
5. Rust `void` 函数在 stderr 输出 `rust_record:42`；
6. Interpreter 明确拒绝 Native-only external function；
7. 不提供 Rust staticlib 时 Native 链接失败，而不是静默生成错误程序。

## ABI 边界

Ellipsis 用户扩展已经只使用 Rust ABI。Candle 编译器内部 Runtime calls 目前仍使用内部 C calling convention；它们不是用户 FFI API。详见 `spec/FFI_ELLIPSIS.md`。
