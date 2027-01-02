# Candle HTTP 服务端

`import http;` 或 `import http.server;` 可加载服务端。HTTP 协议处理和路由用 Candle 实现，传输层复用 `net.socket`。本机运行无需 Python、curl 或第三方包。浏览器中的 WebAssembly 不能监听本机端口。

## 运行示例

在 SDK 根目录执行 `candle run lib/http/examples/local_server.candle`，打开 [本机示例](http://127.0.0.1:8080/)。页面提供 JSON 链接、表单回显和每 400 毫秒更新一次的事件流。按 Ctrl+C 结束示例。

```candle
import http;

int main() {
    HttpServer app = HttpServer.bind("127.0.0.1", 8080);
    app.router.get("/hello/:name", lambda (HttpContext c) {
        c.response.json(Json.object(["hello"], [c.request.param("name")]));
    });
    try { app.serve(workers: 4); }
    final { app.close(); }
    return 0;
}
```

端口填 `0` 时由系统分配，用 `app.port()` 读取。示例只绑定回环地址。服务端提供明文 HTTP/1.0、HTTP/1.1，公网部署需另行配置 TLS 和访问控制。

## 路由和中间件

在 `serve()` 前完成注册。处理函数类型为 `void Function(HttpContext)`，返回时自动结束响应。不要把上下文保留到后台任务中。

- `router.get`、`post`、`put`、`patch`、`delete`、`head`、`options` 接受路径和处理函数。自定义方法使用 `router.on("METHOD", path, handler)`。
- `/users/:id` 匹配单个非空路径段。匹配当前方法的路由中，固定段更多的优先，同级按注册顺序。没有显式 HEAD 时回退到 GET，并抑制正文。
- 路由不存在返回 404，方法不匹配返回 405 和 Allow。支持自动 OPTIONS。跨域策略由应用设置。
- `router.use` 按注册顺序在路由处理函数前执行，可以读取已匹配的参数。发送响应会提前终止后续中间件与处理函数。此时请求体已读入内存。

```candle
HttpRouter router = app.router;
router.use(lambda (HttpContext c) {
    c.response.headers.set("X-Content-Type-Options", "nosniff");
});
router.post("/echo", lambda (HttpContext c) {
    c.response.bytes(c.request.bytes());
});
router.post("/upload", lambda (HttpContext c) {
    List<HttpPart> parts = c.request.multipart();
    c.response.text(parts.length.toString());
});
```

## 请求与响应

| 需求 | 接口 |
| --- | --- |
| 原始请求与路径 | `request.method`、`target`、`path`、`version`、`remoteAddress`、`remotePort`。路径只做一次 UTF-8 百分号解码 |
| 参数与消息头 | `request.param("name")`、`query.get("q")`、`query.all("tag")`、`header("Content-Type")`、`headers.all("X-Tag")`、`trailers` |
| 表单与上传 | `request.form()` 解析 URL 编码表单，`multipart()` 解析 multipart/form-data。每个 `HttpPart` 有 `name`、`filename`、`headers`、`contentType()`、`bytes()`、`text()` 和 `saveAs(path)` |
| 正文 | `request.bytes()` 返回整数列表，`text()` 解码 UTF-8，`rawBody` 每个字符表示一个字节。JSON 使用 `Json.parse(request.text())` |
| Cookie | `request.cookies.get("theme")` 和 `response.cookie(HttpCookie("theme", "light"))`。默认 Path=/、HttpOnly、SameSite=Lax。HTTPS 场景设置 `secure = true` |
| 响应 | 先设置 `statusCode` 和 `headers`，再调用 `text`、`html`、`json`、`bytes`、`raw`、`empty` 或 `redirect`。JSON 接口接收已序列化的字符串 |

字段的 `get` 返回第一个值，缺失时默认返回空串，用 `has` 区分缺失与空值。头名称忽略大小写，查询键与表单键区分大小写。`headers.add` 追加重复行，`set` 替换同名行。Content-Length、Transfer-Encoding 和连接复用由服务端统一控制。

上传时由应用生成本地存储路径。不要将客户端提供的 `filename` 拼进保存路径。上传目录与静态目录应分开。

## 静态文件和流式响应

```candle
router.mount("/assets", "public");
router.get("/events", lambda (HttpContext c) {
    HttpServerResponse out = c.response;
    out.event("first\nsecond", event: "progress", id: "1", retry: 3000);
    out.event("done");
});
```

静态目录须事先存在，路径相对进程工作目录。动态路由优先，多个挂载点选最长前缀。目录以 `/` 结尾时读取 `index.html`，不列目录。支持 WASM 等常见 MIME、HEAD、弱 ETag、If-None-Match 以及单段字节 Range。多段 Range 或带 If-Range 时回退到完整响应。默认每个文件最多 16 MiB，可用 `maxFileBytes` 调整。当前 `Fs.readBytes` 会整文件读取，范围请求也受此上限约束。

静态目录通过 [mime](../mime/README.md) 按文件名推断类型，对 `text/*` 附加 UTF-8 字符集。要覆盖某个目录的映射，在文件开头加上 `import mime;`，然后在启动服务前配置该挂载点。

```candle
MimeRegistry types = MimeRegistry();
types.register("demo", "application/x-demo");
router.mount("/samples", "samples", registry: types);
```

只挂载可信、只读的公开目录。服务端拒绝点路径、隐藏路径段、编码斜线和 Windows 保留设备名等。现有 Fs 接口没有禁止跟随链接的打开方式，目录内不得包含指向私有文件的符号链接或目录联接。

`response.write` 和 `writeBytes` 立即写入，指定类型可先调用 `startStream(contentType: "...")`。HTTP/1.1 使用 chunked，HTTP/1.0 以关闭连接表示结束。首次 `event` 自动设置 SSE 响应头。处理函数返回时自动调用 `finish()`。发送前的未处理应用异常返回 500，发送后遇错会中断连接。

## 资源与并发

| `HttpServer.bind` 参数 | 默认值 | 作用 |
| --- | ---: | --- |
| `timeoutMs` | 10000 | 每次读取请求的总时限及套接字写超时，单位为毫秒 |
| `maxHeaderBytes` | 32768 | 请求行和头部总字节上限，尾部字段另计同一上限 |
| `maxBodyBytes` | 8388608 | 请求体字节上限，分块传输也按累计大小限制 |
| `maxRequestsPerConnection` | 1 | 设大于 1 才允许连接复用，达到上限后关闭 |

每个请求最多 128 个头部字段，查询或 URL 编码表单最多 512 项，上传默认最多 128 个部分。请求体在分发前缓冲，按并发数规划内存。

`serve()` 默认单工作线程。原生模式下 `serve(workers: 4)` 使用 `Parallel.forRange`，并发数受运行时可用线程数限制。解释器串行执行。每条连接、空闲的持久连接和正在输出的 SSE 各占用一个工作线程。共享可变状态要自行同步。`stop()` 通知工作线程停止接收新请求，已有处理函数返回后用 `close()` 释放监听端口。`serveOnce()` 用于只接收一条连接的场景。

## 回归测试

从 SDK 根目录执行。测试只使用系统分配的回环端口。

```powershell
candle run lib/http/tests/server.candle
candle run lib/http/tests/server.candle --backend interpreter
```
