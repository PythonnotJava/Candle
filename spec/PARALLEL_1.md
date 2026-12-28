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
- 实际 worker 数不会超过当前并行区域的任务或迭代数量。

可通过 `CANDLE_CONFIG` 环境变量指定其他配置文件。原生运行时在调用线程缓存配置 250 毫秒，同一线程上的短循环会复用解析结果。

## Parallel 标准库

[Parallel](../lib/concurrent/parallel.candle) 自动加载，与关键字及 Panum 共用原生线程池。解释器提供顺序执行参考。所有调用均在工作结束后返回，首个已记录的异常传播到发起线程。

| 方法 | 回调 | 结果 |
|---|---|---|
| `maxWorkers()` | 无 | 受配置和系统限制的可用线程数，工作线程内及解释器为 1 |
| `forRange(start, end, body)` | `void Function(int)` | 对每个下标调用一次 |
| `forChunks(start, end, chunkSize, body)` | `void Function(int, int)` | 按块传递起点和开区间终点 |
| `sumInt(start, end, map)`、`sumDouble` | `int Function(int)` 或 `double Function(int)` | 对映射结果求和 |
| `reduceInt(start, end, map, combine, initial)`、`reduceDouble` | map 同上，combine 接收两个同类型数值并返回同类型结果 | 分组归约，按下标顺序合并，初始值只参与一次 |

区间是 `[start, end)`，当 `start >= end` 时不会调用回调。分块接口严格使用正数 `chunkSize`，最后一块按终点截断。其余区间接口接受命名参数 `grainSize`，负数无效，0 使用默认粒度。非法粒度抛出 `RangeError`。当前原生实现按 2048 个下标起步，普通区间动态领取块，归约最多维护 256 个部分结果。归约结果按块号顺序合并，使用相同粒度时线程数不影响分组。

合并操作应满足结合律。浮点运算的分组可能带来舍入差异。回调可以读取捕获值，共享写入应限定在不相交区间或使用原子操作。已在工作线程内调用 Parallel 或 Panum 时，内层运算沿用当前线程。参见[用法与示例](../examples/stdlib_parallel.candle)及[性能对照](../benchmarks/panum/README.md)。

## `parallel section`

进入 `parallel` 时，所有无依赖的 section 均可运行。原生后端动态分配工作，实际并发数受可用 CPU、线程上限和就绪任务数限制。没有 `delay` 的区域直接使用线程池，不创建信号队列。离开 `parallel` 前会等待所有已启动的任务结束。

`signal(ready) { ... }` 先执行块内代码，成功结束时发布信号。发布前的写入对接收者可见。`delay(ready) section { ... }` 即刻进入就绪队列，有空闲线程时即可运行。它可以与生产者后续语句、其他消费者和独立任务重叠。没有空闲线程时，就绪任务会等待线程可用，发布信号不会抢占正在执行的任务。

- `ready` 可以换成其他合法标识符，例如 `data_ready_2`。信号名不接受字符串和数字字面量。
- 信号必须直接写在 section 内。同一作用域只允许一个发布者，可以有多个等待者。`delay(a, b)` 等待两个信号全部发布，每个 section 只执行一次。
- 每次进入并行区域都创建独立的信号状态。嵌套区域可以使用相同的信号名。
- 如果信号块在发布前抛出未处理的异常，对应信号不会发布。工作线程报告异常后停止领取新任务，已启动的任务会运行至结束，然后由发起线程传播异常。已发布的信号和已发生的副作用不会回滚。
- 发布后，生产者和消费者之间没有额外的先后保证。需要再次写入同一数据时，使用其他信号建立依赖或使用原子操作。等待线程在信号队列上休眠，不阻挡垃圾回收。
- 解释器提供单线程参考顺序，信号发布后优先运行新满足依赖的 section，再从生产者的下一条语句继续执行。原生执行时各任务的相对顺序可以不同。

参见[一对多通知](../examples/parallel_signal_demo.candle)、[嵌套依赖](../examples/parallel_signal_graph.candle)、[信号测试](../benchmarks/native/parallel_signals.py)和[无依赖并行测试](../benchmarks/native/parallel_sections.py)。

section 可只读捕获局部变量。编译器禁止直接写入外层局部变量。参见[捕获示例](../examples/parallel_section_capture.candle)。

## `parallel for`

第一版 Native 多核 lowering 支持 canonical 整型循环：

```candle
parallel for (int i = start; i < end; i++) {
    work(i);
}
```

循环体提升为隐藏的 `void(int)` 任务函数。Runtime 使用固定 worker 团队进行 cyclic scheduling：
worker `n` 从 `start + n` 开始，并以 worker 总数为步长继续领取迭代。

循环体可以使用迭代变量。原生后端会识别 `int` 和 `double` 归约，按目标变量的类型计算和合并结果。下面的循环读取外层数组和缩放系数，最终得到 `5.25`。

