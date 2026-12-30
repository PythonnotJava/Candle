# Candle 包清单模板

**普通项目只用本地文件和标准库时，可以完全省略 `SKILL.md`。** 需要清单时，在项目根目录运行 `candle init` 自动生成必要字段、直接依赖和目录索引。`candle init --dry-run` 可预览，已有清单不会被覆盖。更多选项见[生成命令说明](../../tools/candle/README.md)。

手动填写时，把 [SKILL.md.templ](SKILL.md.templ) 复制到项目根目录，改名为 `SKILL.md`。应用和库共用同一种写法。可以对照 [最小示例](SKILL.md) 和 [Grandeur Vitality 示例](candle-grandeur-vitality/SKILL.md) 填写。

1. 替换 `{{skill_name}}`、`{{description}}`、`{{package}}` 和 `{{sdk}}`，保留 YAML 双引号。
2. 按需填写作者、仓库、主页和平台。把 `pkg_name1` 到 `pkg_name7` 的示例换成项目实际依赖。没有第三方依赖时可省略整个 `dependencies`，也可写 `dependencies: {}`。
3. 用项目的多行目录树替换 `{{directory_tree}}`。保留两端的 HTML 注释，便于将来只更新索引。

## 最小清单

```yaml
---
name: candle-my-tool
description: "需要把本地图片转换成 PNG 时使用。"
metadata:
  format: "1"
  package: "my_tool"
  sdk: ">=0.1.2 <0.2.0"
  dependencies:
    image: ^0.1.0
---
```

`name` 与 Skill 分发目录同名，使用小写字母、数字和单个连字符。`package` 保留 Candle 的导入名，例如 `import my_tool;`。`description` 说明功能和适用场景。顶层还可填写 `license` 与 `compatibility`。

| `metadata` 字段 | 用途 |
|---|---|
| `format` | 必填。清单语法格式，当前为字符串 `"1"` |
| `package` | 必填。Candle 包名 |
| `sdk` | 必填。兼容的 Candle SDK 版本范围，标准库随 SDK 一起约束 |
| `version` | 可选。分发给其他项目使用的库可标注自身版本，如 `"0.1.0"` |
| `author`、`repository`、`homepage` | 作者、源码仓库、项目主页 |
| `target` | 支持的平台列表，如 `[windows, web]`。省略表示未声明限制 |
| `dependencies` | 直接使用的第三方包名到版本约束或来源的映射 |
| `native` | 平台和架构到静态库路径的映射 |
| `mcp` | MCP 工具入口与默认传输方式 |

普通项目无需填写自身版本，`candle init` 默认省略该字段。安装的发行包没有 Git 目录时，`candle` 从 `metadata.version` 读取发布版本。Git 工作区使用当前提交的标签核对版本。尚未打标签的开发包使用本地路径。

## 依赖写法

每个包名只能出现一次。`import vitality.scene;` 只需声明 `vitality`。本包子模块和 `typed_data` 等标准库省略。

| 值 | 含义 |
|---|---|
| `"1.2.3"` | 精确版本 |
| `">=0.1.1 <0.2.0"` | 同时满足两个条件，也可只写一个上限或下限 |
| `^1.2.0` 或 `"^1.2.0"` | `>=1.2.0 <2.0.0` |
| `^0.1.3` | `>=0.1.3 <0.2.0` |
| `^any` | 任意稳定版本 |
| `"../vitality"` | 相对当前清单的本地包根目录。建议用 `./` 或 `../` 开头 |
| `"git:https://github.com/OWNER/REPO.git#v1.2.3"` | 指定 Git 标签或提交 |

## 原生库与 MCP

两个区块独立可选。以下片段可合并到已有的 `metadata` 中。

```yaml
metadata:
  target:
    - windows
  native:
    windows-x64: "bin/my_tool.lib"
  mcp:
    entry: "tools/mcp.candle"
    transport: stdio
```

- `native` 可填写单个静态库路径，也可以用 `default`、`interpreter` 和 `resource` 分别配置链接时静态库、解释器插件和 Windows 资源。路径相对包根目录。纯 Candle 项目省略该区块。见[原生构建指南](../../spec/NATIVE_BUILD.md)。
- `mcp` 的存在表示项目提供工具入口。省略整个区块表示未声明服务。仅提供 MCP 的项目可以只写 `mcp`，不用声明原生库。
- `entry` 是相对包根目录的 Candle 源文件。当前编译器查找入口文件中直接声明的 `@register` 或 `@registerWrapper` 函数。可参考 [mcp_tools.candle](../symbol/mcp_tools.candle)。
- `transport` 可省略，默认 `stdio`，也可写 `http`。主机、端口和默认超时留给启动命令配置。读取清单不会启动服务。

## 验证

在本目录运行以下命令。第一条只核对依赖，第二条还会检查语言和类型。运行和构建时都会自动核对依赖，无需先手动执行前两条。

```powershell
& ..\..\bin\candle.exe deps
& ..\..\bin\candle.exe check
& ..\..\bin\candle.exe run --backend interpreter
& ..\..\bin\candle.exe run --backend interpreter -- candle-grandeur-vitality/SKILL.md
& ..\..\bin\candle.exe check ../symbol/mcp_tools.candle --mcp
```

[独立命令说明](../../tools/candle/README.md) 介绍如何定位清单和校验路径、版本与目标平台。直接使用 `candlec` 会跳过清单检查。[读取示例](main.candle) 使用 `skill_parser` 和 YAML 标准库展示清单内容。

[Agent Skills 规范](https://agentskills.io/specification) 要求 `metadata` 的值为字符串。此提案使用了列表和映射，直接分发给严格校验的客户端可能被拒绝。将来导出通用 Skill 时，可把复合值序列化为字符串，保留项目里的嵌套写法。
