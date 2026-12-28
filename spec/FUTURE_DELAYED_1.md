# Candle `Future.delayed` 与 `Duration` 语义

## 命名

异步延迟 API 固定命名为 `Future.delayed`，不使用 `Future.delay`，避免与 Candle 的 `delay` 关键字混淆。

## Duration

`Duration` 表示不可变的时间长度，内部规范单位为有符号 64 位微秒。

构造函数可接受：

- days
- hours
- minutes
- seconds
- milliseconds
- microseconds

各分量相加后形成总时长。计算溢出时抛出 `ArgumentError`。

零时长和负时长均规范化为“下一次调度轮次完成”，不得在 `Future.delayed` 调用栈内同步完成。

## Future.delayed

0.1.0 的实际签名为 `Future<int> Future.delayed(Duration duration)`，成功时返回占位值 `0`。通常可以直接写 `await Future.delayed(Duration(milliseconds: 10));`。以下为目标签名。

```candle
Future<void> Future.delayed(Duration duration);
```

- 调用立即返回 Pending Future。
- deadline 为调用时的单调时钟加规范化后的 duration。
- 到期后 Future 成功完成。0.1.0 版本返回占位值 `0`。
- 相同 deadline 的 timer 按创建顺序完成。
- timer 不保证实时精度，只保证不会因墙上时钟回拨而提前完成。
- 第一版不支持单独取消 timer；后续由 Task 取消机制负责。

## Scheduler

解释器和原生后端使用相同的单线程协作式调度规则。调用 `async` 函数或方法时，先计算实参，返回 Future，并将函数体加入就绪队列。异步入口运行至就绪队列和计时器队列都清空。

执行 `await` 时保存当前位置、局部变量和已经算出的表达式值。Future 完成后，等待者按登记顺序排到就绪队列末尾。即使 Future 已经完成，当前任务也会先让出执行权。重复等待会复用成功值或异常，函数体和清理代码只执行一次。`await for` 的每次取值同样经过调度。

这些规则允许多个等待时间重叠。耗时的同步调用仍会占用当前线程，CPU 密集型独立计算可以使用 `parallel`。

调度器同时维护先进先出的就绪队列和按 `(deadline, sequence)` 排序的计时器队列。

1. 优先执行就绪队列队首的任务。
2. 就绪队列为空时，按截止时间完成所有到期计时器，相同截止时间按创建顺序处理。
3. 没有就绪任务但存在计时器时，睡眠到最近的截止时间。
4. 重复以上步骤，直到两个队列均为空。

## 验收

在仓库根目录运行 [异步专项测试](../scripts/test-async.py)。默认使用 `bin` 中的编译器，测试程序在临时目录编译和运行。

```powershell
python scripts/test-async.py
python scripts/test-async.py --debug
```

以下示例在解释器和原生后端使用相同的期望结果。原生程序还会在强制垃圾回收模式下复测。

- [共享 Future](../examples/async_scheduler.candle)和 [128 个等待者](../examples/async_fanout.candle)验证按登记顺序恢复、逆序取值。
- [共享异常](../examples/async_interleaving.candle)验证两个任务重复等待同一个失败结果时轮流恢复。
- [跨等待表达式](../examples/async_expressions.candle)验证下标和参数只计算一次，也覆盖异步实例方法和静态方法。
- [异步函数](../examples/async_await.candle)覆盖嵌套调用和异常传播。[异步流](../examples/async_stream_lifecycle.candle)覆盖取值顺序、提前退出和异常清理。
- [计时器](../examples/async_timers.candle)比较计时器、异步函数并发等待与依次等待的耗时，单位为毫秒。

### 计时器验收条件

- `Future.delayed(Duration(milliseconds: 10))` 在至少一个后续调度轮次完成；
- async 函数在 await 前后顺序正确；
- 两个 timer 按 deadline 排序；
- 相同 deadline 按创建顺序完成；
- 零和负时长不在调用栈内同步完成；
- async main 会等待 timer；
- GC stress 下 Future 与 continuation 保持存活。
