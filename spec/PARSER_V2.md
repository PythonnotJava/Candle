# Candle Parser V2 协议与迁移设计

状态：**V2 已完整迁移并成为唯一生产 Parser；Legacy 与 Flavor 开关已删除**

## 1. 目标

Parser V2 用于替换当前 `candle-parser` 中单文件手写递归下降实现，同时保持语言外部行为稳定。重写不是语法重新设计；任何语言变更必须先独立修改规范和测试，再进入 V2。

V2 的直接目标：

- 按声明、语句、表达式、类型、注解和恢复策略拆分实现；
- 保留 Pratt 风格表达式解析，但隔离类型参数与 `<` 运算符歧义处理；
- 让 Rust Parser 与 Bootstrap Parser 可以继续进行 stable AST 差分；
- 在完整等价前不切换生产编译链。

## 2. 稳定输入协议

Parser 接收稳定输入：

```rust
source: &str
tokens: &[Token]
```

冻结要求：

1. TokenKind ABI 不由 Parser V2 修改。
2. Span 使用 UTF-8 字节半开区间 `[start, end)`。
3. DocComment Token 的跳过和附着策略在独立文档系统建立前保持现状。
4. `->` 继续是保留 Token，Candle 函数体箭头仍为 `=>`。

## 3. 稳定输出协议

V2 返回现有：

```rust
ParseResult {
    unit: Option<CompilationUnit>,
    diagnostics: Vec<Diagnostic>,
}
```

切换前必须保持：

- AST variant 与字段内容相同；
- 声明及子节点顺序相同；
- 所有 Span 相同；
- 诊断 code、severity、primary span、message 和出现顺序相同；
- 对错误输入的恢复后 AST 相同。

`spec/BOOTSTRAP_AST_PROTOCOL.md` 是跨 Rust/Candle 的 stable dump 协议。若 V2 必须改变该协议，需先新增协议版本，不能静默修改现有 Kind ID。

## 4. 运算符与下标边界

Parser 不绑定运算符方法。

以下声明通过“普通注解 + 普通方法”路径解析：

```candle
@operator
T __get__(int index) { ... }

@operator
void __set__(int index, T value) { ... }
```

以下表达式保持结构化 AST：

```text
object[index]         -> Expression::Index
object?[index]        -> Expression::SafeIndex
object[index] = value -> Expression::Assignment(target=Index)
```

`__get__` / `__set__` 的合法性、类型检查和调用分派属于 Semantic、Interpreter 与 CIR，禁止塞入 Parser V2。

## 5. 错误恢复协议

错误恢复兼容协议：

- 顶层恢复推进到下一个可识别声明边界；
- 块内恢复推进到分号、右花括号或可识别语句起始；
- 失败路径必须前进，禁止同一 Token 无限重试；
- 一个根错误不应无界地产生后续诊断；
- 恢复产生的部分 AST 必须可被后续阶段安全拒绝。

重写恢复算法时，先加入差分语料；确需改善诊断时，单独提交协议变更并更新双方基线。

## 6. 目录边界

目标目录：

```text
crates/candle-parser/src/
├── lib.rs              # 稳定 API、共享 Parser 状态与辅助函数
└── v2/
    ├── mod.rs           # V2 入口与共享状态
    ├── declaration.rs
    ├── statement.rs
    ├── expression.rs
    ├── type_reference.rs
    ├── annotation.rs
    └── recovery.rs
```

Parser 现已独立拥有编译单元、声明、类型引用、注解、完整 Pratt 表达式、语句与块以及错误恢复模块。`parse()` 是唯一公开入口；Legacy 实现、`ParserFlavor` 与 `parse_with` 已删除。

## 7. 双轨切换策略

公开 API：

```rust
parse(source, tokens) // 唯一生产与测试入口
```

阶段顺序：

1. V2 壳层委托 Legacy，建立差分测试。
2. 类型与注解（已完成）。
3. 表达式（已完成）。
4. 语句和块（已完成）。
5. 函数、类、构造函数与顶层声明（已完成）。
6. 错误恢复（已完成，独立 `recovery.rs`）。
7. 对 `grammar_template`、`lib`、`examples`、Bootstrap 源码和错误语料达到全量等价（已完成）。
8. 将 `parse()` 切到 V2（已完成）。
9. 保留 Legacy 一个稳定周期作为回退（已完成）。
10. 删除 Legacy 和 Flavor 开关（已完成）。

禁止通过环境变量或全局可变状态选择 Parser，以保证并行测试和模块加载确定性。

## 8. 验收矩阵

切换生产入口前至少通过：

- `cargo test --workspace`；
- `grammar_template/**/*.candle` 全量 AST 等价；
- `lib/**/*.candle` 全量 AST 等价；
- `examples/**/*.candle` 全量 AST 等价；
- Bootstrap Parser 自解析；
- Rust / Candle Native / Candle Interpreter stable AST 等价；
- Unicode Span、泛型闭合符、下标重载、异步、生成器、异常和并行语法；
- 错误恢复及诊断顺序差分。

## 9. Bootstrap 单一来源

Bootstrap Semantic 与 CIR 当前需要单文件入口，但其 Lexer/Parser 前端必须由以下组件确定性生成：

```text
bootstrap/parser/main.candle
bootstrap/semantic/semantic.candle
bootstrap/cir/cir.candle
scripts/sync-bootstrap-stages.py
```

生成目标：

```text
bootstrap/semantic/main.candle
bootstrap/cir/main.candle
```

`audit-syntax.py` 和对应阶段测试必须执行 `--check`，禁止手工编辑生成目标。
