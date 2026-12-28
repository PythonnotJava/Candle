# 命令行程序

`import cli;` 引入参数定义器 `Cli`、解析结果 `CliResult` 和[终端输入输出 Console](CONSOLE.md)。支持解释器、原生编译和 SDK 外的项目。无需安装第三方参数解析器。

## 快速上手

```candle
import cli;

int main() {
    Cli app = Cli("hello", description: "向指定用户问好", version: "1.0");
    app.flag("verbose", shortName: "v", help: "显示消息数量");
    app.option("count", shortName: "n", kind: "int", defaultValue: "1", help: "重复次数");
    app.argument("name", help: "收件人");

    CliResult args = app.parse();
    if (args.done) { return args.finish(); }
    int n = args.integer("count");
    if (n < 1 || n > 20) {
        Console.error("--count 应为 1 到 20 之间的整数");
        return 2;
    }
    for (int i = 0; i < n; i++) {
        Console.writeLine("你好，" + args.text("name"));
    }
    if (args.flag("verbose")) { Console.error("消息数 " + n.toString()); }
    return 0;
}
```

把示例保存为 `hello.candle`，运行 `candlec run hello.candle -- -vn2 烛光`。终端会显示两次问候，消息数单独写入标准错误。查看帮助用 `candlec run hello.candle -- --help`。

## 定义命令

- `app.command("greet", description: "...")` 返回可继续配置的子命令。父级选项既可写在子命令前也可写在子命令后。一个层级可以定义子命令或位置参数。多层子命令将位置参数放在最末级。
- `app.flag("verbose", shortName: "v", negatable: true)` 可通过 `-v`、`--verbose` 和 `--no-verbose` 切换，最后一次生效。`-vvv` 的出现次数为 3。
- `app.option("port", shortName: "p", kind: "int", mandatory: true, env: "PORT")` 声明带值选项。支持 `-p80`、`-p=80`、`-p 80`、`--port=80`、`--port 80`。未提供时依次读取非空环境变量、非空 `defaultValue`。环境变量和默认值均经过相同校验。
- `app.argument("files", multiple: true)` 接收一个或多个位置参数。位置参数默认必填，可用 `mandatory: false` 改为可选。必填项在可选项前，可变长度项放在最后。
- 选项和位置参数都可声明 `kind` 为 `string`、`int`、`double`、`bool`，默认字符串。整数按有符号 64 位解析，浮点数必须有限，布尔值接受大小写不敏感的 true 和 false。`choices: ["text", "binary"]` 进一步限制原始字符串取值。
- 普通选项只允许出现一次，`multiple: true` 开启重复收集。`app.conflicts("quiet", "verbose")` 要求二者不可同时出现。`app.requires("save", "output")` 要求显式传入前者时也显式传入后者。规则使用已声明的完整长名称。
- `-h` 和 `--help` 显示当前命令帮助。配置版本后 `-V` 和 `--version` 显示版本。短名称限一个非数字字符。重复、冲突或无效的参数定义抛出 `MathRangeError`。

## 解析与退出

`parse()` 跳过 `argv()[0]`。单元测试可直接传入不含程序名的参数列表，如 `app.parseArgs(["-n", "-2", "a b"])`。命令定义可多次使用。解析阶段不修改操作系统参数，不输出内容，也不主动终止进程。

| 结果 | 含义 |
|---|---|
| `done`、`message`、`exitCode` | 帮助和版本为 0，用户输入有误为 2。正常解析后 done 为 false |
| `finish()` | 帮助写入 stdout，错误写入 stderr，返回退出码 |
| `command`、`path` | 最末级子命令及完整的子命令名列表，不含程序名 |
| `text(name)`、`integer(name)`、`decimal(name)` | 读取最后一个值，未设置时分别返回空串、0、0.0，可传 `fallback` |
| `flag(name)` | 读取开关或布尔选项，缺省为 false |
| `has(name)`、`count(name)` | 是否由用户显式传入及其次数，不计环境变量和默认值 |
| `all(name)` | 按输入顺序返回所有值的副本 |

`candlec run` 的第一个 `--` 将编译器选项和程序参数分开。程序参数中再遇到独立的 `--` 就停止识别选项。负数和单独的 `-` 可以直接使用。以短横线开头的字符串选项值用 `--name=-text`，显式空值可用 `--name=`。库接收操作系统已经分好的参数，不再次拆分空格或解释 shell 语法。

## 仓库示例与测试

以下命令使用 [cli_demo](../../examples/cli_demo.candle) 和 [solver_cli](../../examples/solver_cli.candle)。后两条求解示例需要[本机 SCIP 9.x](../../pkgs/solver/README.md)。

```powershell
candlec run examples/cli_demo.candle --backend interpreter -- greet -vvn2 --tag=demo "烛 光"
candlec run examples/cli_demo.candle -- greet --help
"来自管道" | candlec run examples/cli_demo.candle -- read
candlec run examples/solver_cli.candle -- solve examples/models/capacity.pip -vt10
candlec run examples/solver_cli.candle -- solve examples/models/capacity.pip -o build/capacity.cip
```

[解析规则回归](../../examples/cli_regression.candle) 覆盖嵌套命令、负数、空值、参数冲突和多次解析。构建 Release 编译器后运行 `python scripts/test-cli.py --offline`，可选 `--with-scip`。脚本在独立工作目录运行两个后端，核对退出码、标准输出、标准错误和模型回读结果。
