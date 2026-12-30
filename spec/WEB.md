# Candle Web 与 WebAssembly

`candlec build` 支持三种目标。默认的 `native` 生成桌面程序。`web` 生成可部署的静态网站。`wasm` 生成一个可以嵌入其他程序的 WebAssembly 模块。三个目标共享 Candle 前端和 CIR，两个 WebAssembly 目标由 [candle-codegen-wasm](../crates/candle-codegen-wasm) 直接把 CIR 生成为 Wasm 指令。

## 启动交互示例

安装 Candle SDK 即可编译 Web 和独立 Wasm。编译过程不需要在 PATH 中安装 Emscripten、LLVM、Python 或 Node.js。SDK 在编译器内携带预编译的运行时、浏览器适配代码与优化器。只有维护者需要修改和重建运行时镜像时才需要额外工具，详见 [后端维护说明](../runtime/web/README.md)。

在 SDK 根目录运行以下命令。预览脚本使用 Python 3.9 或以上版本。

```powershell
bin\candlec.exe build examples/web/showcase.candle --release --target web --threads 4 -o release/web
python scripts/serve-web.py release/web --port 8765
```

浏览器打开 [本地预览](http://127.0.0.1:8765/)。选择任意曲线，Candle 用共享数组计算 48 条曲线的 24,576 个采样点，随后主线程调用 Canvas 2D 绘制。刷新页面会恢复上次选择。源文件见 [showcase.candle](../examples/web/showcase.candle)。

| 编译选项 | 行为 |
| --- | --- |
| `--target web` | 输出目录。调试版默认使用 `build/web`，发布版默认使用 `release/web` |
| `--target wasm` | 单个文件。默认在源文件旁生成同名的 `.wasm` |
| `--export add,mix` | 指定一个或多个具名函数。提供导出时允许省略 `main` |
| `--threads N` | 只用于 Web，1 到 32，包含主线程。省略时检测可达的并行操作，有则 4，否则 1 |
| `-o path` | 指定输出目录或 `.wasm` 文件。建议每个站点使用单独的输出目录 |

## 第一张网页

```candle
import web;

Future<int> main() async {
    Element button = document.createElement("button").setText("点一下");
    document.body.append(button);
    button.onClick(lambda (MouseEvent event) {
        button.setText("你好，Candle！");
    });
    await Future.delayed(Duration(milliseconds: 10));
    document.setTitle("Candle Web");
    return 0;
}
```

入口可以是 `int main()` 或 `Future<int> main() async`。`print` 同时写入开发者控制台和页面的 `#candle-output`。`main` 完成后，DOM 监听器和定时器仍然可用。持久监听器会保留其闭包，移除组件时调用 `remove()` 或取消订阅。更多示例见 [Web 标准库](../lib/web/README.md)。

| 示例 | 重点 |
| --- | --- |
| [dom](../examples/web/dom.candle) | 点击事件、Canvas 2D、定时器、localStorage |
| [dom_fetch](../examples/web/dom_fetch.candle) | 通过 `await Fetch.get()` 读取当前页面 |
| [dom_json](../examples/web/dom_json.candle) | JSON 路径、精确保留超过 2⁵³ 的整数 |
| [runtime](../examples/web/runtime.candle) | 闭包、GC、Unicode 字符串、集合、异常消息 |
| [parallel](../examples/web/parallel.candle) | 信号、原子操作、并行归约、Panum 数组 |
| [parallel_recovery](../examples/web/parallel_recovery.candle) | 并行错误传递、线程池复用 |
| [async_await](../examples/async_await.candle) | 定时、嵌套等待和异步异常 |

## 使用多个 CPU 核心

`--threads 4` 会生成单线程和共享内存两个版本，启动时只加载其中一个。把输出目录原样部署，通过 localhost 或 HTTPS 提供服务。静态服务器要把 `.wasm` 映射到 `application/wasm`。共享内存需要浏览器允许跨源隔离，可使用下列响应头。

```http
Cross-Origin-Opener-Policy: same-origin
Cross-Origin-Embedder-Policy: require-corp
```

预览脚本默认添加这两个响应头，使用 `--no-isolation` 可验证单线程回退。普通静态托管未提供隔离时仍可打开页面。不要用 `file://` 直接打开生成的 HTML。使用跨域资源时还要检查对方的 CORS 或 CORP 配置。参见 [MDN 跨源隔离](https://developer.mozilla.org/en-US/docs/Web/API/Window/crossOriginIsolated) 和 [Emscripten 线程说明](https://emscripten.org/docs/porting/pthreads.html)。

`parallel` 保持 Candle 的同步汇合语义。多线程区间会在分配对象、处理分块、等待和循环回边协作回收。某个线程长时间不能到达安全点时，GC 可推迟到下一次机会。DOM 和页面状态交给主线程，耗时计算可以放进独立 Worker。

```candle
Future<double> job = Web.compute(weighted, [2.5, [1, 2, 3]], timeoutMs:15000);
double total = await job;
```

[直接传函数的完整示例](../examples/web/compute_typed.candle) 只需 `--target web`。编译器根据同步顶层函数签名生成编解码器和 Worker 专用入口。参数按值复制，支持标量、字符串、可空值、列表、映射、数据类、`typed_data` 视图和 `Array<double>`。Worker 可调用 `Web.reportProgress`，页面可设置 `priority`、`onProgress` 或调用 `Web.cancelCompute(job)`。使用 [旧式字符串调用](../examples/web/compute.candle) 时仍需 `--export sumRange,keepInt`，参数和返回值均为 `int`。未启用跨源隔离时 Worker 内部使用单线程版本。

### 浏览器标准库

`import web;` 统一提供 DOM、存储、文件、网络、后台任务和设备访问功能。用 `Web.supports("gpu")` 检查 API 可用性，用 `await Web.permission("camera")` 查询当前权限。能力检测不会发起授权。详见 [Web 标准库](../lib/web/README.md)、[权限示例](../examples/web/capabilities.candle)、[WebGPU 计算](../examples/web/gpu.candle) 和 [并行运行时](../runtime/web/parallel.md)。

## 与 JavaScript 互调

用 [math.candle](../examples/web/math.candle) 创建一个无需入口函数的页面。

```powershell
bin\candlec.exe build examples/web/math.candle --target web --export add,mix --release -o build/web-math
python scripts/serve-web.py build/web-math --port 8766
```

打开 [数学示例](http://127.0.0.1:8766/) 后，在开发者控制台运行以下代码。

```js
await Candle.ready;
Candle.exports.add(20n, 22n);        // 42n
Candle.exports.mix(4, 20, 0.25);     // 8
await Candle.done;                   // main 的退出码，无 main 时为 0
```

直接导出支持 `int`（i64，JavaScript 使用 BigInt）、`double`（f64）、`char` 和 `bool`（i32）、`String`，也允许 `void` 返回值。未捕获的导出异常会触发 Wasm trap。用 `Candle.threads` 查看当前选择的线程数。

用 `--export joinText,echoText` 编译 [strings.candle](../examples/web/strings.candle)，在浏览器控制台调用 `Candle.exports.joinText("你好", "，Candle")`。网页适配层自动完成 UTF-8 编解码和临时根的释放。独立模块的字符串参数与返回值是 i32 句柄。宿主先调用 `candle_string_alloc(n)`，将 UTF-8 字节写入返回地址，再调用 `candle_string_adopt(address, n)` 接管缓冲区。通过 `candle_string_bytes(handle)` 和 `candle_string_length(handle)` 读取数据。每次接管参数和取得返回值都分别产生一个引用，即使两次得到相同句柄，也须分别调用 `candle_string_drop(handle)`。

反向调用使用页面明确注册的函数。在生成的 HTML 加载脚本前插入下列脚本，或在自己的宿主页中监听同一事件。重新编译会覆盖自动生成的 `index.html`，自定义脚本请保存在输出目录之外。

```html
<script>
window.addEventListener("candle:init", () => {
  const remove = Candle.register("format", async text => text.toUpperCase());
  // 不再需要时执行 remove()
});
</script>
```

```candle
import web;

Future<int> main() async {
    try {
        String result = await Web.invoke("format", "Candle");
        print(result);
        return 0;
    } catch (StateError error) {
        print(error.message);
        return 1;
    }
}
```

`Web.invoke` 传送 UTF-8 字符串，支持内嵌 NUL。JavaScript 可返回字符串或解析为字符串的 Promise。未注册、抛错、Promise 拒绝和返回类型不符都可通过 `StateError` 捕获。

## 独立的 .wasm

```powershell
bin\candlec.exe build examples/web/math.candle --target wasm --export add,mix --release -o build/math.wasm
bin\candlec.exe run examples/web/host.candle --release -- build/math.wasm
bin\candlec.exe build examples/async_await.candle --target wasm --release -o build/hello.wasm
bin\candlec.exe run examples/web/host.candle --release -- build/hello.wasm run
```

[host.candle](../examples/web/host.candle) 在桌面端用 [wasm 标准库](../lib/wasm/README.md) 加载产物。模块使用 reactor 约定。实例化后调用一次 `_initialize`，接着可调用导出函数。有入口时调用 `candle_start` 得到 i32 退出码。纯算术示例没有宿主导入，JavaScript 也可以直接加载。

```js
const { instance } = await WebAssembly.instantiateStreaming(fetch("math.wasm"), {});
instance.exports._initialize();
console.log(instance.exports.add(20n, 22n));
```

包含输出或定时器的模块可能需要 WASI Preview 1 导入。Candle 宿主需要显式传入 `WasiConfig`，如需时钟则再设置 `clocks = true`。独立模块按单线程执行，不依赖浏览器 DOM 和 Worker。桌面端的 Wasmtime 宿主与编译器的 WebAssembly 目标可以分别使用。

## 范围与回归

Web 运行时提供对象、字符串、集合、异常、闭包、GC、数值运算、Panum 数组、JSON 和内存中的 `typed_data` 视图与向量。浏览器标准库覆盖文本与二进制 Fetch、分块读取、取消、WebSocket 客户端、文件下载和站点私有文件系统（OPFS）。上传仍按整块字节视图发送。缓冲响应和单个文件限制为 512 MiB。

受浏览器沙箱限制，桌面窗口、任意系统路径、原生动态库、原生 TCP/UDP 和进程接口不能直接在网页中使用。缺失的绑定会在编译时明确报错。Grandeur 仍使用桌面后端。带运行时的模块为全局字段与字面量预留 2 MiB，超出时编译器会报错。

在安装有 Python Playwright 和 Chrome 的开发机上运行下列测试。也可使用 `--channel chromium` 或 `--channel msedge`。

```powershell
python -X utf8 scripts/test-web.py --threads 16
python -X utf8 scripts/test-web-compute.py --threads 8
python -X utf8 scripts/test-web-io.py --threads 3
python -X utf8 scripts/test-async.py
python -X utf8 scripts/test-wasm.py --clang
```
