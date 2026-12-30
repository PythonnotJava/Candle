# Candle 项目命令

`candle.exe` 和 `candlec.exe` 位于 SDK 的同一个 `bin` 目录。只使用标准库和本地源文件的项目可以省略 `SKILL.md`。需要清单时，在项目根目录运行 `candle init`。

## 生成 SKILL.md

```powershell
$Candle = 'D:\SDK\Candle\bin\candle.exe'
& $Candle init --dry-run
& $Candle init --description "解析 CSV 表格并生成统计报告。"
```

`init` 默认使用当前目录，也可指定已有项目目录，如 `candle init ./my_tool`。工具写入大写文件名 `SKILL.md`，已有同名文件会保留，包括大小写不同的文件。使用 `--dry-run` 只预览生成结果。

- 默认从目录名生成 Skill 名和 Candle 包名。例如 `my_tool` 对应 `name: my-tool` 和 `package: my_tool`。可用 `--name`、`--package`、`--description` 自定义。SDK 约束默认为当前版本的兼容范围，也可使用 `--sdk ">=0.1.2 <0.2.0"`。
- 扫描项目内的 Candle 源文件，包括示例和测试。清单仅列出直接依赖。已安装的发行包或有稳定 Git 标签的干净工作区会写入精确版本，开发中的包使用本地路径，跨盘时使用绝对路径。没有第三方依赖时省略 `dependencies`。
- 若导入尚未安装，可用 `--no-deps` 先生成基础字段和目录索引，再按[模板](../../grammar_template/pkgs/README.md)补充依赖。生成器不猜测平台、原生库或 MCP 设置。
- 目录树跳过隐藏项、构建产物、符号链接和目录联接，不进入独立子项目。生成前请用预览确认待分发的文件名和依赖路径。

## 检查和运行

```powershell
# 在项目目录，默认入口为 main.candle
$Candle = 'D:\SDK\Candle\bin\candle.exe'
& $Candle deps
& $Candle check
& $Candle run
& $Candle build --release

# 自定义入口或目标
& $Candle run src/main.candle --backend interpreter -- input.txt
& $Candle deps src/main.candle --target web
& $Candle build src/main.candle --target web -o build/site
```

| 命令 | 行为 |
|---|---|
| `deps` | 解析当前入口的导入关系，核对清单，列出已解析的包和路径。提示根清单中当前入口没有使用的依赖 |
| `check` | 核对依赖后调用 `candlec check` 检查源码和类型 |
| `run` | 核对通过后调用 `candlec run`，保留终端输入、输出、程序参数和退出码 |
| `build` | 核对通过后调用 `candlec build`，支持原生、Web 和 Wasm 目标 |

## 核对规则

- 从入口向上寻找最近的 `SKILL.md`，到 Git 仓库或包根目录为止。省略入口时从当前目录查找。已有清单会校验格式、SDK 版本、目标平台以及声明的依赖。
- 复用 Candle 的模块加载器，按实际文件区分本地模块、标准库和第三方包。Web 和 Wasm 使用浏览器适配文件。每个包负责声明自己的直接依赖。没有第三方依赖的本地包可以省略清单。
- 路径相对声明该依赖的清单所在目录。包目录名应与导入名一致，并包含 `lib/`。路径依赖优先，随后使用 `CANDLE_LIB`，未设置时使用 SDK 的 `pkgs/`。搜索目录仅在本次调用中生效。命中另一份同名包时报告实际路径和预期路径。
- 没有 Git 目录的发行包可在 `metadata.version` 声明版本，例如 `"0.1.0"`。Git 工作区仍以当前提交上的 `v1.2.3` 或 `1.2.3` 标签为准。`^any` 要求稳定版本。Git 来源核对 `origin` 和当前提交对应的标签或提交号。版本或 Git 依赖的 `lib/` 和 `SKILL.md` 有本地变更时，改用路径依赖进行开发。
- `native` 检查当前平台和架构对应的文件是否存在，实际链接仍遵循编译器的原生库规则。`mcp` 检查入口文件和传输类型。配置入口后可用 `candle check --mcp` 检查工具函数，`candle run --mcp` 才会启动服务。
- 依赖检查失败时返回非零退出码，不启动项目。只有显式执行 `init` 才会新建清单。校验不会改写清单、安装包、切换 Git 版本或修改系统环境变量。直接调用 `candlec` 保持原行为。独立检查会额外解析一次导入图，未改变生成程序的运行时。

## 从 SDK 源码构建和验证

在 SDK 根目录执行。构建脚本使用独立的 Cargo 工作区和锁文件，安装时只复制 `bin/candle.exe`。更新编译器的模块加载规则后，建议重新构建这个工具。

```powershell
.\tools\candle\build.ps1
cargo test --manifest-path tools/candle/Cargo.toml --target-dir target/candle --locked
.\tools\candle\test.ps1
```

集成测试使用本机 Git、Windows x64 SDK、`pkgs/skill_parser` 和语法示例，在 `build/candle-tests/` 创建独立测试项目，不访问网络。
