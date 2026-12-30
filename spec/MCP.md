# Candle MCP 工具服务

Candle 可以从入口文件中的顶层函数生成 [MCP 2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28/changelog) 工具服务。支持 `server/discover`、`tools/list` 和 `tools/call`。协议版本和客户端能力随每条请求传递，无须初始化握手。客户端必须支持这一版协议。

## 第一个工具

将以下内容保存为 `add.candle`。简单工具只需函数和注释，无需导入库或编写 `main()`。

```candle
/// 计算两个整数的和。
/// @param a 第一个整数
/// @param b 第二个整数
/// @return 两数之和
@register(timeout: 1000)
int add(int a, int b) => a + b;
```

```sh
candlec check add.candle --mcp
candlec run add.candle --mcp --transport stdio
```

标准输入输出模式会等待客户端逐行发送 UTF-8 JSON-RPC。可粘贴这一整行直接调用，结果中的 `structuredContent` 为 `42`。

```json
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}},"name":"add","arguments":{"a":20,"b":22}}}
```

以下命令均使用仓库中的[完整示例](../examples/mcp_tools.candle)。它还演示了结构化输入输出、默认参数和进度。

```powershell
candlec run examples/mcp_tools.candle
candlec run examples/mcp_tools.candle --backend interpreter --mcp
candlec build examples/mcp_tools.candle --release --mcp -o readings.exe
.\readings.exe --transport http --host 127.0.0.1 --port 8080
```

普通运行执行原有 `main()`。服务模式跳过本地入口，只有入口文件显式注册的工具可用。未指定输出名时，构建服务会为产物添加 `-mcp` 后缀。发布版可执行文件直接运行，无需再启动编译器。使用 Sciple 等外部组件时仍要提供其运行依赖。

## 注册函数

| 写法 | 效果 |
| --- | --- |
| `@register()` | 沿用函数名，使用函数前紧贴的 `///` 作为说明 |
| `@register(name: "add", timeout: 1000)` | 指定公开名称和单次执行时限，单位为毫秒 |
| `@registerWrapper(name: "estimate_cost")` | 从被直接转发的函数继承文档，原函数可以来自另一个模块 |

名称允许 1 到 128 个 ASCII 字母、数字、下划线、点或连字符，同一服务内必须唯一。所有工具都需要非空说明。`@param` 和 `@return` 会进入 JSON Schema。形参自己带有 `///` 时，优先使用形参的文档。包装函数必须按声明顺序原样传递同名同类型的参数，返回类型必须一致。改写参数、进行额外计算或组合调用时，用 `@register` 重新说明行为。

```candle
import plant;

@registerWrapper(name: "estimate_cost", timeout: 1000)
double estimateCost(int machines, double speed) => operatingCost(machines, speed);
```

仅支持同步、非泛型的顶层工具函数。不能将类、成员方法或 `main` 直接注册成工具。函数内部可使用已有类、泛型和并行计算。服务协议及端口由启动参数决定。

## 类型和错误

| Candle 声明 | 客户端数据 |
| --- | --- |
| `int`、`double`、`bool`、`String` | 有符号 64 位整数、有限数值、布尔值、字符串 |
| `T?` | 对应数据或 `null` |
| `List<T>` | 数组，可嵌套 |
| 普通数据类 | 公开实例字段组成的 JSON 对象，不包含静态字段、getter 和私有字段 |
| `Handle<T>` | 由服务器生成的随机字符串 ID |
| `void` | 成功时返回空内容列表，无结构化值 |

作为输入的数据类需提供一个公开无名构造函数，按声明顺序使用 `this.field` 接收全部公开实例字段。暂不支持继承、递归数据结构或任意泛型数据类。默认参数必须使用字面量。没有默认值的参数必须提供，可空参数也遵守此规则。多传参数、缺少参数、类型错误、句柄失效或业务异常会返回 `isError: true`。未知工具和协议格式错误通过 JSON-RPC 错误报告。非空返回类型提供 `outputSchema`、`structuredContent` 及文本结果。

