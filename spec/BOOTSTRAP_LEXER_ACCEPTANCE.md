# Bootstrap Lexer 验收报告

日期：2026-07-19

状态：**通过，可以进入 Candle Parser / AST 自举阶段**

## 1. 验收范围

Stage 0 Rust `candlec` 编译 `bootstrap/lexer/main.candle`，然后将 Candle Lexer 与 Rust Lexer 按稳定协议逐项比较：

```text
T|kind-id|start-byte|end-byte
D|code|start-byte|end-byte|message
```

语料包括：

- 6 个内联边界用例
- `grammar_template/**/*.candle`：45 个文件
- `examples/*.candle`：76 个文件

合计：125 个输入。

## 2. 正确性结果

| 模式 | 结果 |
|---|---:|
| Candle Interpreter vs Rust Lexer | 125/125 |
| Candle Native vs Rust Lexer | 125/125 |
| grammar_template | 45/45 |
| examples | 76/76 |
| Native GC stress，2 次重复 | 125/125，每次均一致 |
| Native 普通模式，3 次重复 | 125/125，每次均一致 |

比较项包括 Token kind、UTF-8 字节 Span、Error Token、诊断代码、诊断 Span 与稳定消息。

## 3. 性能与内存观察

### 全语料逐文件差分

- Native GC stress，125 文件 × 2：约 78.98 秒（包含 Rust dump、文件复制、进程启动和比较开销）。
- Native 普通模式，125 文件 × 3：约 23.95 秒（同样包含测试框架开销）。

### 合并语料单进程探针

将 44 个 grammar template 与 76 个 examples 合并为一个输入：

- 文件数：119
- 输入大小：41,315 字节
- Native Lexer 用时：约 53.81 秒
- 峰值工作集：约 8.99 MiB
- Token dump：约 136.43 KiB
- Debug 可执行文件：约 441 KiB

内存占用足够低且 GC stress 稳定；性能仍明显偏慢，但不阻塞 Parser 自举。主要成本来自当前 String/Iterator/List/对象分配实现及 Token dump I/O，而不是正确性问题。

## 4. 验收中发现并修复的语言/编译器缺口

Bootstrap Lexer 实际推动了以下能力成熟：

1. `char` 有序比较。
2. 可变实例字段普通赋值。
3. 构造函数 body 的 CIR/LLVM 执行。
4. Native String `==` / `!=` 使用内容相等，而非指针身份。
5. Debug Native LLVM 路径稳定性。
6. Unicode 标量索引到 UTF-8 字节 Span 的转换。
7. 稳定 Token/Diagnostic dump 协议。
8. Lexer 中缓存 Unicode 标量和 byte offset，避免 Token Span 查询重复扫描。

仍未解决但不阻塞 Parser MVP：

- 复合字段/索引赋值仍有未实现路径。
- Primitive 的 formatted-string Native lowering 不完整，Bootstrap dump 使用基础输出 API 规避。
- 当前 String 遍历和大量小对象分配性能仍有优化空间。
- 缺少 enum / tagged union / pattern matching；Parser AST 首版需用 class hierarchy 或整数 tag 建模。

## 5. 结论

Bootstrap Lexer 已证明 Candle 能承载真实 Lexer 工作负载：

- 能由 Stage 0 编译为原生程序；
- 对完整项目语料与 Rust Lexer 行为一致；
- Native、Interpreter、重复运行和 GC stress 均稳定；
- 内存没有阻塞性问题；
- 性能可后续优化。

因此 Bootstrap 0 Lexer 关卡通过，下一阶段正式进入 Candle Parser / AST 自举。
