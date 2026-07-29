# Candle Bootstrap 2：Semantic 与 CIR 自举规范

状态：冻结首版基线

## 1. 目标

Bootstrap 2 使用 Stage 0 Rust `candlec` 编译以 Candle 编写的 Semantic Checker 与 CIR Lowerer，并与 Rust 实现进行稳定协议差分。

首个闭环：

```text
Candle source
  -> Bootstrap Lexer
  -> Bootstrap Parser / generic AstNode
  -> Bootstrap Semantic
  -> stable semantic dump
  -> Bootstrap CIR
  -> stable CIR dump
```

Bootstrap 2 首版不生成 LLVM，也不要求 Stage 1 独立编译自身。LLVM、自编译 Stage 2/3 属于后续阶段。

## 2. 设计原则

1. **先垂直切片，后完整覆盖**：首版以 factorial 和内联错误语料为验收目标。
2. **稳定协议优先**：Rust 与 Candle 都输出显式协议，禁止比较 Debug 字符串。
3. **不复制 Rust 内部布局**：HashMap、Rust enum、内部对象 ID 不属于协议。
4. **Bootstrap 数据结构最小化**：优先使用 class、int、bool、String、List 和线性查找。
5. **UTF-8 Span 一致**：所有声明、绑定和诊断 Span 使用 UTF-8 字节半开区间。
6. **错误可继续**：Semantic 发现错误后使用 ErrorType 继续检查，尽量输出全部诊断。
7. **确定性输出**：符号、类型记录、函数、block、instruction 必须有固定顺序。

## 3. 输入边界

Bootstrap Semantic 直接消费 Bootstrap Parser 的通用 AST：

```candle
final class AstNode {
    final int kind;
    final Span span;
    final String text;
    final List<AstNode> children;
}
```

首版不要求把通用 AST 转换为正式 typed AST。Semantic 通过 kind 和固定 children 顺序访问节点。

Semantic 成功后产生：

- 全局函数符号；
- 每个 AST 节点的推断/检查类型；
- 名称节点到声明的绑定；
- 稳定排序的诊断；
- CIR lowering 所需的局部变量与函数签名信息。

## 4. Bootstrap 类型模型

继续使用通用整数 kind 模型：

```candle
final class SemanticType {
    final int kind;
    final String text;
    final List<SemanticType> arguments;
}
```

首版 Type kind：

| ID | 名称 | text | arguments |
|---:|---|---|---|
| 0 | Error | `<error>` | 空 |
| 1 | int | `int` | 空 |
| 2 | double | `double` | 空 |
| 3 | bool | `bool` | 空 |
| 4 | char | `char` | 空 |
| 5 | String | `String` | 空 |
| 6 | void | `void` | 空 |
| 7 | null | `null` | 空 |
| 8 | Class | 类名 | 类型实参 |
| 9 | Nullable | 空 | inner type |
| 10 | Function | 空 | return type, parameter types |
| 11 | TypeParameter | 参数名 | 空 |

首个垂直切片只必须实现 0～7 和无泛型的 Function。8～11 预留给扩展阶段。

类型显示文本由协议统一生成：

- 基础类型：`int`、`double`、`bool`、`char`、`String`、`void`、`null`
- nullable：`T?`
- class：`Name<T1,T2>`
- function：`Return Function(P1,P2)`
- error：`<error>`

## 5. 符号与作用域模型

首版符号：

```candle
final class SemanticSymbol {
    final int kind;
    final String name;
    final SemanticType type;
    final Span span;
    final bool mutable;
}
```

Symbol kind：

| ID | 名称 |
|---:|---|
| 0 | Function |
| 1 | Parameter |
| 2 | LocalVariable |
| 3 | BuiltinFunction |
| 4 | Class（预留） |
| 5 | Field（预留） |
| 6 | Method（预留） |
| 7 | TypeParameter（预留） |

作用域采用 `List<SemanticScope>` 栈。每个 scope 内使用按声明顺序保存的 `List<SemanticSymbol>`；首版允许线性反向查找，不要求 Map。

规则：

- 先收集所有顶层函数签名，再检查函数体，支持递归调用；
- 参数在函数 scope 中按源码顺序声明；
- block 创建子 scope；
- 同一 scope 不允许重名；
- 内层 scope 可以遮蔽外层局部；
- 名称绑定选择最近 scope；
- `print` 作为内建函数预注册。

## 6. Semantic 首版语法范围

### 6.1 必须支持

声明：

- 普通同步顶层函数；
- 位置参数；
- 基础返回类型和参数类型。

语句：

- block；
- `alias`、`final`、显式基础类型局部变量；
- expression statement；
- `if/else`；
- 经典 `for`；
- `break`；
- `continue`（经典 `for` 与 `when`）；
- `return`。

表达式：

- int、double、bool、char、String、null；
- 名称；
- 分组；
- 基础一元、二元运算；
- 赋值与 `++/--`；
- 普通函数调用。

检查：

- 未定义名称；
- 同 scope 重复声明；
- immutable 赋值；
- 操作数类型；
- 调用参数数量与类型；
- `if/for` 条件必须是 bool；
- `break` 必须位于循环；
- `continue` 必须位于循环；
- return 类型；
- `main` 必须是无参数 `int main()`；
- 非 void 函数首版使用保守的“所有可达末端必须 return”检查。

### 6.2 首版暂缓

- class、field、method、constructor、inherit/implement；
- 泛型与单态化；
- Lambda、闭包和 Function 值；
- nullable 赋值规则和空安全链；
- 集合、Map、成员访问和索引；
- const 求值；
- exception、generator、async、parallel；
- import/export 的跨模块绑定；
- overload、annotation、reflect、operator。

这些 AST 可以被识别为“当前阶段不支持”，但不得导致崩溃。