## 跨调用状态

使用 [mcp 标准库](../lib/mcp/mcp.candle) 的 `Handle<T>`。下面三个函数可以放在同一文件中。

```candle
import mcp;

class Counter {
    int value = 0;
}

/// 创建一个空闲十分钟后过期的计数器。
@register()
Handle<Counter> createCounter() {
    return Handle<Counter>(Counter(), ttl: 600000);
}

/// 增加计数。
/// @param counter createCounter 返回的 ID
/// @param step 本次增量
@register()
int increment(Handle<Counter> counter, {int step = 1}) {
    counter.value.value += step;
    return counter.value.value;
}

/// 关闭计数器。
@register()
void closeCounter(Handle<Counter> counter) {
    counter.close();
}
```

客户端将创建工具的返回值作为后续调用的普通参数传回。句柄默认空闲 30 分钟后过期，`ttl` 单位为毫秒。读取时检查类型、有效期和关闭状态，后续调用清理失效条目。每种句柄最多保留 4096 个实例。带句柄的调用共享一个串行工作进程，超时、运行中取消、崩溃或服务重启后，该进程中的全部句柄需要重新创建。普通工具使用独立的工作进程，HTTP 下按需最多启动四个。持久化状态请保存到应用自己的存储中。

参见[机台调度案例](examples/mcp/README.md)，客户端可以创建模型、修改约束并再次求解。

## 传输、进度与取消

- 默认使用 [stdio](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/stdio)。工具的普通打印输出转到标准错误。客户端可以发送 `notifications/cancelled`，在 `params.requestId` 中指定要取消的请求。
- [Streamable HTTP](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/streamable-http) 使用单个 `POST /mcp`。默认监听 `127.0.0.1:8080`，传 `--port 0` 可自动分配端口，地址会写入标准错误。单次输入上限 1 MiB。未提供旧式 `initialize`、独立 SSE 端点、协议会话或 GET 长连接。
- 用 `--timeout 30000` 设置默认执行时限，默认 30 秒，允许 1 到 86400000 毫秒。工具注解中的时限优先。超时或取消会终止正在执行的工作进程，外部写入等已发生的副作用不会回滚。
- 进度通过 `Mcp.progress(当前值, 总量, "消息")` 发送。客户端在 `params._meta.progressToken` 提供令牌后，递增进度才会转发。HTTP 在有进度时以本次 POST 的 SSE 响应流发送通知及最终结果。关闭该响应流即可取消。没有进度时服务返回普通 JSON。

PowerShell 可用下面的请求查看 HTTP 工具清单。调用工具时把 `Mcp-Method` 和正文的 `method` 都改为 `tools/call`，同时设置 `Mcp-Name`，值与 `params.name` 一致，并填写 `params.arguments`。

```powershell
$headers = @{
    Accept = "application/json, text/event-stream"
    "MCP-Protocol-Version" = "2026-07-28"
    "Mcp-Method" = "tools/list"
}
$body = '{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}}}'
Invoke-RestMethod http://127.0.0.1:8080/mcp -Method Post -Headers $headers -ContentType application/json -Body $body
```

## 部署边界

HTTP 支持通过环境变量 `CANDLE_MCP_TOKEN` 配置单个 Bearer 令牌。绑定非回环地址必须配置它。只在受信任的环境运行，远程访问需另外配置 TLS、访问控制与限流。客户端共享同一服务的访问权限，服务没有多租户隔离、独立用户身份或 OAuth 授权服务器。句柄需要保密。工具拥有服务进程的系统权限，工作进程只提供输入输出和故障隔离。

当前服务只声明工具能力。客户端需支持 2026-07-28 协议。可使用 `python scripts/test-mcp.py --offline` 运行协议回归，加 `--with-scip` 验证求解器案例。
