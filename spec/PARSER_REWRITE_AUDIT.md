# Parser 重写前失效代码审计

审计日期：2026-07-21

## 结论

当前仓库存在两套活跃 Parser：

1. `crates/candle-parser/src/lib.rs`：Rust 主编译链 Parser。
2. `bootstrap/parser/main.candle`：用于自举和 Rust/Candle AST 差分的 Candle Parser。

此外，下面两个聚合入口各自复制了一份 Lexer 与 Parser 实现：

- `bootstrap/semantic/main.candle`
- `bootstrap/cir/main.candle`

因此 Parser 推倒重写时，不能只替换 Rust Parser。若继续保留 Bootstrap 差分链，必须同步更新上述三份 Candle Parser；否则它们会立即成为旧语法实现。

## 已确认仍然有效的解析代码

### 运算符声明

`@operator` 本身不是专用声明语法，而是普通方法上的注解：

```candle
@operator
T __get__(int index) { ... }
```

Rust Parser 当前通过以下通用路径正确解析：

- `parse_annotations`
- `parse_class`
- `parse_function_after_head`

Bootstrap Parser 通过以下通用路径正确解析：

- `annotations`
- `classDeclaration`
- `functionAfterHead`

因此不存在需要保留的旧式 `operator []` 专用解析分支，也没有发现 Rust Parser 中残留的 Dart 风格运算符声明解析器。

### 下标表达式

以下表达式解析仍然有效，且与 `__get__` / `__set__` 的方法分派协议正交：

- `object[index]` → Index AST
- `object?[index]` → SafeIndex AST
- `object[index] = value` → Assignment(Index, value) AST

Parser 只负责构造 AST；把 Index/Assignment 绑定到 `@operator __get__` / `__set__` 是 Semantic、Interpreter 和 CIR 的职责。重写时不要错误地把下标表达式解析代码当作旧式运算符声明代码删除。

## 已确认失效或陈旧的内容

### 1. Bootstrap Semantic 的下标语义是旧的受控子集

`bootstrap/semantic/semantic.candle` 及其聚合副本仅把 Index 当作 `List<int>` 风格内建操作：

- 强制索引为 `int`
- 只从 `List<T>` 文本中推导元素类型
- 不识别 `@operator __get__`
- Assignment 仅接受局部变量目标，不支持 Index 目标，也不识别 `__set__`

这不影响当前 Rust 主编译链，但如果 Bootstrap Semantic 要参与新语法闭环，该实现已经失效，应在重写时删除特判并改为成员/运算符协议解析。

### 2. Bootstrap CIR 同样仍是旧式内建集合下标路径

Bootstrap CIR 消费 generic AST 的 Index/Assignment 节点，但没有 `@operator __get__` / `__set__` 方法分派协议。重写时应避免继续复制 Rust CIR 的 List/Map 特判。

### 3. 聚合 `main.candle` 是生成产物，原同步逻辑曾重复

进一步审计确认，仓库原本已有 `sync-bootstrap-semantic.py` 和
`sync-bootstrap-cir.py`，测试也会通过 `--check` 拒绝陈旧产物；此前“没有生成脚本”的结论不准确。
真正的问题是两个脚本重复维护同一份前端截取与拼装规则。

现已统一为：

- `scripts/sync-bootstrap-stages.py`：唯一生成实现；
- 原两个脚本保留为兼容入口；
- `audit-syntax.py` 统一检查 Semantic/CIR 聚合目标；
- `bootstrap/semantic/main.candle` 与 `bootstrap/cir/main.candle` 明确视为生成产物，禁止手工修改。

模块系统成熟后仍可取消单文件聚合，但 Parser 重写不再需要手工同步三份实现。

### 4. 语法模板存在已实现能力的陈旧文档

旧 `grammar_template/symbol/operator_t.candle` 曾列出尚未支持的：

- `__floordiv__` / `~/`
- `__pow__` / `**`

这些名称不在当前 Lexer、Parser 或 Semantic 的运算符协议中，已从模板中移除，避免把未实现语法误认为有效语言能力。

## 重写边界建议

Parser 重写时建议保留以下稳定外部协议，而不是保留当前实现：

1. Token ABI 与 UTF-8 半开 Span。
2. `spec/BOOTSTRAP_AST_PROTOCOL.md` 中仍在使用的 stable AST dump 格式，或显式升级版本。
3. 注解作为声明元数据的统一解析路径。
4. Index、SafeIndex、Assignment 的结构化 AST，不在 Parser 内进行运算符方法绑定。
5. Rust/Candle Native/Candle Interpreter 三方差分测试。

可以直接推倒重写的部分：

- 当前 Rust Parser 的手写递归下降函数组织方式。
- Bootstrap Parser 中以数字 Token kind 和 AstNode kind 驱动的大型单文件实现。
- Semantic/CIR 聚合入口的单文件生成形式（模块系统成熟后可删除）。
- 依赖固定模板总数但不验证协议内容的陈旧脚本常量。
