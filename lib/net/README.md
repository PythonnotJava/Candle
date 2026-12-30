# Socket 与 WebSocket

用 `import net.socket;` 加载 TCP 和 UDP。WebSocket 单独使用 `import net.websocket;`，见 [WebSocket 用法与限制](WEBSOCKET.md)。这些接口在解释器和原生程序中都可用，采用同步 I/O。应用负责在 `final` 中显式关闭句柄。

## TCP

下面的示例只访问本机，使用系统分配的端口。先完成连接再接受，可以在单线程中运行。

```candle
import net.socket;

int main() {
    ServerSocket listener = ServerSocket.bind("127.0.0.1", 0, timeoutMs: 2000);
    try {
        Socket client = Socket.connect("127.0.0.1", listener.port());
        try {
            Socket server = listener.accept();
            try {
                client.write("你好");
                client.shutdownWrite();
                print(Utf8.decode(server.readExactly(6)));
                server.writeBytes([0, 128, 255]);
                print(client.readExactly(3)[2]);
            } final {
                server.close();
            }
        } final {
            client.close();
        }
    } final {
        listener.close();
    }
    return 0;
}
```

| 方法 | 行为 |
|---|---|
| `ServerSocket.bind(host, port, timeoutMs: 10000)` | 监听地址。端口 0 让系统选取空闲端口 |
| `listener.accept()` | 接受 TCP 连接，返回继承监听超时的 Socket |
| `Socket.connect(host, port, timeoutMs: 10000)` | 连接 IPv4、IPv6 地址或域名 |
| `read(n)` | 最多读取 n 字节。n 为正数时空列表表示对端已结束发送 |
| `readExactly(n)` | 读满 n 字节。遇到提前结束或超时抛出异常，已经读取的部分不会退回 |
| `write(text)`、`writeBytes(bytes)` | 写完全部内容后返回字节数。文本采用 UTF-8，字节列表按低 8 位写入 |
| `setNoDelay(enabled)` | 切换 TCP_NODELAY |
| `shutdownWrite()` | 结束发送，保留读端 |
| `address()`、`port()` | 本地地址与端口 |
| `peerAddress()`、`peerPort()` | 已连接 Socket 的远端地址与端口 |
| `isOpen()`、`close()` | 检查本地句柄、关闭资源。重复关闭安全 |

TCP 是字节流，一次写入可能拆成多次读取，多次写入也可能在一次读取中到达。请先按协议拼好完整消息，再用 `Utf8.decode` 解码。单次读取上限为 16 MiB。独立连接可并发使用，同一个 TCP 连接的读写可以同时进行。同一方向的多次操作按获取锁的顺序执行。

## UDP

```candle
import net.socket;

int main() {
    UdpSocket receiver = UdpSocket.bind("127.0.0.1", 0, timeoutMs: 2000);
    UdpSocket sender = UdpSocket.bind("127.0.0.1", 0);
    try {
        sender.sendTo(receiver.address(), receiver.port(), Utf8.encode("烛"));
        Datagram packet = receiver.receive();
        print(packet.text());
        print(packet.data.length);
    } final {
        sender.close();
        receiver.close();
    }
    return 0;
}
```

`receive()` 每次返回一个数据报，保留源地址 `address`、源端口 `port` 和完整字节列表 `data`。空数据报是有效消息。`sendTo(host, port, bytes)` 返回发送字节数。UDP 不保证顺序或送达。

## 错误、等待与测试

Socket、ServerSocket 和 UdpSocket 的 `setTimeout(ms)` 设置后续等待，默认 10000 毫秒。0 表示无限等待，负数无效。TCP 使用系统单次读写超时，读满或写完涉及多次系统调用时总耗时可能超过设定值。域名解析和等待同方向的锁也可能额外耗时。操作失败会抛出 `SocketException`，可用 `e.timedOut` 区分超时，用 `e.message` 查看原因。

在仓库根目录执行 `python scripts/test-network.py --offline` 可构建并运行 [Socket 示例](../../examples/socket_demo.candle) 和 [WebSocket 示例](../../examples/websocket_demo.candle)，覆盖两种后端的全部客户端与服务端组合。首次安装依赖时可省略 `--offline`。测试只使用本机回环地址。