## 7. Semantic 诊断基线

Bootstrap Semantic 使用 `BS` 前缀，首版冻结：

| Code | 含义 |
|---|---|
| BS0001 | 未知类型 |
| BS0002 | 重复函数 |
| BS0003 | 重复局部/参数 |
| BS0004 | 未定义名称 |
| BS0005 | 不可变目标赋值 |
| BS0006 | 一元操作数类型错误 |
| BS0007 | 二元操作数类型错误 |
| BS0008 | 调用目标不是函数 |
| BS0009 | 调用参数数量错误 |
| BS0010 | 调用参数类型错误 |
| BS0011 | 条件不是 bool |
| BS0012 | break 不在循环内 |
| BS0013 | return 类型错误 |
| BS0014 | 非 void 函数可能不返回 |
| BS0015 | main 签名错误 |
| BS0016 | 当前 Bootstrap 阶段不支持的 AST |
| BS0020 | continue 不在循环内 |

诊断按发现顺序输出。错误节点类型设为 Error；Error 与任意类型继续兼容，避免级联诊断失控。

## 8. CIR 首版模型

CIR 使用显式 ID 和类型：

```candle
final class CirModule { List<CirFunction> functions; }
final class CirFunction {
    String name;
    SemanticType returnType;
    List<CirParameter> parameters;
    List<CirLocal> locals;
    List<CirBlock> blocks;
}
final class CirBlock {
    int id;
    List<CirInstruction> instructions;
    CirTerminator terminator;
}
```

ID 规则：

- Function 按源码声明顺序输出；
- Local ID 在函数内从 0 递增，参数先分配；
- Block ID 在函数内从 0 递增，entry 固定为 0；
- Value ID 在函数内从 0 递增；
- 不允许按对象地址或 HashMap 顺序分配 ID。

## 9. CIR 首版操作

Instruction kind：

| ID | 名称 | operands/text |
|---:|---|---|
| 0 | ConstInt | result, literal |
| 1 | ConstDouble | result, literal |
| 2 | ConstBool | result, literal |
| 3 | ConstChar | result, scalar value |
| 4 | ConstString | result, escaped text |
| 5 | ConstNull | result |
| 6 | LoadLocal | result, local |
| 7 | StoreLocal | local, value |
| 8 | Unary | result, operator, operand |
| 9 | Binary | result, operator, left, right |
| 10 | Call | result（void 可为 -1）, function name, arguments |

Terminator kind：

| ID | 名称 | operands |
|---:|---|---|
| 0 | Jump | target block |
| 1 | Branch | condition, then block, else block |
| 2 | Return | value（void 可省略） |
| 3 | Unreachable | 空 |

首版不引入 Phi。需要跨 block 的可变值通过 Local + LoadLocal/StoreLocal 表示。短路逻辑在后续阶段加入专门 CFG lowering。

## 10. CIR 首版 lowering 范围

必须支持：

- 同步函数；
- 参数和局部变量；
- literal、名称读取；
- 一元/二元运算；
- 普通函数调用和递归；
- 赋值；
- block；
- if/else；
- 经典 for；
- break；
- return。

首个验收程序：

```candle
int factorial(int value) {
    if (value <= 1) {
        return 1;
    }
    return value * factorial(value - 1);
}

int main() {
    alias result = factorial(5);
    print(result);
    return 0;
}
```

## 11. 实施阶段

### Stage 2A：Semantic 核心

1. SemanticType 和 type display；
2. 函数签名收集；
3. scope/symbol；
4. literal/name/unary/binary/call；
5. variable/return/block；
6. if/for/break；
7. stable semantic dump 和差分。

验收：factorial 零诊断；内联错误语料诊断稳定；Native/Interpreter/Rust 一致。

### Stage 2B：CIR 核心

1. function/local/block/value ID；
2. constants、load/store、unary/binary/call；
3. jump/branch/return；
4. if/for/break CFG；
5. stable CIR dump 和差分。

验收：factorial CIR 逐行一致；Native/Interpreter 一致；Rust stable CIR adapter 一致。

### Stage 2C：对象与集合

- class layout、field、constructor、method；
- String/List/Map 必需操作；
- inheritance 和调用分派。

### Stage 2D：高级控制流

- try/catch/final/throw；
- sync*/yield；
- async/await/async*/await for；
- parallel/section/signal/delay。

### Stage 2E：泛型与模块

- typedef 展开；
- 泛型单态化；
- import/export 名称可见性；
- Lambda/闭包转换接口。

## 12. Stage 0/1 验收门槛

Semantic 核心完成条件：

1. Stage 0 能编译 Bootstrap Semantic；
2. factorial 在 Native 与 Interpreter 下零诊断；
3. Rust/Candle stable semantic dump 一致；
4. 至少覆盖未定义名称、重复声明、immutable 赋值、调用错误、条件错误、return 错误；
5. 错误输入不崩溃并能输出多个诊断。

CIR 核心完成条件：

1. Stage 0 能编译 Bootstrap CIR；
2. factorial 的函数、local、block、value 和指令顺序稳定；
3. Native 与 Interpreter stable CIR dump 一致；
4. Rust/Candle CIR dump 逐行一致；
5. CFG 中每个 block 恰有一个 terminator；
6. 所有 Value/Local/Block 引用均指向已定义 ID；
7. 无专用 Runtime ABI，仅生成和比较 CIR 文本。

## 13. 非目标

Bootstrap 2 首版不承诺：

- 完整替换 Rust Semantic/CIR；
- LLVM 或原生目标代码生成；
- Stage 1 自编译；
- 与 Rust 内部结构或对象布局二进制兼容；
- 一次性覆盖 grammar_template 全部语义；
- 优化、SSA 构造、寄存器分配或增量编译。
