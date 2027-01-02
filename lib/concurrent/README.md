# Candle 任务池

`import concurrent;` 导出 `TaskPool<T>`、`AsyncTaskPool<T>`、`TaskHandle<T>` 和 `TaskCancelled`。原有的 `Parallel`、`Future` 与 `AtomicInt` 仍可直接使用。

## CPU 计算

```candle
import concurrent;

int main() {
    TaskPool<int> pool = TaskPool<int>(workers: 4, maxPending: 64);
    TaskHandle<int> first = pool.submit(lambda () => 21 * 2);
    TaskHandle<int> second = pool.submit(lambda () => 9 * 9);
    print(pool.wait(first));  // 驱动当前整批计算，输出 42
    print(second.result());  // 81
    pool.shutdown();
    return 0;
}
```

`submit` 只入队。由一个提交者负责填充队列。默认 `workers: 0` 取 `Parallel.maxWorkers()`，指定值也受该上限约束。多工作线程复用 `Parallel.forRange` 的执行器，单线程直接执行。解释器、嵌套工作线程和不支持共享内存的 Web 环境可能串行执行。

| 调用 | 适用场景 |
| --- | --- |
| `pool.drain()` | 同步执行整批，直接返回执行数量 |
| `pool.start()` | 默认按 8 毫秒预算分片，每片结束后有剩余任务就让出事件循环 |
| `pool.start(sliceMs: 4, maxPerSlice: 16)` | 同时限制每片时间和最多检查的队列位置数，先达到的限制生效 |
| `pool.start(sliceMs: 0, maxPerSlice: 8)` | 只按队列位置数分片，已取消的位置也计入上限 |
| `pool.start(sliceMs: 0)` | 关闭分片，按整批调度，适合只追求吞吐的后台计算 |

```candle
import concurrent;

Future<int> main() async {
    TaskPool<int> pool = TaskPool<int>(workers: 4);
    for (int i = 0; i < 100; i++) {
        int id = i;
        pool.submit(lambda () => id * id);
    }
    Future<int> done = pool.start(sliceMs: 4, maxPerSlice: 12);
    await Future.delayed(Duration());
    print(pool.finished());  // 当前已执行数量
    int cancelled = pool.cancelPending();
    int executed = await done;
    print(executed + cancelled);  // 100
    pool.shutdown();
    return 0;
}
```

时间预算是软上限。每个工作线程在回调之间检查时间，调度线程等待当片已领取的回调结束。单个耗时闭包仍可阻塞页面，请将工作拆成短任务。必须保持界面响应的长计算可使用下文的独立 Worker 或桌面子进程。

回调应只读共享输入。需要跨线程写入时使用 `AtomicInt` 或互不重叠的安全存储区。不要在同一池的回调中提交新任务或等待同一批次。无返回值的任务可使用 `TaskPool<bool>` 并在结束时返回 `true`。

## 异步 I/O

```candle
import concurrent;

Future<int> fetch() async {
    await Future.delayed(Duration(milliseconds: 5));
    return 200;
}

Future<int> main() async {
    AsyncTaskPool<int> pool = AsyncTaskPool<int>(workers: 3);
    TaskHandle<int> reply = pool.submit(fetch);
    Future<int> batch = pool.start();
    int count = await batch;
    print(count);
    print(reply.result());
    await pool.shutdown();
    return 0;
}
```

`AsyncTaskPool<T>` 接收返回 `Future<T>` 的无参函数，默认同时运行至多 8 个请求。若要传参，可用 `pool.submit(lambda () => fetchById(id))`。调用 `start()` 或 `drain()` 返回整批完成的 Future。也可直接 `await pool.wait(reply)`，等待当前批次并取得该任务的结果。

## 脱离 UI 线程的长计算

浏览器可以让 `AsyncTaskPool` 限制并发数，再由 `Web.compute` 把顶层同步函数发给独立 Worker。参数和结果需要可序列化，Worker 内不能访问 DOM。所用 Worker 数还受 `Web.setComputeWorkers` 限制。即使页面按 `--threads 1` 构建，这种方式也可以使用独立 Worker。

```candle
AsyncTaskPool<int> pool = AsyncTaskPool<int>(workers: 2);
TaskHandle<int> job = pool.submit(lambda () => Web.compute(sampleSequence, [1]));
int result = await pool.wait(job);
await pool.shutdown();
```

参见[可运行的浏览器示例](examples/browser_workers.candle)，示例同时验证计算结果和主线程计时器。执行 `candle build lib/concurrent/examples/browser_workers.candle --target web --threads 1 -o build/workers` 后，通过本地 HTTP 服务打开该目录。

桌面 Grandeur 应用可以在项目中引入 `grandeur.framework.background`。调用 `Background.serve` 注册一个纯计算函数，随后把返回 Future 的 `Background.compute` 提交到池中。每个任务在当前程序的独立子进程里执行。此示例需应用自行声明 Grandeur 依赖。

```candle
import concurrent;
import grandeur.framework.background;

String calculate(String input) {
    int value = 1;
    for (int i = 0; i < 17000000; i++) {
        value = (value * 48271) % 2147483647;
    }
    return input + value.toString();
}

Future<int> main() async {
    if (Background.serve(calculate)) { return 0; }
    AsyncTaskPool<String> tasks = AsyncTaskPool<String>(workers: 2);
    TaskHandle<String> a = tasks.submit(lambda () => Background.compute("A "));
    TaskHandle<String> b = tasks.submit(lambda () => Background.compute("B "));
    await tasks.shutdown();
    print(a.result());
    print(b.result());
    return 0;
}
```

## 生命周期和异常

- `maxPending` 默认为 1024。已满、批次运行中和关闭后的提交会抛出 `StateError`。已取消的任务立即腾出名额。
- `handle.cancel()` 只取消尚未开始的任务，`pool.cancelPending()` 返回成功取消的数量。运行中的任务自然结束。
- 批次返回实际执行数量，包括失败任务。单项失败不阻断其他任务，`handle.failed()` 可查询状态。`result()` 返回结果、重新抛出原异常，或为已取消的任务抛出 `TaskCancelled`。未完成时直接读取会抛出 `StateError`。
- `pending()`、`running()` 和 `isBusy()` 用于观察执行状态。`finished()` 返回当前批次或最近一批已执行的回调数，含失败、不含取消，下次启动时清零。启动后应先等待该批 Future，随后才能开启下一批或关闭池。
- `shutdown()` 停止接收新任务并完成队列，`shutdown(cancelPending: true)` 取消剩余队列。异步池的关闭也需 `await`。
