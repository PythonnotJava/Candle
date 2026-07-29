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

```candle
Future<void> Future.delayed(Duration duration);
```

- 调用立即返回 Pending Future。
- deadline 为调用时的单调时钟加规范化后的 duration。
- 到期后 Future 成功完成，值为 void。
- 相同 deadline 的 timer 按创建顺序完成。
- timer 不保证实时精度，只保证不会因墙上时钟回拨而提前完成。
- 第一版不支持单独取消 timer；后续由 Task 取消机制负责。

## Scheduler

调度器同时维护 ready FIFO 和按 `(deadline, sequence)` 排序的 timer queue：

1. 优先执行已有 ready continuation；
2. ready 为空时，将所有已到期 timer 转移到 ready；
3. 仍无 ready 但存在 timer 时，睡眠到最近 deadline；
4. 重复直到 ready 与 timer 均为空。

该规则保持协作式单线程执行，并为相同 deadline 提供确定性顺序。

## 验收

- `Future.delayed(Duration(milliseconds: 10))` 在至少一个后续调度轮次完成；
- async 函数在 await 前后顺序正确；
- 两个 timer 按 deadline 排序；
- 相同 deadline 按创建顺序完成；
- 零和负时长不在调用栈内同步完成；
- async main 会等待 timer；
- GC stress 下 Future 与 continuation 保持存活。