```candle
Array<double> a = Array<double>.arange(1.0, 5.0, 1.0);
double scale = 0.5;
double total = 0.25;
parallel for (int i = 0; i < 4; i++) {
    total += a._get_flat(i) * scale;
}
```

- 支持 `+=`、`-=`、`*=`，以及形如 `if (v < minimum) { minimum = v; }` 和 `if (v > maximum) { maximum = v; }` 的最小值和最大值归约。
- 归约表达式可以只读捕获外层局部变量。不要在求值期间修改共享数据，也不能读取本轮或其他归约的目标变量。普通的非归约 `parallel for` 仍使用只接收下标的任务函数。
- 每个 worker 处理连续区间并持有局部结果。合并时初值只参与一次，空区间保留初值。浮点加法和乘法的分组随线程数变化，末位可能与串行计算不同。
- 同一个循环中的多个独立归约会分开执行，每条归约语句各遍历一次区间。参见[整数归约](../examples/parallel_reduction_ops.candle)和[混合类型归约](../examples/parallel_double.candle)。
- 只要求整个数组之和时，直接使用 `a.sum()` 可以省去逐元素调用。可用 `python benchmarks/native/parallel_array.py --workers 12` 在同一份数据上比较五种求和方式。

## Join、异常与 GC 边界

- `parallel` 和 `parallel for` 都是结构化的：离开结构前必须 join 所有 worker；
- Runtime 会检测 worker panic 并向生成代码返回失败状态；
- 工作线程按需注册独立的 GC 根栈，嵌套的同线程任务共享该栈。收集器在工作线程全部停靠后扫描，最外层任务退出时注销；
- Interpreter 保留确定性顺序参考执行，Native 后端提供实际多核执行。

## 后续协议

完整 OpenMP 风格体验还需要：

- ~~更多 reduction 操作（乘法、min/max）~~ 已实现（乘法 / 减法 / min / max；见 `examples/parallel_reduction_ops.candle`）
- ~~多变量归约~~ 已实现（loop fission，每条可归约语句一个 worker 任务）
- ~~`atomic` 共享计数~~ 已实现（`Class.staticAtomic.add(1)`；非归约 parallel for 仍不支持捕获局部 AtomicInt）
- ~~任务失败的 Candle 异常传播与组取消~~ 已实现（worker 记录异常 + `cancelled` 标志，join 后在发起线程重抛，可被 `try/catch` 捕获）
- ~~跨线程 GC roots、safepoint 与 stop-the-world~~ 已实现（线程局部 pending-exception 槽注册为 GC root；safepoint 屏障由最后一个到达者执行 collect）

综合示例：`examples/parallel_agent_tools.candle`（解释器与原生后端输出逐字节一致）。
- 分块大小可通过 `Parallel.forChunks` 指定。

## 悬空 GC 根（已修）：worker 线程的 TLS 槽

**症状**：`examples/parallel_gc_stress.candle` 约 **50%** 崩在 `0xC0000005`
（访问冲突），输出为空。`parallel { section }` 串联 `parallel for` 时更容易出现
（4 个 worker 6/12，2 个 worker 0/12）。

**根因**：`pending_exception()` 把一个 `thread_local! { PENDING_EXCEPTION }`
**槽的地址**推进 `heap.roots`（好让异常对象不会被回收）。而并行 worker 是
`std::thread::scope` 每次临时创建的线程 —— 线程一退出，TLS 块就被系统释放，
那个地址成了悬空指针。之后 `ParallelRegionGuard::drop`（最后一个 region 结束时
无条件 collect）或下一次分配触发收集时，`collect()` 对每个根做
`std::ptr::read(root_address)` → 读到已释放的内存 → 访问冲突。

实测证据：第一个 region 结束后 `heap.roots.len() == 5`（1 个主线程根 + 4 个
worker 的 TLS 槽），第二个 region 后涨到 21 —— 而 `allocateStrings` 的
add/remove 在各条返回路径上都是配对的（16 / 64 次调用），所以泄漏的不是栈槽，
正是 TLS 槽。

**修法**：给 `PendingExceptionSlot` 加 `Drop`，在线程退出时把自己从
`heap.roots` 里 `swap_remove` 掉（加锁，不 panic —— 线程退出路径上再抛异常
会直接终止进程）。`crates/candle-runtime/src/parts/part_012_*.rs`。

**回归**：
- 单测 `a_dead_worker_thread_does_not_leave_a_dangling_gc_root`
  （起一个 worker 线程碰一下 `candle_rt_exception_set`，join 后断言
  `candle_rt_gc_root_count()` 回到基线，再 collect 一次不崩）。
- `examples/parallel_gc_stress.candle`：修复前 12 次里 6 次崩，修复后 **20/20**
  输出 `parallel-gc-ok`。

## `parallel { section }` 捕获外层局部（已实现）

**之前**：每个 section 被提升成无参数的独立函数（`__parallel_task_N`），
读任何外层局部都报

```
candlec: CIR lowering failed: native parallel task cannot capture outer local `outer`
```

