# Candle 语言全链路覆盖矩阵

> 审计链路：Lexer → Parser → AST → Semantic → Interpreter → CIR → LLVM/Runtime → E2E。

## 调用模型

| 能力 | 当前状态 | 说明 |
|---|---|---|
| 顶层函数 `fn(args)` | 完整 | 直接调用 |
| `Function` 值与 lambda | 完整 | 间接调用、闭包捕获 |
| 类构造 `Class(args)` | 完整 | Candle 不要求 `new` |
| 实例方法 `object.method(args)` | 完整 | 继承和虚分派 |
| 可调用实例 `object(args)` | 完整 | 等价于虚分派 `object.call(args)`；支持继承/override |
| `new Class(args)` | 未纳入语法 | 如未来加入，只建议作为 `Class(args)` 的可选语法糖 |
| `__new__` | 不计划开放 | 对象分配和 GC 布局由 Runtime 管理 |

## 关键字

`keywords.txt` 的 37 个关键字均已进入 Lexer 与 Parser。执行层仍有以下非最终形态：

- `parallel/section/signal/delay`：Interpreter 提供确定性顺序参考；Native 已将 capture-free section 按 signal/delay 依赖分批提交给多核 worker 团队并自动 join。canonical `parallel for` 已多核分片，并自动支持单一外层 `int += contribution` 的 worker-local reduction；通用共享对象仍需后续 `atomic` / capture-safe GC 协议。
- `ellipsis`：顶层 external function 已支持链接 Rust ABI staticlib（第一版支持 int/double/bool/char/void）；语句形式仍表示未实现占位。
- `null`/可空类型：主线可用，完整原生可空对象模型仍可加强。
- `static`：读取、初始化、方法和 getter 完成；静态可变赋值待专项审计。

## 符号

### 已贯通

`+ - * / % ! == != < <= > >= && || ++ -- += -= *= /= %= -> =>`

以及：成员访问、索引、调用、命名参数、泛型、可空类型 `T?`、后缀空断言 `value!`。

### 已贯通的整数位运算

`& | ^ ~ << >> >>>` 以及 `&= |= ^= <<= >>= >>>=` 已贯通 Lexer、Parser、AST、Semantic、Interpreter、CIR、LLVM 和 E2E。

移位计数按 `count & 63` 处理；`>>` 为算术右移，`>>>` 为逻辑右移。

### Lexer 已识别但表达式语义未完成

- `?` 当前仅用于可空类型，不是条件表达式或可空成员访问

### 尚未定义/实现
- 空安全操作：`?. ?? ??=`
- 条件表达式：`condition ? yes : no`
- 范围/展开：`.. ...`

## 下一轮建议

1. 对 Object/String/List/Set/Map/Iterator/Type/File 的声明和后端 builtin 做自动化矩阵校验。
2. 补空安全方法调用链和空安全索引访问。
3. 再进入 HTTP。
