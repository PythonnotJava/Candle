# 在 Web 上使用 Candle 并行计算

在项目根目录使用 Candle 编译器运行以下命令。

```sh
candlec build examples/web/parallel.candle --target web --release --threads 4 -o release/web
```

把 `release/web` 整个目录交给静态服务器，通过 localhost 或 HTTPS 访问 `index.html`。请保留同目录下的 JS、Wasm 和 Worker 脚本。直接双击 HTML 打开的 `file:` 页面无法正常加载 Wasm。

本地可用 `python scripts/serve-web.py release/web` 开启带隔离响应头的服务器，然后访问 `http://127.0.0.1:8080/`。在命令末尾加 `--no-isolation` 可测试单线程回退。

## 选择线程数

`--threads N` 支持 1 到 32，包含发起计算的线程。`--threads 4` 允许每个 Wasm 实例最多再使用 3 个子 Worker。省略参数时，编译器检查入口和可达调用中的并行操作，检测到时默认使用 4，否则使用 1。运行时从页面的 `Module.candleThreads` 读取上限，同一份多线程运行时可以服务不同规模的线程池。

多线程构建同时提供单线程版本。要让浏览器允许共享内存，请给站点响应添加以下 HTTP 头。

```http
Cross-Origin-Opener-Policy: same-origin
Cross-Origin-Embedder-Policy: require-corp
```

页面启动时会检查 `crossOriginIsolated`、`SharedArrayBuffer` 和 `Worker`。缺少其中任意一项就选择单线程版本。若配置了站点内容安全策略，请同时允许同源 Worker。脚本文件缺失或被策略拦截时，仍需修复部署。`--threads 1` 和独立的 `--target wasm` 始终串行执行。

`Parallel.maxWorkers()` 返回当前调用实际可用的并行度。嵌套并行任务使用当前线程，返回 1，避免等待被外层占满的线程池。小数组和短区间也可能只在一个线程上完成。

## 发布信号和归约

```candle
int main() {
    AtomicInt ready = AtomicInt(0);
    AtomicInt total = AtomicInt(0);
    parallel {
        delay(data) section { total.add(ready.load()); }
        section { signal(data) { ready.store(17); } }
        delay(data) section { total.add(ready.load()); }
        section { total.add(8); }
    }
    print(total.load()); // 42

    double sum = 0.0;
    parallel for (int i = 0; i < 65536; i++) {
        sum += i * 0.5;
    }
    if (sum != 1073725440.0) { return 1; }
    return 0;
}
```

`signal(data)` 的代码块正常结束后发布信号，此前的写入对依赖它的消费者可见。多个 `delay(data)` 可以同时依赖一个信号。`delay(a, b)` 会等两个信号都发布。不要让消费者依赖生产者在信号之后的写入。

- 多线程时，消费者可能与生产者剩余的代码同时运行。
- 单线程时，消费者进入就绪队列，等当前 `section` 返回后才有机会运行。不要在生产者中自旋等待消费者。
- 如果信号块抛出异常，该信号不会发布。发布之后才抛出异常时，已启动的消费者可能完成，已产生的副作用会保留。运行时取消尚未启动的工作，等待在途任务结束，再把首先记录的异常交给外围 `try`。捕获后可以继续使用线程池。
- 编译器检查未知信号和循环依赖。运行时若发现还有未满足的依赖、且没有可运行的生产者，会抛出 `StateError`。用户代码中的死循环或自行实现的阻塞等待没有自动超时。

## 数据共享和性能

- `Parallel.forRange` 与 `Parallel.forChunks` 都使用左闭右开区间。`forChunks` 的块大小必须大于零，末块可以更短。共享计数器用 `AtomicInt`，数组写入按不重叠的下标分区。普通列表、字典和对象的并发修改需要由调用方避免。
- `Parallel.reduceInt`、`Parallel.reduceDouble` 与 Panum 的 `parallelReduce` 要求合并运算满足结合律。初始值只使用一次。浮点加法的分组可能随并行度变化，比较结果时应考虑舍入误差。
- `parallel` 在调用处同步等待。直接在页面主线程执行长任务会推迟绘制和事件处理。把 DOM、Canvas、网络和异步调度放在并行块外，在块内处理数据。
- 多线程区域采用协作式垃圾回收。各线程在分配对象、处理分块和等待任务时响应回收请求。所有活跃线程到达安全点后，发起线程会扫描各自的栈根、异常和保留对象。遇到长时间未到达安全点的代码时，本轮回收会推迟，避免扫描仍在变化的栈。分块并复用数组有助于控制峰值内存。

