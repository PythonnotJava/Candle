# Console 与命令行参数

通过 `import cli.console;` 引入 [Console](console.candle)。解释器和原生程序都能从终端或管道同步读取 UTF-8 文本，提示符会在等待输入之前刷新。

```candle
import cli.console;

int main() {
    String? name = Console.prompt("姓名 > ");
    if (name == null) {
        Console.error("输入已结束");
        return 1;
    }
    Console.writeColor("你好，" + name!, Console.green);
    return 0;
}
```

| 方法 | 行为 |
|---|---|
| `write(text)`、`writeLine(text)` | 写到标准输出，后者追加换行。 |
| `writeError(text)`、`error(text)` | 写到标准错误，后者追加换行。 |
| `readLine()` | 返回 `String?`。删除一组 LF 或 CRLF，保留空格、空行和最后一行。空行返回空字符串，到达 EOF 返回 null。 |
| `prompt(text)` | 先调用标准输出写入提示符，不加换行，然后读一行。重定向时也会写入提示符。 |
| `isInputTerminal()`、`isOutputTerminal()`、`isErrorTerminal()` | 分别检测 stdin、stdout 和 stderr。 |
| `supportsColor({bool toError = false})` | 检查目标流是否为终端、环境变量 NO_COLOR 是否非空及 TERM 是否设为 dumb。 |
| `writeColor(text, color, {bool newline = true, bool toError = false})` | 在支持颜色的终端加上 ANSI 前景色序列并复位，其余场合原样输出。 |

颜色常量有 `Console.black`、`red`、`green`、`yellow`、`blue`、`magenta`、`cyan` 和 `white`，也可传入整数 30–37 或 90–97。无效颜色引发 `MathRangeError`。终端需能解释 ANSI 转义序列，若看到原始转义字符可设置 `NO_COLOR=1`。无效的 UTF-8 输入引发 `IOException`。

## 参数传递

`argv()` 始终包含程序路径和参数。用 `candlec run` 时，第一个独立的 `--` 结束编译器选项解析。之后的每个参数原样传给程序，包含空字符串、负数和第二个 `--`。解释器下 `argv()[0]` 是所传源文件路径，原生程序下是可执行文件路径，两种模式的用户参数均从下标 1 开始。

```powershell
candlec run app.candle --backend interpreter -- --label "烛 光" -5
candlec run app.candle --backend native -- --label "烛 光" -5
```

Rust 嵌入环境可用 `candle_interpreter::execute_with_args(&unit, &argv)` 传入包含程序名的参数并从 `ExecutionResult.output` 获取捕获的标准输出。参数只在本次执行生效。`execute_program` 供交互式命令行使用，立即写入标准流并返回退出码。原来的 `execute` 和 `execute_with_stack` 继续使用宿主进程参数和捕获模式。
