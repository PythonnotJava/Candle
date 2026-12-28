# Candle Syntax Manifest / 语法覆盖矩阵

> 本文是 Candle 源语法的权威覆盖清单。`parse+AST` 只表示 Rust Parser 能生成源 AST，不代表 Semantic、CIR、Interpreter、LLVM 或 Bootstrap stable adapter 均已实现。

## 自动审计

```powershell
python scripts/audit-syntax.py
```

该脚本检查以下结构性不变量：

- Rust `TokenKind` 的全部枚举编号与 `spec/BOOTSTRAP_LEXER_PROTOCOL.md` 108 条稳定 ABI 表逐项一致；
- Rust Lexer、Bootstrap Lexer 与协议文档的诊断代码集合严格一致；
- `crates/`、`bootstrap/`、`scripts/`、`spec/` 活跃文件不得重新出现旧 Bootstrap-Lexer 诊断前缀或旧 thin-arrow Token 名；历史计划记录不参与该规则；
- Lexer 中每个关键字 Token 都被 Rust Parser 显式引用；
- 每个关键字都有 `grammar_template/keywords` 模板；
- 已词法化的符号必须被 Parser 消费，或登记为明确的保留项；
- `Statement` / `Expression` AST 变体变化必须同步更新 manifest；
- 每个源 AST 变体必须在 Parser、Semantic、Interpreter 和 CIR 中有显式处理标记；
- 内部 AST（Closure/Cell 等）与源语法 AST 分开统计，避免把编译器改写节点误判为 Parser 缺口。

这是静态结构审计，不替代 parser 行为测试、三后端差分或 E2E 测试。

## 覆盖层级与边界

| 层级 | 含义 |
|---|---|
| Lexer | 文本能被识别为 Token |
| Parser | Token 序列能生成源 AST |
| Semantic | Rust 主语义检查器支持 |
| CIR | Rust 主 CIR lowering 支持 |
| Interpreter | Rust 解释器执行支持 |
| LLVM/Runtime | 原生后端支持 |
| Bootstrap stable | `semantic-dump` / `cir-stable-dump` 自举子集支持 |

下方未特别注明时，`complete` 指 **Rust 主编译链**。Bootstrap stable 是用于自举差分的受控子集；未支持路径必须 Fail-Closed，但不等同于主编译链缺失。

## 当前结构基线

- TokenKind：108 个；关键字：43 个；符号 Token：53 个（新增 `StarStar` = 106、`TildeSlash` = 107，追加在末尾，已有编号未重排）。
- 源 Statement AST：17 个；源 Expression AST：28 个；内部 Expression AST：6 个。
- grammar templates：46 个，当前 46/46 可解析。
- `->` 没有 Candle 语法含义，但为保持 Rust/Bootstrap 稳定 Token ABI，保留 `ReservedArrow`（编号 101）；Parser 明确拒绝该 Token。当前生效的箭头语法是 `=>`。
- 控制流设计已冻结：`continue` 为基础语法；`when` 是 Candle 的前测循环（对应传统 `while`）；暂不引入 `switch/case` 与 `enum`。

## 关键字状态

| 关键字 | 当前状态 |
|---|---|
| `alias` | complete |
| `assert` | complete |
| `async` | parse+semantic+CIR/LLVM for `Future<T>` state machines, scheduling, await suspension/resumption and exception propagation |
| `await` | complete for Future expressions and await-for in interpreter/CIR/LLVM/Runtime |
| `break` | complete |
| `catch` | parse+semantic |
| `class` | complete for fields, constructors, inheritance, interfaces and dynamic dispatch |
| `const` | compile-time validation and CIR folding for primitive literals, unary/binary expressions, string concatenation and earlier const references |
| `continue` | complete across when, classic for, for-in, await-for, parallel-for, sync generators, Semantic, CIR, Interpreter and LLVM; Bootstrap stable supports when/classic-for/parallel-for CFG and rejects use outside loops |
| `delay` | deterministic section dependency scheduling complete; native multithreaded runtime pending |
| `ellipsis` | external functions link Rust ABI staticlibs; statement form raises unimplemented error |
| `else` | complete |
| `except` | complete for imports |
| `export` | complete |
| `false` | complete |
| `final` | complete; try final parses |
| `for` | complete |
| `Function` | complete for typed function values and indirect calls |
| `if` | complete |
| `implement` | semantic contract checking and interpreter/LLVM interface dispatch complete |
| `import` | complete |
| `in` | synchronous for-in, asynchronous await-for and membership via contains |
| `inherit` | hierarchy checking, inherited layout, constructors and dynamic dispatch complete |
| `lambda` | complete for closures, recursion, value captures and shared mutable Cell captures |
| `null` | complete for null constants, nullable references, null assertion and safe access paths currently covered by compiler tests |
| `parallel` | Interpreter 保留确定性顺序参考执行；Native CIR/LLVM 将同一依赖批次的 capture-free section 提升为任务函数，并由 Runtime 固定 worker 团队真正并发执行和 join；worker 上限由 `candle.json` 配置 |
| `private` | class fields, methods, static members and constructors enforced by semantic analysis |
| `public` | complete for class fields, methods, static members and constructors |
| `reflect` | extension methods and computed getters complete with semantic checking, interpreter execution, CIR/LLVM static binding, ambiguity diagnostics, and instance-member precedence |
| `required` | complete for function call binding |
| `return` | complete |
| `section` | structured section scheduling and join semantics complete |
| `signal` | direct section signal publication, duplicate/missing/deadlock diagnostics complete |
| `static` | static methods, fields, initialization and getters complete; static mutation pending |
| `super` | super.method() and constructor `: super(...)` supported in interpreter/LLVM |
| `sync` | `sync*` parsing, semantic checks, interpreter and native generator state machines complete |
| `this` | complete for basic classes |
| `throw` | complete for interpreter/native pending exceptions and async `Future` failure propagation |
| `true` | complete |
| `try` | complete for catch/final control flow in interpreter/native, including async await-failure unwinding |
| `typedef` | complete for non-generic aliases, recursive expansion and cycle detection |
| `when` | complete |
| `yield` | complete for sync* and async* state machines |

