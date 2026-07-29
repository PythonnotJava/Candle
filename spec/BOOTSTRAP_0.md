# Candle Bootstrap 0 规范

状态：冻结基线

## 1. 目标

Bootstrap 0 用现有 Rust `candlec`（Stage 0）编译并运行一个以 Candle 编写的 Lexer，以验证 Candle 已能承载真实编译器工作负载。

Bootstrap 0 **不要求**一次性重写 Parser、Semantic、CIR 或 LLVM 后端。首个交付物固定为：

```text
Candle source text -> Candle Lexer -> stable token/diagnostic dump
```

## 2. Stage 定义

| Stage | 定义 |
|---|---|
| Stage 0 | 当前 Rust 实现的 `candlec` |
| Stage 1 | 由 Stage 0 编译的 Candle 编译器组件；首个组件为 Candle Lexer |
| Stage 2 | 未来由完整 Stage 1 Candle 编译器编译出的自身副本 |
| Stage 3 | Stage 2 再次编译自身所得副本，用于稳定性与可重现性验证 |

Bootstrap 0 只覆盖 Stage 0 -> Candle Lexer Stage 1。

## 3. 允许使用的 Candle 子集

Candle Lexer 可以依赖以下已经通过解释器/LLVM 差分测试的能力：

- `int`、`double`、`bool`、`char`、`String`、`void`、`null`
- 显式类型变量、`alias`、`final`
- 普通函数、实例方法、构造函数
- `class`、字段、`this`
- `if/else`、`when`、经典 `for`、`break`、`return`
- `List<T>` 及其 `length`、索引和 `add`
- `String.length`、`codePointAt`、`substring`、`startsWith`
- 整数算术、比较、逻辑和赋值
- `File.read()`，仅用于最终命令行驱动
- `print`，仅用于稳定 dump 输出

## 4. Bootstrap 0 禁止依赖

首版 Lexer 不得依赖下列高级能力，以降低自举环路复杂度：

- `async/await`、Future、Stream
- `parallel/section/signal/delay`
- HTTP
- `reflect`
- 操作符重载
- Lambda、闭包和局部函数
- 异常作为正常控制流
- 可空安全链
- Map/Set（关键字查找先用普通函数）
- 平台 FFI

这些能力不是永久禁止，只是不进入 Bootstrap 0 的最小可信基线。

## 5. 输入与输出

### 5.1 输入

Lexer 核心 API 接收完整 `String source`，不直接执行文件 I/O：

```candle
LexResult lex(String source);
```

命令行驱动可通过 `File(path).read()` 获取源码。

### 5.2 稳定 Token dump

每个 Token 输出一行：

```text
T|<kind-id>|<start>|<end>
```

每个诊断输出一行：

```text
D|<code>|<start>|<end>|<message>
```

约束：

- `kind-id` 使用协议中冻结的整数编号。
- `start/end` 使用 UTF-8 字节偏移，与 Rust Lexer 的 `Span` 一致。
- `end` 为半开区间终点。
- Token 按源码顺序输出；最后必须有 EOF。
- Diagnostic 按发现顺序输出。
- 稳定协议禁止使用调试对象字符串。

Bootstrap Lexer MVP 首先处理 ASCII；完整 Lexer 阶段再保证 Unicode 字符到 UTF-8 字节偏移的精确换算。

## 6. 语义边界

- 普通空白和普通注释不产生 Token。
- `///` 文档注释产生 `DocComment`。
- 关键字区分大小写；`Function` 是关键字，`function` 是标识符。
- 无法识别的字符产生 `Error` Token 和诊断，然后至少前进一个 Unicode 标量值。
- Lexer 必须在错误后继续扫描，最终仍输出 EOF。

## 7. MVP 范围

首个最小垂直切片必须支持：

- ASCII 标识符及全部 43 个当前关键字
- 十进制整数和带小数部分的浮点数
- 空白、`//` 与 `///` 文档行注释
- 括号、花括号、方括号、逗号、点、冒号、分号、`@`、`?`
- 算术、比较、逻辑、位运算及赋值类操作符
- EOF 和非法字符诊断

字符串、字符、raw/formatted string、Unicode 与完整错误细节属于下一阶段。

## 8. 构建方式

Stage 0 负责构建：

```powershell
candlec build bootstrap/lexer/main.candle --debug -o build/bootstrap/candle-lexer.exe
```

解释器参考运行：

```powershell
candlec run bootstrap/lexer/main.candle --backend interpreter
```

## 9. 验收门槛

Bootstrap Lexer MVP 完成条件：

1. Stage 0 能编译 Candle Lexer。
2. Native 与 Interpreter 对内联样例输出一致。
3. Rust Lexer 与 Candle Lexer 对 MVP 输入的 `kind/start/end` 一致。
4. 非法输入可恢复并输出 EOF。
5. 无需修改 Runtime 为该 Lexer 增加专用 ABI。

完整 Lexer 进入 Parser 自举前还必须满足：

1. `grammar_template/**/*.candle` 当前 45/45 Token 流一致。
2. `examples/**/*.candle` 无未审查差异。
3. Native、Interpreter 和 GC stress 结果一致。
4. 记录性能、内存和遇到的语言缺口。

## 10. 非目标

Bootstrap 0 不承诺：

- 编译器完全由 Candle 编写
- Stage 1 自己编译自己
- 输出 LLVM IR
- 增量编译或包管理
- 与 Rust Lexer 二进制布局一致

这些属于后续 Parser、Semantic、CIR 和 Stage 2/3 自举阶段。
