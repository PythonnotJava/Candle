# Candle MCP 语法示例 · 机台调度

在 [server.candle](server.candle) 中，五个顶层函数通过 `@register` 和 `@registerWrapper` 注册为工具。安装本机 SCIP 9.x 后即可运行求解。只想试用协议时，先用[无需 SCIP 的示例](../../../examples/mcp_tools.candle)。

[plant.candle](plant.candle) 是独立的业务库。[local.candle](local.candle) 使用已有的 Candle、`docOf()` 和 Sciple 验证同一个调度过程。有 SCIP 9.x 时，可在仓库根目录直接运行。

```sh
candlec run spec/examples/mcp/local.candle
```

## 启动服务

本地客户端可以通过标准输入输出调用服务。

```sh
candlec run spec/examples/mcp/server.candle --mcp --transport stdio
```

另一种部署方式是先构建服务程序，再指定 Streamable HTTP 监听地址和端口。

```powershell
candlec build spec/examples/mcp/server.candle --release --mcp -o plant-server.exe
.\plant-server.exe --transport http --host 127.0.0.1 --port 8080
```

默认 HTTP 路径为 `/mcp`。这两个命令展示同一组工具。普通运行调用 `main()`，MCP 模式走编译器生成的入口，示例里的 `print` 不会写入 stdio 协议流。

## 使用官方客户端验证

[client.mjs](client.mjs) 用官方 TypeScript SDK 调用这五个工具中的建模、求解、修改和释放功能。以下命令从仓库根目录运行，需要 Node.js 20 或更新版本，依赖装在构建目录。

```powershell
New-Item -ItemType Directory -Path build/mcp -Force | Out-Null
candlec build spec/examples/mcp/server.candle --release --mcp -o build/mcp/plant-server.exe
npm install --prefix build/mcp/sdk --ignore-scripts @modelcontextprotocol/client@2.6.0
Copy-Item -LiteralPath spec/examples/mcp/client.mjs -Destination build/mcp/sdk/client.mjs
node build/mcp/sdk/client.mjs build/mcp/plant-server.exe
```

上面的客户端自行启动和关闭 stdio 服务。连接已经启动的 HTTP 服务时，把最后一行改为 `node build/mcp/sdk/client.mjs http://127.0.0.1:8080/mcp`。若服务要求 Bearer 令牌，在客户端进程设置同一 `CANDLE_MCP_TOKEN`。

## Agent 如何使用

下面每个 JSON 对象代表一次独立的 `tools/call` 的 `params`，按行顺序调用。只展示工具参数，省去协议封装。第一步可以单独调用，无需先建模型。

```jsonl
{"name":"estimate_cost","arguments":{"machines":4,"speed":3.75}}
{"name":"create_plant","arguments":{"demand":15.0}}
{"name":"solve_plant","arguments":{"model":"pl_K7wQ"}}
{"name":"set_machines","arguments":{"model":"pl_K7wQ","count":3}}
{"name":"solve_plant","arguments":{"model":"pl_K7wQ","threads":2}}
{"name":"set_machines","arguments":{"model":"pl_K7wQ","count":0}}
{"name":"solve_plant","arguments":{"model":"pl_K7wQ"}}
{"name":"close_plant","arguments":{"model":"pl_K7wQ"}}
```

`pl_K7wQ` 代表第二步返回的示例字符串。真实调用应原样传回服务生成的 ID。三次求解的 `Plan` 结果如下，数值按显示精度舍入。

| 当前设置 | machines | speed | cost |
| --- | ---: | ---: | ---: |
| 自动选择 | 4 | 3.75 | 120.25 |
| 固定 3 台 | 3 | 5.00 | 123.00 |
| 恢复自动 | 4 | 3.75 | 120.25 |

## 使用说明

- `@register` 只注册顶层函数。函数前的 `///` 提供工具说明，`@param` 描述参数，`@return` 描述返回值。省略 `name` 时沿用函数名，省略 `timeout` 时继承服务默认值。超时单位为毫秒。
- `@registerWrapper` 在这个例子中用于直接转发。编译器确认形参名称、类型、返回类型与转发关系一致后，读取 `operatingCost` 的文档。遇到参数变换或组合调用时，用 `@register` 重新说明工具行为，避免沿用错误的说明。
- 传输方式和监听端口统一配置在服务启动命令中。参见 [MCP 指南](../../MCP.md)。
- `Handle<Plant>` 对外是字符串 ID，对内通过 `.value` 取得对象。只保存需求量和固定台数，每次求解重新建立 SCIP 模型。不同 ID 互相独立，带句柄的调用在同一工作进程中串行执行。
- `ttl` 为句柄空闲有效期，单位为毫秒。运行时检查类型和有效期。关闭或过期后再次使用该 ID 会返回工具错误。句柄仅在当前服务进程内有效。共享同一服务的客户端处于同一信任域，请勿把句柄写入公开日志。
- `Plan` 仅作为结构化输出，公开字段生成返回结构。服务只导出五个已标注的函数，类和未标注的库函数不会单独注册。
