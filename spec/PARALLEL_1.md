# Candle 原生多核 Parallel 第一版语义

状态：第一版已实现并通过多核验收

## 目标

`parallel` 必须提供接近 OpenMP 的一键多核执行体验，而不是仅提供顺序参考调度。
Native 后端把互不依赖的 section 和 canonical `parallel for` 迭代提交给 Runtime worker 团队，并在离开结构前等待全部任务完成。

## Worker 配置

项目根目录可放置 `candle.json`：

```json
{
  "parallel": {
    "max_workers": 0
  }
}
```

`parallel.max_workers` 的规则：

- `0` 或省略：使用操作系统报告的全部可用 CPU 并行度；
- 正整数：作为最大 worker 数；
- 大于可用 CPU 并行度：自动截断到可用并行度；
- 小于当前任务数量时：任务由固定 worker 团队动态领取；
- 负数、非整数或无法读取的配置：输出警告，并安全回退到全部可用并行度；
- Runtime 始终保证至少一个 worker；
- 实际 worker 数不会超过当前批次的任务或迭代数量。

可通过 `CANDLE_CONFIG` 环境变量指定其他配置文件，主要用于工具链和测试场景。

## `parallel section`

同一依赖层内的 section 由 Runtime worker 团队并发执行，离开 `parallel` 前自动 join。
`delay` / `signal` 将 section 划分为依赖批次；只有依赖已满足的 section 才能进入当前并发批次。

第一版只允许不捕获外层局部变量的 section。section 可以声明自己的局部变量并调用顶层函数。
这项限制用于避免在尚无 `atomic`、`reduction` 和共享变量限定符时产生静默数据竞争。

## `parallel for`

第一版 Native 多核 lowering 支持 canonical 整型循环：

```candle
parallel for (int i = start; i < end; i++) {
    work(i);
}
```

循环体提升为隐藏的 `void(int)` 任务函数。Runtime 使用固定 worker 团队进行 cyclic scheduling：
worker `n` 从 `start + n` 开始，并以 worker 总数为步长继续领取迭代。

循环体可以使用迭代变量。第一版已自动识别最常见的整数加法归约：

```candle
int total = 0;
parallel for (int i = start; i < end; i++) {
    total += contribution(i);
}
```

编译器将贡献表达式提升为 `int(int)` 任务，Runtime 在每个 worker 内使用局部 subtotal，join 后再一次性合并回主线程的 `total`，避免共享原子热点。
当前自动归约支持 `+=` / `-=` / `*=` / min / max，并支持**多变量归约**（循环体里多条可归约语句各生成一个任务，见 loop fission）。其他外层局部捕获仍然拒绝（任务必须是 capture-free 的）；共享计数器请用 `Class.staticAtomic.add(...)`。

## Join、异常与 GC 边界

- `parallel` 和 `parallel for` 都是结构化的：离开结构前必须 join 所有 worker；
- Runtime 会检测 worker panic 并向生成代码返回失败状态；
- 第一版任务必须是 capture-free，避免栈地址跨线程逃逸；
- 跨线程分配与完整 GC safepoint 协议仍需在开放任意对象捕获前完成；
- Interpreter 保留确定性顺序参考执行，Native 后端提供实际多核执行。

## 后续协议

完整 OpenMP 风格体验还需要：

- ~~更多 reduction 操作（乘法、min/max）~~ 已实现（乘法 / 减法 / min / max；见 `examples/parallel_reduction_ops.candle`）
- ~~多变量归约~~ 已实现（loop fission，每条可归约语句一个 worker 任务）
- ~~`atomic` 共享计数~~ 已实现（`Class.staticAtomic.add(1)`；局部变量持有的 AtomicInt 仍被 capture-free 规则拒绝）
- ~~任务失败的 Candle 异常传播与组取消~~ 已实现（worker 记录异常 + `cancelled` 标志，join 后在发起线程重抛，可被 `try/catch` 捕获）
- ~~跨线程 GC roots、safepoint 与 stop-the-world~~ 已实现（线程局部 pending-exception 槽注册为 GC root；safepoint 屏障由最后一个到达者执行 collect）

综合示例：`examples/parallel_agent_tools.candle`（解释器与原生后端输出逐字节一致）。
- 可配置 scheduling 策略和 chunk 大小。
