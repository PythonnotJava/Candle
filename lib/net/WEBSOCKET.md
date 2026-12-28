# WebSocket

通过 `import net.websocket;` 使用。解释器和原生程序都可以充当客户端或服务端。

## 回环示例

在两个 PowerShell 终端中使用同一端口。先在项目根目录编译并启动服务端，然后在 10 秒内从另一个终端启动客户端。

```powershell
target/debug/candlec.exe build examples/websocket_demo.candle -o build/websocket_demo.exe
$env:CANDLE_WS_PORT = "18765"
$env:CANDLE_WS_ROLE = "server"
build/websocket_demo.exe
```

```powershell
$env:CANDLE_WS_PORT = "18765"
$env:CANDLE_WS_ROLE = "client"
target/debug/candlec.exe run examples/websocket_demo.candle --backend interpreter
```

服务端输出 `websocket-server-ok`，客户端输出 `websocket-client-ok`。示例验证 UTF-8 文本、二进制字节、自动和主动 pong 以及关闭原因。自动化测试可将服务端的 `CANDLE_WS_PORT` 设为 `0`，并用 `CANDLE_WS_READY` 指定写入实际端口的文件。

## 收发与错误处理

```candle
import net.websocket;

int main() {
    WebSocket ws = WebSocket.connect("ws://127.0.0.1:18765/echo", timeoutMs: 3000);
    if (!ws.isOpen()) {
        print(ws.lastError);
        return 1;
    }
    try {
        if (!ws.sendText("hello")) {
            print(ws.lastError);
            return 2;
        }
        WebSocketMessage message = ws.receive();
        if (message.kind == "text") {
            print(message.text);
        } else if (message.kind == "error" || message.kind == "timeout") {
            print(ws.lastError);
            return 3;
        }
    } final {
        ws.close();
    }
    return 0;
}
```

上面的客户端适用于普通文本回显服务。仓库的双端示例使用自己的交互顺序，需配套运行。

- `WebSocket.connect(url)` 支持 `ws://` 和 `wss://`。后者用 rustls 和内置 WebPKI 根证书校验证书链及主机名。没有关闭证书验证的选项。
- `WebSocketServer.bind("127.0.0.1", 0)` 在本机监听明文 WebSocket。用 `server.port()` 获取端口，用 `server.accept()` 等待一条连接。关闭监听器不会关闭已返回的连接。
- 创建或握手失败时，返回对象的 `isOpen()` 为 false。检查 `lastError` 获取原因。监听器接受失败后仍可重试。每次操作会更新错误状态，应在下一次操作前读取。
- `sendText(String)`、`sendBinary(List<int>)`、`ping(List<int>)`、`pong(List<int>)` 和 `close()` 返回布尔值。二进制及控制帧应传入 0 到 255 的整数。ping 和 pong 最多 125 字节。
- 使用 `close(code: 1000, reason: "done")` 发送关闭帧。原因最多 123 个 UTF-8 字节。关闭调用发送后释放本地连接，不等待对端确认。重复关闭安全。使用完毕要在 `final` 块中显式关闭连接和监听器。丢弃变量不会自动回收仍在注册表中的句柄。

| `receive().kind` | 可读取的消息字段 |
| --- | --- |
| `text` | `text` 保存 UTF-8 文本 |
| `binary` | `bytes` 保存原始字节 |
| `ping`、`pong` | `bytes` 保存载荷。收到 ping 时会自动发送 pong |
| `close` | `code` 和 `text` 保存关闭码与原因。没有关闭码时为 0 |
| `timeout` | 连接仍可用，可重试 |
| `error` | 在连接的 `lastError` 中读取错误信息 |

## 超时、大小和并发

`connect` 和 `bind` 都接受命名参数 `timeoutMs`、`maxFrameBytes`，默认分别为 5000 和 1048576，两者必须为正数。服务端接受的连接继承这两个设置。限制同时用于单帧和重组后的完整消息。超出限制的本地发送会失败，接收超限消息会关闭连接。

每次网络操作使用独立的截止时间。接受连接的等待时间和握手共用一次预算。系统同步 DNS 解析和等待同一连接的其他操作时可能超过设定时长。关闭监听器会中止等待中的 accept。若已经开始握手，则最多等到握手结束或超时。

不同连接可并行处理。同一连接的收发和关闭按顺序执行，在阻塞读取期间调用关闭可能需要等待本次读取结束。原生程序可在至少两个可用工作线程上使用不同的 `parallel` 区段运行同进程的客户端和服务端。解释器串行执行区段，演示回环时请使用两个进程。