## 取消同一实例中的任务

在共享同一 Wasm 内存的 `section` 之间传递 `CancelToken.create()` 返回的令牌。一方调用 `token.cancel()`，另一方在分块边界检查 `token.cancelled()` 并自行退出。等任务汇合后调用 `token.release()` 释放句柄。

`token.wait(timeoutMs)` 在已取消时返回 1，超时或释放后返回 0。浏览器 UI 线程单次等待最多 1 秒。单线程回退和独立 WASI 实例中没有可同时运行的发信者，`wait` 直接返回当前状态。若仅需检查一次，使用 `cancelled()` 即可。

## 保持页面响应

用 `Web.compute` 在独立 Worker 中执行长计算，页面可以继续处理输入、动画和计时器。即使站点未开启跨源隔离，计算仍然在独立 Worker 内完成，Worker 内部的 `parallel` 将串行运行。

```sh
candlec build examples/web/compute.candle --target web --release --threads 4 --export sumRange,keepInt -o release/compute
```

部署时保留生成的 `compute.js`。直接传递函数名的写法见 [compute_typed.candle](../../examples/web/compute_typed.candle)。此时无需 `--export`，编译器根据签名生成 Worker 入口。成功的任务会复用独立 Wasm 实例，静态状态可能保留。`Web.setComputeWorkers` 控制同时运行的任务数。超时、取消或异常会丢弃受影响的实例。

字符串调用仅接受 `--export` 明确导出的整数函数，每次调用创建新实例，跨 JavaScript 边界使用 BigInt。两种调用都不会再次运行页面的 `main`。

以下片段可放入导入 `web` 的 `async` 函数。令 `cancelButton` 为页面上的按钮。

```candle
Future<int> job = Web.compute("sumRange", [1000000], timeoutMs:15000);
WebSubscription click = cancelButton.onClick(lambda (MouseEvent event) {
    Web.cancelCompute(job);
});
try {
    int total = await job;
    print(total);
} catch (StateError error) {
    print(error.message);
}
click.cancel();
```

调用 `Web.cancelCompute(job)` 会终止尚未完成的 Worker，成功取消返回 `true`，重复取消或任务已结束返回 `false`。默认超时 30 秒，`timeoutMs:0` 关闭超时。取消、超时、参数个数错误、未导出或 Worker 运行失败都会让 `await` 抛出 `StateError`。

每个 Worker 都有独立的内存和线程池。建议一次提交一批计算，避免为大量细小操作分别打包数据。普通页面计数只涵盖当前实例，不包含独立计算实例的子线程。

## 验证运行方式

安装 Python Playwright 和 Chrome 后，可运行 `python scripts/test-web-compute.py --compiler bin/candlec.exe` 进行端到端回归。可选 `--threads 8` 调整并行度，或用 `--channel chromium` 选择 Playwright 自带的浏览器。

[完整示例](../../examples/web/parallel.candle) 包含信号、分块填充数组、整数和浮点归约以及 Panum 的 `parallelMap` 与 `parallelReduce`。成功时依次打印 `parallel-ok`、可用线程数和 `2147450880`。[异常恢复示例](../../examples/web/parallel_recovery.candle) 检查信号前后抛错、线程异常传递与线程池复用。[垃圾回收示例](../../examples/web/parallel_gc.candle) 在同一个并行区域累计分配约 160 MiB 临时数组并校验保留对象。[后台计算示例](../../examples/web/compute.candle) 检查独立 Worker 中的并行归约及大整数往返。

在上述示例的浏览器控制台可以检查实际参与计算的 Worker。计数按页面生命周期累计，不含主线程。单线程版本没有计数导出，以下代码会显示 0。

```js
await Candle.done;
console.table({
    selectedThreads: Candle.threads,
    activeWorkers: Candle.module._candle_web_worker_count?.() ?? 0,
    workerJobs: Candle.module._candle_web_worker_jobs?.() ?? 0
});
```
