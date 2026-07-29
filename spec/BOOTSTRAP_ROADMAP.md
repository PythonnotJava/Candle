# Candle Bootstrap 路线图

状态：Lexer 与 Parser / AST 阶段已通过，准备进入 Semantic / CIR 阶段

## 目标

以当前 Rust 实现的 `candlec` 作为 Stage 0，逐步验证 Candle 能否承载自身编译器实现。

```text
Rust candlec (Stage 0)
    -> 编译 Candle Lexer/Compiler
Candle compiler (Stage 1)
    -> 编译自身
Candle compiler (Stage 2)
    -> 再次编译自身并验证稳定性
Candle compiler (Stage 3)
```

首个里程碑不是完整编译器，而是可由 Stage 0 编译、并与 Rust Lexer 进行差分验证的 Candle Lexer。

## Phase 0：冻结 Bootstrap 0

1. 定义允许使用的 Candle 语言子集。
2. 定义 Token、Span、Diagnostic 数据协议。
3. 定义稳定的 Token dump 格式。
4. 定义 Stage 0 编译和运行方式。
5. 明确 Lexer 阶段验收门槛。

## Phase 1：Candle Lexer MVP

首批支持：

- 标识符
- 全部关键字
- 整数与浮点数
- 空白和普通注释
- 基础单字符及多字符符号
- EOF
- 基础错误诊断

输出 Token 流，供 Rust Lexer 差分测试使用。

## Phase 2：完整 Lexer

继续支持：

- UTF-8 与 Unicode 标识符边界
- String、char 与转义
- raw string
- formatted string
- 文档注释
- 全部操作符
- 错误恢复

验收目标：

- `grammar_template/**/*.candle` 当前 45/45 Token 流一致
- `examples/**/*.candle` 无意外差异
- Interpreter 与 Native 输出一致
- GC stress 下稳定

## Phase 3：Parser 与 AST

Lexer 已于 2026-07-19 通过验收，详见 `spec/BOOTSTRAP_LEXER_ACCEPTANCE.md`。现正式启动：

1. 表达式
2. 变量、函数和控制流
3. 类、继承与泛型
4. Lambda 与闭包语法
5. 异常、生成器和异步语法
6. grammar_template 当前 45/45 AST 等价

Parser / AST 阶段已于 2026-07-21 达成：Rust Parser、Candle Native Parser 与 Candle Interpreter Parser 对 `grammar_template/**/*.candle` 45/45 stable AST 完全一致；Bootstrap Parser 可在 Release 下自解析且满足 30 秒门限。

## Phase 4：Semantic 与 CIR

Bootstrap 2 首版规范已冻结，详见：

- `spec/BOOTSTRAP_2.md`
- `spec/BOOTSTRAP_SEMANTIC_PROTOCOL.md`
- `spec/BOOTSTRAP_CIR_PROTOCOL.md`

执行顺序：

1. SemanticType、函数签名、scope/symbol（核心 MVP 完成）；
2. factorial 所需的表达式、变量、调用、if/for/break/return 检查（核心 MVP 完成）；
3. Rust/Candle stable semantic dump 差分（5/5 完成）；
4. function/local/block/value ID 与基础 CIR instruction（核心 MVP 完成）；
5. factorial/for-break CFG 和 stable CIR dump 差分（3/3 完成）；
6. class/field/constructor/method 与 String.length/List<int> 最小集合扩展（完成）；
7. 再扩展异常/异步/并行、完整集合、泛型/模块。

首版明确不生成 LLVM，不复制 Rust Semantic/CIR 内部 HashMap 或 Debug 格式。是否需要 enum、sealed hierarchy 或模式匹配，根据 Candle 实现反馈再决定。

## Phase 5：自编译闭环

- Stage 0 编译 Stage 1
- Stage 1 编译 Stage 2
- Stage 2 编译 Stage 3
- 比较 Stage 2/3 行为、测试结果及可重现输出

## 当前执行顺序

1. `spec/BOOTSTRAP_0.md`
2. Token 与诊断协议
3. `bootstrap/lexer/` 最小实现
4. Rust/Candle Lexer 差分框架（完成）
5. 全词法覆盖与当前 45/45 验收（完成）
6. Parser / AST Bootstrap 1：grammar_template 当前 45/45 AST 等价（完成）
7. Semantic / CIR 自举规范（完成）
8. Bootstrap Semantic 核心最小垂直切片（完成）
9. Bootstrap CIR 核心最小垂直切片（完成）
10. Bootstrap 对象与集合 Semantic/CIR 扩展（完成）
11. Bootstrap 异常、生成器与 continue Semantic/CIR 扩展（完成）