于是 `parallel { section { print(outer); } }` 只能靠 `parallel for` 或者把值塞进
静态字段绕过去（`AgentParallel` 那套静态桥就是这么来的）。

**现在**：section 任务是**闭包**——和 lambda 完全同一套机制，不新造运行时设施。

| 层 | 改了什么 |
|---|---|
| `candle-cir/lower/parallel.rs` | `ParallelPlans.sections` 从 `Vec<Vec<String>>` 变成 `Vec<Vec<ParallelTask>>`（`function` + `captures` + `capture_types`）。新增作用域环境跟踪：进函数/方法/构造器时带参数表，块内 `Variable` 声明逐个进作用域，`for (int i = ...)` 的循环变量与 `foreach` 变量也进作用域。`build_task` 做自由变量分析（`collect_outer_names_*`）→ 捕获列表 → `rewrite_captures_*` 把名字改写成 `Expression::ClosureCapture`；提升出的函数 `is_closure = true`。 |
| `candle-cir/lib.rs` | `ParallelRun { functions: Vec\<String\> }` 改为 `ParallelRun { tasks: Vec\<ParallelTaskCall\> }`（`ParallelTaskCall { function, closure: Option\<ValueId\> }`）。 |
| `candle-cir/lower/part_003_lower_statement.rs` | `lower_parallel` 先为每个任务在**发起帧**里 `ClosureNew` 建环境（捕获表达式按普通表达式 lower，所以能看见外层局部/参数），再发 `ParallelRun`。 |
| `candle-codegen-llvm` | 任务函数按闭包签名声明（第一参数是隐藏的 `__closure` ptr）；发起处生成两个数组（代码指针 + 环境指针），调用 `candle_rt_parallel_run(tasks, envs, count)`（**3 个参数**，多了 envs）。 |
| `candle-runtime` | `candle_rt_parallel_run(tasks, environments, count)`；`parallel_run_with_workers` 收 `&[(usize, usize)]`，worker 用 `unsafe extern "C" fn(*mut CandleObject)` 调任务并把环境传进去。空捕获时环境是 `null`。 |
| 解释器 | 不用改 —— `execute_parallel` 本来就顺序执行 section，作用域天然可见。 |

**约束（有意为之）**：section 里**读**外层局部可以，**写**外层局部不行。

```
error: parallel section cannot write outer local `total` (sections run concurrently):
       use an AtomicInt, a shared object, or a `parallel for` reduction
```

因为 section 是真并发的 —— 写外层局部就是数据竞争（和之前 `parallel for`
归约必须用 `+=` / min / max 是同一条理由）。要共享计数就用 `AtomicInt`
（`examples/parallel_agent_tools.candle` 里 `C.hits.add(1)` 那套）或静态字段。

**`parallel for` 仍然 capture-free**：它提升出的任务是 `void f(int index)`，
运行时把迭代号当唯一实参传进去，没有环境槽。`parallel for` 体里读外层局部
仍报同一条错误 —— 这是**另一件事**，与 `parallel { section }` 无关
（这次只要求解掉 section 这条）。

**回归**：
- `candle-cir` 单测：`sections_may_read_outer_locals_through_a_closure_environment`
  （断言有 `ClosureNew`、捕获数 = 1、任务函数首参是 `__closure`、
  `ParallelRun.tasks[0].closure` 非空）、
  `sections_may_not_write_outer_locals`（赋值外层局部报错）。
- `examples/parallel_section_capture.candle`（已进 e2e，双后端**逐字节一致**）：
  捕获 int / String / List、形参、局部对象字段、`for` 循环变量、以及嵌套在 `if`
  里的 parallel。
- 存量 6 个 parallel 示例（`parallel_signals`、`parallel_reduction`、
  `parallel_reduction_ops`、`parallel_gc_stress`、`parallel_agent_tools`、
  `parser_parallel_strings`）输出不变。
- `cargo test --workspace --exclude grandeur` → 35 suites 全过；
  `cargo test -p candle-runtime` 31 passed。

## 原生执行与异常

- 同一调用线程上，连续且工作线程数相同的顶层并行区域复用线程池。实际工作线程数受任务数、可用处理器和 `parallel.max_workers` 限制。只有一份工作时可在调用线程直接运行。
- 嵌套并行区域使用独立的作用域线程，以避免等待自身所在线程池。此时各区域的线程数之和可能超过单个区域的配置上限。
- 已就绪的 section 没有固定输出顺序。某个任务抛出未处理异常时，运行时停止领取新任务，等待已启动的任务汇合后向调用者传播首个记录的异常。已开始任务的副作用不会回滚。
- 极值归约只接受能够证明比较项与赋值项相同的表达式。例如 `if (i > best) best = i;` 符合要求，而 `if (i > best) best = 2 * i;` 会被拒绝。复杂候选值可先存入循环内的局部变量。
- 验证用例见 [section 异常](../examples/parallel_section_exception.candle)。[原生基准](../benchmarks/native/README.md) 包含相同计算量的单线程和多线程运行。
