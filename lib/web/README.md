# Candle Web

在 Candle 中用 `import web;` 操作浏览器。浏览器负责 DOM、绘制和网络请求，Candle 代码编译成 WebAssembly。

## 运行第一个页面

带独立 Web 后端的 Candle SDK 已包含浏览器运行时。编译应用只需 `candlec`，无需另装 Emscripten。`import web;` 适用于 `--target web`。独立的 `--target wasm` 模块没有浏览器 DOM。以下命令在 Windows 的项目根目录运行，Python 仅用于本地预览。

```powershell
bin\candlec.exe build examples/web/dom.candle --target web --release -o build/web-dom
python scripts/serve-web.py build/web-dom --port 8080
```

打开 [http://127.0.0.1:8080/](http://127.0.0.1:8080/)。页面上的按钮会更新点击次数，浏览器本地存储中同步写入 `candle.clicks`。部署时复制整个输出目录，通过 HTTP 或 HTTPS 加载。

- [DOM、Canvas、点击计数和定时器](../../examples/web/dom.candle)
- [用 async 和 await 读取当前页面](../../examples/web/dom_fetch.candle)
- [通过 Fetch 解析带 64 位整数的 JSON](../../examples/web/dom_json.candle)
- [二进制响应、分块迭代和取消](../../examples/web/dom_bytes.candle)
- [读写浏览器私有文件和下载](../../examples/web/dom_files.candle)
- [选择并上传本地文件](../../examples/web/dom_upload.candle) 需要同源的 `POST /binary`。
- [WebSocket 文本和二进制消息](../../examples/web/dom_socket.candle) 需要同源的 `/echo` 回显服务。
- [直接传函数、接收进度和处理图片切片](../../examples/web/compute_typed.candle)
- [无弹窗检测浏览器能力](../../examples/web/capabilities.candle)
- [WebGPU 计算示例](../../examples/web/gpu.candle)
- [独立 Worker 中的并行求和](../../examples/web/compute.candle) 需要 `--export sumRange,keepInt`。
- [浏览器自检程序](../../examples/web/dom_checks.candle) 成功时打印 `dom-checks-ok` 并返回 0。

## 与宿主页交换数据

JavaScript 用 `window.Candle.register("uppercase", async s => s.toUpperCase())` 注册函数。若入口立即使用它，请在 `candle:init` 事件中注册。Candle 用 `String text = await Web.invoke("uppercase", "Candle");` 等待返回值。回调只接收和返回字符串，也可以返回 Promise，错误以 `StateError` 传回。注册时返回的函数可以撤销该注册。

宿主页也可直接调用通过 `--export` 导出的 Candle 数值函数。完整示例见 [Web 编译、互调与部署](../../spec/WEB.md)。

## DOM 与事件

```candle
import web;

int main() {
    Element input = document.createElement("input").setAttribute("id", "name");
    Element label = document.createElement("output").setText("请输入名字");
    document.body.append(input);
    document.body.append(label);

    input.on("input", lambda (WebEvent event) {
        label.setText("你好，" + event.value);
    });
    input.focus();
    return 0;
}
```

`main` 返回后浏览器继续分发事件。`setText` 按普通文本处理内容。`setStyle` 接受 `background-color` 等 CSS 属性名。可通过 `text`、`value`、`id` 读取当前值。

- `document.getElementById("name")` 和 `document.querySelector("#name")` 在没有匹配元素时返回 `null`。
- `document.requireElementById("name")` 和 `document.requireSelector("#name")` 适合页面中必须存在的元素。缺少元素时抛出 `StateError`，消息中包含对应的 ID 或选择器。
- `click()` 触发元素默认点击行为。`onClick` 接收 `MouseEvent`，支持 `clientX`、`clientY`、`offsetX`、`offsetY` 和 `button`。在回调执行时可以调用 `preventDefault()` 和 `stopPropagation()`。
- `on` 和 `onClick` 可以传入 `once:true`。持久监听器会保留捕获的变量。保存返回的 `WebSubscription`，调用 `cancel()` 取消，或用 `active()` 查询。`remove()` 会注销整棵子树的 Candle 监听器。`clear()` 和 `setText()` 仅注销被移除的后代节点的监听器。直接从外部脚本删除节点时请主动取消订阅。

## 定时器、存储和绘制

```candle
import web;

int main() {
    Canvas2D canvas = Canvas2D.create(320, 120);
    document.body.append(canvas.element);
    Web.requestAnimationFrame(lambda (double timestamp) {
        canvas.setFillStyle("#168162");
        canvas.fillRect(16.0, 24.0, 180.0, 32.0);
        canvas.setFont("16px sans-serif");
        canvas.fillText("Candle", 16.0, 82.0);
    });
    return 0;
}
```

`Canvas2D(document.requireSelector("canvas"))` 绑定已有画布。可使用路径、圆弧、二次贝塞尔曲线、文字、变换及绘图状态栈。尺寸使用画布像素，可借助 `Web.devicePixelRatio()` 调整高分屏的绘制比例。

`Web.setTimeout` 与 `Web.setInterval` 第一个参数为毫秒数，第二个参数为无参回调。它们和 `Web.requestAnimationFrame` 都返回 `WebSubscription`。动画帧为单次回调，连续绘制时需要再次申请下一帧。

`Web.localStorage` 和 `Web.sessionStorage` 提供 `getItem`、`setItem`、`removeItem` 与 `clear`。值为字符串，缺失的键返回 `null`。浏览器拒绝存储或空间不足时可捕获 `StateError`。

## Fetch 与 JSON

```candle
import web;

Future<int> main() async {
    try {
        WebResponse response = await Fetch.get("data:application/json,%7B%22id%22%3A42%7D",
            timeoutMs:5000);
        if (!response.ok) { return response.status; }
        JsonDoc doc = Json.parse(response.text());
        if (!doc.valid()) { return 1; }
        try {
            print(doc.number("id"));
        } final {
            doc.release();
        }
        return 0;
    } catch (WebError error) {
        print(error.message);
        return 2;
    }
}
```

- `Fetch.get(url)`、`Fetch.post(url, body)` 与 `Fetch.request(method, url)` 返回 `Future<WebResponse>`。`text()` 按 UTF-8 解码并缓存字符串。`bytes()` 每次返回一份独立的 `Uint8List`，保留原始 BOM、零字节和不合法的 UTF-8 序列。
- 可传 `headers:WebHeaders().set("Accept", "application/json")`，POST 发送 JSON 时设置 `contentType:"application/json"`。请求遵循浏览器的同源、CORS 和 Cookie 规则。
- HTTP 404 等会返回正常响应。检查 `ok`、`status` 和 `header("content-type")`。传输失败或超时会抛出 `WebError`。`timeoutMs:0` 表示不额外设置超时。
- 需要取消请求时使用 `Fetch.send(method, url, callback)` 并保存返回的订阅。调用 `cancel()` 会中止请求并跳过回调。回调收到 `status == 0` 时可从 `error` 读取失败原因。
- `Json.parse` 保留有符号 64 位整数的精度。根节点深度为 0，最大深度为 127。读取完成后调用 `doc.release()` 释放文档。需要让多个 `parallel` 分区读取同一文档时，在所有分区结束后再释放。

## 二进制传输与流式读取

同时导入 `web` 和 `typed_data` 即可使用 `Uint8List`。缓冲响应和单个文件的上限是 512 MiB，实际可用大小取决于当前内存。大响应优先使用 `Fetch.open`。

```candle
import web;
import typed_data;

Future<int> main() async {
    WebStreamResponse response = await Fetch.open("index.html", timeoutMs:5000);
    if (!response.ok) {
        response.cancel();
        return response.status;
    }

    int total = 0;
    await for (Uint8List chunk in response.chunks(timeoutMs:5000)) {
        total += chunk.length;
    }
    print(total);
    return 0;
}
```

- `Fetch.open` 在响应头到达后返回。它的超时覆盖建立连接和等待响应头。调用 `read(timeoutMs:5000)` 或迭代 `chunks(timeoutMs:5000)` 可以单独设置每次读取的超时。
- 每次消费才向浏览器请求下一块，允许在循环中 `await` 处理当前数据。块边界由浏览器决定，可能跨越 UTF-8 字符、文件记录或网络包。请勿假设一次读取就是一行。
- 同一响应只允许一个未完成的读取。`read()` 返回 `null` 时结束。零长度数组仍属于有效分块。`cancel()` 会中止传输，未完成的读取返回 `null`。`await for` 提前 `break` 会取消剩余读取。手动读取时建议用 `final` 确保调用 `cancel()`。
- 建立连接失败抛出 `WebError`。读取超时、底层流失败和并发读取错误抛出 `StateError`。
- `Fetch.postBytes(url, bytes)` 和 `Fetch.requestBytes("PUT", url, bytes)` 上传指定的视图范围，默认内容类型为 `application/octet-stream`。需要流式响应时可用 `Fetch.open(url, method:"POST", body:bytes, contentType:"application/octet-stream")`。上传体一次性复制进浏览器，读取响应支持分块。

## 文件与存储

`WebFiles.supported()` 检查当前浏览器是否提供源私有文件系统 OPFS。在 HTTPS 或 localhost 中，使用相对路径调用 `WebFiles.write(path, bytes)`、`read(path)`、`exists(path)` 和 `remove(path)`。这些方法都返回 Future。写入会创建缺失的父目录，等待浏览器提交后才完成。路径不接受绝对路径、空片段、反斜杠或 `..`。文件仅对同源页面可见，受浏览器配额与站点清理策略约束。访问失败抛出 `StateError`。

访问本机文件请创建 `type="file"` 的输入框。用 `WebFiles.selectedName(input)` 检查选择，再用 `await WebFiles.readSelected(input)` 取得字节。多选时可传 `index`。在点击回调中调用 `WebFiles.download("sample.bin", bytes)` 请求保存文件，文件名和保存位置由浏览器确认。

## WebSocket 与地址

`Web.url()`、`Web.origin()`、`Web.queryParameter("key")` 分别提供当前页面地址、源和解码后的查询参数。缺失的参数返回 `null`。

`WebSocketClient(url, protocol:"chat")` 发起连接，子协议可省略。请在 `onOpen` 回调中调用 `send(text)` 或 `sendBytes(bytes)`。使用 `onText` 和 `onBytes` 接收完整消息。`bufferedAmount` 可用于判断浏览器仍有多少字节待发送。`onError` 处理连接错误，`onClose` 中可读取 `closeCode` 与 `closeReason`。监听器返回可取消的 `WebSubscription`。调用 `close()` 发起关闭，连接关闭后自动清理监听器。此 API 只提供浏览器客户端。需要服务端配合，浏览器无法开放监听端口。

## 浏览器回归测试

在已安装 Python Playwright 和 Chrome 的环境中运行以下命令。脚本使用标准库在随机回环端口启动 HTTP 与 WebSocket 测试服务，浏览器使用独立临时配置。静态文件服务器无法响应上传和 WebSocket 回显。

```powershell
python scripts/test-web-io.py --compiler bin/candlec.exe --threads 1
python scripts/test-web-io.py --compiler bin/candlec.exe --threads 3
```

## 主线程与 Web Workers

`Web.compute(函数, [参数])` 在独立 Worker 上执行同步顶层函数，页面可以继续响应输入。编译器根据函数签名检查每个参数并生成对应的 `Future<R>`，无需手写 `--export`。`parallel` 和 `Parallel` 仍保留跨平台的同步汇合语义，Worker 函数内部可以使用 `parallel for`。

```candle
import web;

double weighted(double scale, List<int> values) {
    double total = 0.0;
    for (int i = 0; i < values.length; i++) { total += values[i] * scale; }
    Web.reportProgress(1.0);
    return total;
}

Future<int> main() async {
    Web.setComputeWorkers(2);
    Future<double> job = Web.compute(weighted, [2.5, [1, 2, 3]],
        priority:5, timeoutMs:10000, onProgress:lambda (double fraction) { print(fraction); });
    double result = await job;
    print(result);
    return 0;
}
```

```powershell
bin\candlec.exe build examples/web/compute_typed.candle --target web --threads 4 --release -o build/web-compute
python scripts/serve-web.py build/web-compute --port 8080
```

### 参数和返回值

- 第一个参数直接写同步顶层函数名，第二个参数用 `[参数1, 参数2]` 列出对应的实参。无参数时写 `[]`。函数需使用固定位置参数。闭包、异步函数、泛型函数、带命名参数的函数目前不能作为 Worker 入口。
- 支持 `int`、`double`、`bool`、`char`、`String`、可空值、`List<T>`、`Map<K,V>`、Panum `Array<double>`、`ByteBuffer`、`ByteData` 和 `typed_data` 的定长数值列表。整数向量建议用 `Int64List`。`void` 任务返回 `Future<bool>`，成功时为 `true`。
- 数据类需要公开字段、按字段顺序声明的无额外逻辑构造器，例如 `Reading(this.id, this.value);`。不支持继承、递归类型、函数值、DOM 元素和设备句柄。更多示例见 [类型往返测试](tests/complex.candle)。
- 数据按值传递，重复引用在接收端各自解码。打包时只读取视图的可见字节，原始缓冲区仍可使用。浏览器通过传输列表转交消息的 `ArrayBuffer`。两端的 Wasm 堆各自独立，出入堆仍需复制。单个定长视图作为唯一参数或返回值时，运行时会跳过中间封包复制，接收端直接接管数据。单个消息上限为 512 MiB，包含长度和形状信息，实际容量受浏览器内存影响。
- 旧式 `Web.compute("sumRange", [1000000])` 使用单独的临时 Worker，要求 `--export sumRange`，参数与结果都为 64 位 `int`。动态字符串不参与函数签名推断。

### 调度与取消

`Web.setComputeWorkers(n)` 设置同一页面的并发任务数，范围为 1 到 32。传 0 恢复自动模式并回收空闲 Worker。默认值按浏览器逻辑处理器数除以每个实例的线程数计算，取整并限制在 1 到 4 个。`--threads` 控制每个 Wasm 实例内的并行度。两个设置同时调大将消耗更多内存。只有能够执行并行操作的类型化任务才会使用多线程镜像，纯串行任务直接加载单线程版本。成功任务可复用同一实例，静态字段可能保留，空闲 15 秒后回收。计算所需状态应显式传入。

| 接口 | 行为 |
| --- | --- |
| `priority` | 默认 0。排队时高值优先，同优先级按提交顺序。不会抢占已运行的任务。 |
| `timeoutMs` | 默认 30000，含排队时间。0 关闭超时。上限 2147483647 毫秒。 |
| `Web.reportProgress(fraction)` | 在 Worker 入口线程报告 0 到 1 的进度，页面的 `onProgress` 接收 `double`。 |
| `Web.cancelCompute(job)` | 取消排队或运行中的任务。成功返回 `true`，已完成或已取消返回 `false`。取消、超时及 Worker 异常通过 `await` 抛出 `StateError`。 |

要使 `parallel` 使用多线程，构建时指定 `--threads 4`，通过回环地址或 HTTPS 提供页面，并设置以下响应头。项目中的 `scripts/serve-web.py` 已默认设置。

```http
Cross-Origin-Opener-Policy: same-origin
Cross-Origin-Embedder-Policy: require-corp
```

普通 `python -m http.server` 没有这些响应头，多线程构建会自动选用单线程版本。可在浏览器控制台查看 `window.Candle.threads`。

## 浏览器能力和权限

`Web.supports("camera")` 检查当前页面是否提供相关接口。`await Web.permission("camera")` 被动查询权限，返回 `"granted"`、`"denied"`、`"prompt"` 或 `"unsupported"`。浏览器可能提供设备接口，同时不支持查询该项权限。请在 HTTPS 或本地回环地址上使用这些接口。文件选择和设备请求应从用户点击触发，授权取消和操作失败以 `StateError` 返回。可参考 [Permissions.query](https://developer.mozilla.org/en-US/docs/Web/API/Permissions/query) 和 [getUserMedia](https://developer.mozilla.org/en-US/docs/Web/API/MediaDevices/getUserMedia)。

| `Web.supports` 的参数 | Candle 接口 |
| --- | --- |
| `secureContext`、`permissions` | 检查页面环境，调用 `Web.permission(name)` |
| `worker`、`sharedMemory` | `Web.compute` 和隔离页面的共享内存 |
| `localStorage`、`sessionStorage`、`opfs` | `Web.localStorage`、`Web.sessionStorage`、`WebFiles.read/write` |
| `filePicker`、`savePicker` | `WebFiles.pickOpen()`、`WebFiles.pickSave(name:"output.bin")` |
| `fetch`、`websocket` | `Fetch`、`WebSocketClient` |
| `clipboard`、`clipboard-read`、`clipboard-write` | `WebClipboard.readText()`、`WebClipboard.writeText(text)` |
| `camera`、`microphone` | `WebDevices.camera(audio:true)`、`WebDevices.microphone()` |
| `serial` | `WebDevices.serial(baudRate:115200)` |
| `usb` | `WebDevices.usb(vendorId, configuration:1, interfaceNumber:0)` |
| `bluetooth` | `WebDevices.bluetooth(service, characteristic)` |
| `gpu` | `WebGPU.compute(wgsl, data, groups:4)` |

`WebDevice` 表示页面获得的单个授权资源。文件、串口和蓝牙特征值用 `await device.read()` 和 `await device.write(bytes)`。USB 读取时传 `endpoint` 和 `length`，写入时传 `endpoint`。摄像头或麦克风用 `await stream.attach(element)` 绑定到音视频元素。用完后调用 `await device.close()` 释放，关闭媒体流会停止采集。不要把设备句柄放入 Worker 参数中。

下面的函数可以从按钮回调调用。调用者用 `try` 和 `catch (StateError error)` 处理取消选择或权限错误。文件选择器不可用时可使用现有的 HTML 文件输入框与 `WebFiles.readSelected`。

```candle
import web;
import typed_data;

Future<int> inspectFile() async {
    WebDevice file = await WebFiles.pickOpen();
    try {
        Uint8List data = await file.read();
        print(file.name());
        return data.length;
    } final {
        await file.close();
    }
}
```

[WebGPU 示例](../../examples/web/gpu.candle) 接受一维分派的 WGSL 计算着色器，入口名为 `main`，第 0 组第 0 个绑定为可读写存储缓冲区。输入字节数须为 4 的正整数倍，返回同样长度的新 `Uint8List`。`Web.supports("gpu")` 为真时，适配器仍可能不可用。实际运行时会请求设备，结束后释放。

这些接口遵守浏览器的来源隔离、权限及设备限制。网页不能通过它们任意读写本机路径、执行系统命令或打开原生 TCP 连接。