## Bootstrap stable 子集边界

当前 Bootstrap Semantic/CIR stable adapter 已覆盖基础表达式、Fail-Closed、直接异常切片和线性 `sync*` 状态机。以下主编译链能力在 Bootstrap stable 中仍是明确拒绝项：

- typed/multiple catch CIR；
- try 内跨函数 pending-exception lowering；
- final 中复杂控制逃逸；
- `async*` stable CIR；
- 复杂生成器控制流；
- generator construction/call stable CIR。

这些路径输出明确诊断并返回非零状态，不允许静默 fallback。

## 特殊语法

| 语法 | 当前状态 |
|---|---|
| `r"..."` / `r'...'` | Lexer、Parser、AST 已支持；内容不执行转义 |
| `f"...{expr}..."` | Lexer、Parser、AST、解释器与原生后端已支持当前可打印插值类型 |
| 后缀 `!` | Parser、AST、类型缩窄、解释器与原生 NullAssertionError 路径已支持 |
| 可空类型 `T?` | Parser 与语义类型已支持；完整原生可空对象模型待完善 |
| 泛型 `T` / `Type<T>` | Parser、单态化、基础原生后端已支持 |
| List 字面量 `[...]` | Parser、类型推断、解释器、CIR、LLVM/Runtime complete |
| Map 字面量 `{key: value}` | Parser、泛型推断、Semantic、解释器、CIR、LLVM/Runtime complete；不提供 Set 字面量 |
| `const` 构造表达式 | Parser 接受 `const Type(...)` 并保留底层构造表达式，Semantic 负责常量合法性 |
| `@deprecated` / `@override` / `@operator` | `@deprecated` emits W0001 at field/method/reflect use sites with optional message; `@override` checked; `@operator` supports [65 magic methods](OPERATORS.md) across semantic analysis, interpreter, CIR and LLVM |
| `=>` | 普通函数、方法、lambda、static getter 与现有实例 getter 路径已支持 |
| `parallel for` | Interpreter 保留顺序参考语义；Native 对 canonical `int i = start; i < end; i++` 多核 cyclic scheduling；自动识别单一外层 `int += contribution` 并使用 worker-local reduction，其他外层捕获继续拒绝；通用 atomic/shared object 待实现 |

## 说明

- Lexer 已覆盖 `keywords.txt` 中列出的全部关键字。
- Parser 已覆盖上述全部关键字，以及原始字符串、格式化字符串、后缀空断言、注解、箭头函数和结构化并行语法。
- “Parser 覆盖完成”不等于全部语法已具备原生执行语义；后续工作按语义、CIR、LLVM 与 Runtime 分层推进。

## Prelude Object API

- `runtimeType`: interpreter/CIR/LLVM/Runtime complete.
- `hashCode`: stable identity hash for default objects. Classes can provide `@operator __hash__`.
- `toString()`: dynamic class override used by `print(object)`; default representation uses runtime class identity.
- `==`: identity equality by default. Boolean `__eq__` and `__ne__` each supply the missing counterpart. Symbolic comparisons preserve the declared result type.

## grammar_template 实测

顶层函数支持 `@register` 和 `@registerWrapper`，通过 `--mcp` 生成工具入口。参数说明、跨调用对象和传输选项见 [MCP 指南](MCP.md)。

- `grammar_template/**/*.candle` 当前共 46 个文件，包含[函数工具注册与文档转发](../grammar_template/symbol/mcp_tools.candle)。
- `candle-parser` 的 `parses_all_grammar_templates` 回归测试会递归读取全部模板，固定基线为 46 个文件。`cargo test --workspace` 默认执行。
- `scripts/test-grammar-templates.ps1` 使用真实 `candlec emit ast` 命令逐文件验证，默认要求 46/46。失败时输出具体文件及诊断。
- 当前验证结果为 46/46 解析通过。
- 多字符文本统一使用双引号，单引号仅表示一个 Unicode 标量字符。
