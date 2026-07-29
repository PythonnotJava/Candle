# Bootstrap CIR 稳定协议

状态：Bootstrap 2 首版冻结

## 1. 目标

该协议定义 Bootstrap CIR 的稳定文本表示。Rust CIR 需要增加 adapter 输出此协议；禁止直接比较当前 `format_module()` 的 Rust Debug 文本。

所有记录按函数顺序连续输出。空文本字段仍保留末尾分隔符。

## 2. Type 文本

CIR 首版直接使用规范类型文本：

- `int`
- `double`
- `bool`
- `char`
- `String`
- `void`
- `null`
- `<error>`

后续对象类型使用 `object:<name>`，Function 使用 `function`。

## 3. Function

```text
F|<function-id>|<name>|<return-type>
```

- function-id 按源码声明顺序从 0 递增；
- builtin 调用目标不作为 Function 定义输出；
- 函数名执行稳定转义。

## 4. Parameter

```text
P|<function-id>|<local-id>|<name>|<type>
```

参数同时占用 Local ID，按参数顺序从 0 开始。

## 5. Local

```text
L|<function-id>|<local-id>|<name>|<type>|<mutable>
```

- 参数只输出 P，不重复输出 L；
- 普通局部按声明顺序继续分配 Local ID；
- mutable 为 `0` 或 `1`；
- compiler-generated local 名称使用固定前缀 `$`，不得包含随机数或地址。

## 6. Block

```text
K|<function-id>|<block-id>
```

- entry block 固定为 0；
- block 按 ID 顺序输出；
- 每个 block 紧随其 Instruction 和 Terminator；
- 每个 block 必须恰有一个 Terminator。

## 7. Instruction

统一格式：

```text
I|<function-id>|<block-id>|<instruction-index>|<kind-id>|<result>|<text>|<operands>
```

- instruction-index 在 block 内从 0 递增；
- result 为 Value ID；无结果时为 `-1`；
- text 用于 literal、operator 或 function name；
- operands 为逗号分隔十进制 ID；无 operand 时为空。

首版 kind：

| ID | 名称 | result | text | operands |
|---:|---|---|---|---|
| 0 | ConstInt | value | 十进制 literal | 空 |
| 1 | ConstDouble | value | 规范浮点 literal | 空 |
| 2 | ConstBool | value | `true/false` | 空 |
| 3 | ConstChar | value | Unicode scalar 十进制 | 空 |
| 4 | ConstString | value | 转义字符串内容 | 空 |
| 5 | ConstNull | value | 空 | 空 |
| 6 | LoadLocal | value | 空 | local-id |
| 7 | StoreLocal | -1 | 空 | local-id,value-id |
| 8 | Unary | value | operator | operand-value-id |
| 9 | Binary | value | operator | left-value-id,right-value-id |
| 10 | Call | value 或 -1 | function name | argument value IDs |
| 11 | ObjectNew | value | class name | constructor argument value IDs |
| 12 | FieldGet | value | `Class.field` | object value ID |
| 13 | FieldSet | -1 | `Class.field` | object value ID,value ID |
| 14 | MethodCall | value 或 -1 | `Class.method` | receiver value ID, argument value IDs |
| 15 | ListNew | value | element type | element value IDs |
| 16 | ListGet | value | element type | list value ID,index value ID |
| 17 | ListAdd | -1 | element type | list value ID,element value ID |
| 18 | StringLength | value | 空 | String value ID |
| 19 | Throw | -1 | 空 | exception value ID |
| 20 | StringConcat | value | 空 | left value ID,right value ID |
| 21 | CharToString | value | 空 | char value ID |
| 22 | Select | value | 空 | condition value ID,then value ID,else value ID |

Value ID 在函数内按 instruction 产生结果的顺序从 0 递增。

`Select` 用于条件表达式 `cond ? a : b`。因为第 9 节禁止 Phi，两个分支都在 Select 之前无条件求值，再由 Select 挑选结果；因此条件表达式不具备短路语义，带副作用的分支必须改写为 `if` 语句。then/else 两侧类型必须一致。

`StringConcat` 与 `CharToString` 用于 `+` 的字符串拼接：任一侧为 `String` 或 `char` 时 `+` 即为拼接，`char` 侧先经 `CharToString` 提升，使 `StringConcat` 只处理字符串值。


## 7.1 对象阶段函数规范

- constructor 函数名：`Class.__init__`；
- instance method 函数名：`Class.method`；
- constructor/method 的 Local 0 为隐式 `$this: object:Class`；
- `this.field` 构造参数按参数顺序产生 FieldSet；
- field index 不进入 stable dump，字段通过 `Class.field` 文本标识；
- class、field、constructor、method 按源码 class 顺序及 fields → constructor → methods 规范化。

## 8. Terminator

```text
R|<function-id>|<block-id>|<kind-id>|<operands>
```

首版 kind：

| ID | 名称 | operands |
|---:|---|---|
| 0 | Jump | target-block |
| 1 | Branch | condition-value,then-block,else-block |
| 2 | Return | value-id（void 为空） |
| 3 | Unreachable | 空 |

## 9. CFG 规范化

为使 Rust/Candle 差分稳定：

1. 函数入口 block 为 0；
2. 新 block 按语法 lowering 时的创建顺序编号；
3. `if` 创建 then、else、merge；无 else 仍创建显式 else block；
4. `for` 创建 condition、body、increment、exit；
5. return 后当前路径结束，后续不可达源码不产生普通 instruction；
6. break 跳到最近循环 exit；
7. `continue` 在经典 `for` 与 `parallel for` 中跳到 increment，在 `when` 中跳到 condition；
8. 首版不输出空的不可达尾 block，除非它是结构化 CFG 的明确目标；
9. 不使用 Phi，跨 block 可变状态必须经 Local。

## 10. 校验规则

协议消费者必须验证：

- function-id 连续；
- Local ID 在函数内唯一；
- Block ID 在函数内连续；
- Value ID 在函数内连续；
- operands 引用已存在的 Local/Value/Block；
- 每个 block 恰有一个 Terminator；
- Return value 类型与函数返回类型一致；
- Branch condition 类型为 bool。

## 11. 首版差分语料

至少包括：

1. literal 与局部变量；
2. 算术和比较；
3. 函数调用；
4. recursive factorial；
5. if/else；
6. 经典 for、parallel for、when、break 与 continue；
7. assignment 与 postfix increment。

Rust adapter、Candle Native、Candle Interpreter 三者必须逐行一致。
## 12. 下标运算符增量

自定义对象下标使用既有 MethodCall 指令，不新增 opcode：

```text
object[index]         -> MethodCall DeclaringClass.__get__(receiver,index)
object[index] = value -> MethodCall DeclaringClass.__set__(receiver,index,value)
```

继承运算符时，text 使用实际声明方法的父类名。`List<T>` 可继续使用 `ListGet` 快速路径；快速路径与方法调用必须遵守同一语言协议。MethodCall operands 为 receiver 加零个或多个实参。
