# Candle 异步流语义与 Runtime ABI 1

## 范围

本规范定义 `Stream<T>`、`async*`、`yield` 与 `await for` 的第一版执行语义。第一版沿用现有单线程协作式调度器，不承诺并行执行。

## 源语言语义

### async* 函数

- `Stream<T> values() async*` 调用时立即返回一个惰性的 `Stream<T>`，不立即执行函数体。
- 消费者请求下一项时，异步生成器从当前暂停点恢复，直至：
  - 执行 `yield value`；
  - 等待一个尚未完成的 Future；
  - 正常结束；
  - 抛出未处理异常。
- `yield` 的值必须可赋给 `T`。
- `return` 不能携带值，只表示流正常结束。
- async* 函数体内允许使用 `await`。

### await for

```candle
await for (T value in stream) {
    body;
}
```

等价于按顺序重复请求 `stream` 的下一项：

1. 等待下一项请求完成；
2. 若产生值，将值绑定到循环变量并执行循环体；
3. 若流完成，退出循环；
4. 若流失败，在 `await for` 所在 async 函数中抛出同一异常。

同一时刻至多存在一个未完成的下一项请求，因此第一版天然提供单消费者背压。

## 状态模型

Stream frame 使用以下状态：

- `Idle`：可接受下一项请求；
- `Running`：生成器正在执行或等待内部 Future；
- `ValueReady`：一个元素已发布，等待当前请求读取；
- `Completed`：生成器正常结束；
- `Failed`：生成器以未处理异常结束；
- `Cancelled`：消费者提前停止，生成器已执行清理。

终态 `Completed`、`Failed`、`Cancelled` 不可逆。

## 暂停与恢复

- `yield value` 发布一个元素并暂停 frame；当前下一项请求成功完成。
- 下一次请求从 `yield` 后继续执行。
- async* 内部的 `await future` 使用现有 Future continuation 调度；Future 完成后恢复同一个 Stream frame。
- 内部 await 失败时，异常进入生成器自身的 `try/catch/final`；未捕获时 Stream 进入 `Failed`。

## 异常

- `yield` 前抛出的未处理异常使当前下一项请求失败，并将 Stream 标记为 `Failed`。
- `await for` 将失败重新抛入消费者 async 函数，因此消费者的 `try/catch/final` 可以捕获。
- 生成器 finalizer 抛出的异常覆盖正在传播的原异常。
- 失败对象必须由 GC 跟踪，直到 Stream 和当前请求均不可达。

## 取消与清理

以下情况取消消费：

- `await for` 循环执行 `break`；
- 包含循环的函数执行 `return`；
- 循环体抛出异常并离开循环；
- 显式关闭异步迭代器。

取消必须：

1. 将 Stream 转为 `Cancelled`；
2. 从当前暂停点仅执行必要的 `finally` 清理；
3. 不再执行普通生成器业务代码；
4. 保证幂等，多次取消只清理一次。

## 消费限制

第一版 Stream 是单订阅、单消费者的：

- 同一 Stream 不允许两个并发的下一项请求；
- 第二次订阅或重叠请求产生 `StateError`；
- 不缓存无界事件；每次请求最多对应一个 `yield`。

## Runtime ABI 草案

Runtime 需要提供等价于以下操作的 ABI：

- 创建异步生成器 frame；
- 请求下一项并返回 `Future<bool>`，其中 bool 表示是否产生元素；
- 读取当前元素；
- 挂起 frame 等待内部 Future；
- 发布元素；
- 正常完成；
- 失败并保存异常；
- 取消并调用专用清理入口；
- 保存/恢复 frame 局部槽和引用位图。

生成器 frame、内部 awaited Future、当前元素、错误对象、下一项请求 Future 和调度队列 context 均属于 GC 可达图。

## 第一阶段验收

必须覆盖：

1. async* 连续 yield 多个值；
2. async* 中 await 与 yield 交错；
3. await for 正常完成；
4. await for 提前 break 并执行生成器 finally；
5. Stream 失败被消费者 catch；
6. 未捕获 Stream 失败使消费者 Future 失败；
7. 嵌套 finally 的顺序和异常覆盖；
8. GC stress 下 frame、元素与异常保持存活。
