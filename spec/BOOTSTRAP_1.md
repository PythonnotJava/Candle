# Candle Bootstrap 1：Parser 与 AST 规范

状态：冻结基线

## 1. 目标

Bootstrap 1 使用 Stage 0 Rust `candlec` 编译一个以 Candle 编写的 Parser。该 Parser 直接消费 Bootstrap Lexer 的 Token，输出稳定 AST dump，并与 Rust Parser 做结构差分。

首个交付链路：

```text
Candle source
  -> Candle Bootstrap Lexer
  -> Candle Bootstrap Parser
  -> stable AST dump
```

Bootstrap 1 不要求完整 Candle 语法，也不生成 Semantic、CIR 或 LLVM。

## 2. 首版语法子集

### 2.1 声明

- 普通顶层函数
- `int main()`
- 位置参数
- 基础类型名和用户类型名

### 2.2 语句

- block
- `alias name = expression;`
- `final name = expression;`
- `const name = expression;`
- `Type name = expression;`
- 表达式语句
- `return;`
- `return expression;`

### 2.3 表达式

- int、double、bool、String、char、null
- 名称
- 分组
- 一元 `! - + ~`
- 二元算术、比较、相等、逻辑和位运算
- 普通函数调用

首版暂不包括成员访问、索引、赋值、条件表达式、lambda、class、泛型、异常和异步语法。

## 3. AST 表示决策

Bootstrap 1 不等待 enum、sealed class 或模式匹配。统一使用整数 kind tag 的通用节点：

```candle
final class AstNode {
    final int kind;
    final Span span;
    final String text;
    final List<AstNode> children;
}
```

优点：

- 只依赖当前稳定的 class、int、String、List。
- 可表达声明、语句和表达式树。
- Rust 与 Candle 容易输出相同协议。
- 后续可在语言获得 enum/tagged union 后替换内部表示，而不修改 dump 协议。

缺点：

- 字段缺少静态区分。
- 构造节点时容易传错 kind/children。
- 后续语义阶段需要额外访问器。

该权衡仅用于 Bootstrap 1，不冻结正式公开 AST API。

## 4. 稳定 AST dump

采用先序遍历，每个节点一行：

```text
A|<depth>|<kind-id>|<start-byte>|<end-byte>|<escaped-text>
```

约束：

- `depth` 从 CompilationUnit 的 0 开始。
- `kind-id` 由 `BOOTSTRAP_AST_PROTOCOL.md` 冻结。
- Span 为 UTF-8 字节半开区间。
- `text` 用于名称、类型、操作符和字面量源码；无文本则为空。
- `\\`、换行和 `|` 必须稳定转义。
- children 按源码与语法字段顺序输出。

诊断继续使用：

```text
D|<code>|<start-byte>|<end-byte>|<message>
```

## 5. Parser 错误边界

首版 Parser 必须：

- 不越过 EOF。
- `expect` 失败时产生 `BP0001`。
- 顶层同步到下一个可能的函数声明或 EOF。
- block 内同步到 `;`、`}` 或 statement starter。
- 错误后继续输出可恢复的 AST 和全部诊断。
- 对成功输入输出零诊断。

首版差分只要求成功输入 AST 等价；错误恢复先用专门内联测试验证，不与 Rust 诊断文案强绑定。

## 6. Stage 0/1 验收

最小切片完成条件：

1. Stage 0 能编译 Candle Parser。
2. Interpreter 与 Native AST dump 一致。
3. Rust/Candle Parser 对内联表达式、变量、函数和 `examples/factorial.candle` 输出一致。
4. 二元优先级与结合性一致。
5. 错误输入能恢复并抵达 EOF。
6. Parser 使用 Candle Bootstrap Lexer，不调用 Rust Parser ABI。

## 7. 后续扩展顺序

1. `if/else`、`when`、经典 `for`、`break`
2. 赋值、成员访问和索引
3. class、字段、构造函数和方法
4. 泛型、命名参数与 Function 类型
5. lambda 与闭包语法
6. try/catch/final、throw
7. generator、async/await、parallel
8. grammar_template 45/45 AST 等价
