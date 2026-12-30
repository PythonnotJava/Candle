# Candle DevTools

Candle DevTools 是用 Candle 和 Grandeur 写的 Windows 原生查看器。它可以在本地分析程序退出时生成的运行记录，也可以直接查看普通 EXE 和 DLL 的文件组成。使用 SDK 时无需启动服务器或安装浏览器插件。

## 安装可选扩展

从 SDK 根目录将 [DevTools](https://github.com/Spiritst/devtools) 放入 `extensions/devtools`。构建查看器之前请安装 [Grandeur](https://github.com/Spiritst/grandeur) 并构建 CPU 渲染器。若只采集数据，可用 `-ProfileOnly` 跳过查看器和 Grandeur。使用二进制 SDK 时，向扩展构建脚本传入 `-SourceRoot <Candle 源码目录>`。

## 从一个并行程序开始

在 SDK 根目录运行下面的命令。示例程序会计算三个批次，每批包含四个 section，通过 `ready` 和 `tiles` 发布中间结果。程序输出应为 `21327467961`。

```powershell
candlec profile extensions/devtools/lib/pipeline.candle --open
```

打开概览后，选择「并行」，观察 Section 0 发布 `ready` 后如何继续计算，Section 1 如何利用这个信号开始处理数据。切到「异步」能看到三次延时。若要观察更多回收事件，可在临时 PowerShell 会话中设置 `$env:CANDLE_GC_THRESHOLD=1400` 再跑一次。改变 GC 阈值会影响性能数据。

```powershell
candlec profile app.candle -o build/app.ctrace -- --input data.txt
candlec devtools build/app.ctrace
candlec devtools
```

采集命令构建并运行本地 Release 程序，把 `--` 后面的参数交给程序。程序标准输出保持原样，摘要写入标准错误。默认记录位置为当前目录下的 `build/devtools/<文件名>.ctrace`。同名记录在新记录写完后替换。要保留多次结果，请使用不同的 `-o` 路径。服务程序需要正常停止，强制终止、原生崩溃或断电时可能没有记录。

## 选取采集范围

| 命令 | 适合场景 |
| --- | --- |
| `candlec profile app.candle --open` | 完整函数计时、调用树和 Grandeur 回调统计 |
| `candlec profile app.candle --timeline --open` | 重点检查并行任务、Future 和 GC，省去逐函数计时 |
| `candlec profile app.candle --focus decode,render --open` | 只计时符号中包含 decode 或 render 的 Candle 函数 |
| `candlec profile app.candle --events 60000` | 加大时间线容量。默认 24000，范围 64 至 100000 |
| `candlec profile app.candle --grandeur cpu` | 在原生 2D 软件渲染器上测量界面。默认使用 auto |
| `candlec profile server.candle --mcp` | 使用 MCP 入口。运行信息走标准错误，保留标准输出给协议 |

`--focus` 按编译后的可达函数名区分大小写匹配。多个片段用逗号分隔且不加空格。若没有匹配的可达函数，编译器会报错。此模式和 `--timeline` 互斥，均不记录界面回调。未选中函数耗费的时间算在最近的已选中调用者中。

逐调用计时会干扰程序，尤其是把大量工作拆成纳秒级小函数时。先用完整模式确定候选热点，再用 `--focus` 计时外层操作，最后用不采集的 Release 程序对照。并行执行顺序、GC 时机、线程调度和处理器频率也会影响结果。

## 如何读报告

| 页面 | 数据含义 |
| --- | --- |
| 概览 | 从采集入口到运行时关闭前的墙钟时间，Windows 进程内所有线程的用户和内核 CPU 时间，峰值工作集以及 GC 暂停总量。很短的运行可能在系统计时粒度内显示为横线 |
| 函数 | 同一线程的调用路径按累计时间绘制火焰图。自身耗时扣除了已记录的直接子调用，仍包括等待、调度和采集开销。并发线程的累计值可高于程序运行时间。递归会重复计算各层累计耗时 |
| 并行 | Team 是任务组，Worker 是工作线程在该组的执行区间。Section 是实际执行段。Range 表示连续区间，Stride 表示循环起点和步长。线程编号只在当前报告内有效 |
| 内存 | GC 前后对象数量、按类型汇总的退出前快照、上次 GC 后的存活数量、类型间引用次数。退出前仍驻留的对象可能已经不可达。可计量堆仅覆盖已知对象及部分缓冲区，不能据此判定泄漏 |
| 异步 | Future 从创建到完成或失败的生命周期，包括 Timer、Suspend、Await 和 Resume。Await 记录从挂起到恢复的实际区间。程序捕获了异常时仍可见失败事件 |
| 帧分析 | Grandeur 主循环调用 Candle 回调的耗时、常用绘制接口和 API 调用次数。16.67 ms 是参考线。这里没有测量 GPU 完成时间、屏幕刷新或控件树布局 |
| 体积 | 采集版可执行文件在磁盘上的字节数及各个 PE 分区的文件大小和虚拟大小。最终交付大小请直接打开未插桩的 EXE 或 DLL |

信号等待区间从任务组的依赖队列建立起算，持续到信号发布并解除相应依赖。任务可能还要等其他信号或空闲线程。该区间不等于线程休眠时间。查看多个同名或嵌套信号时可用任务组编号区分实例。

时间线达到容量后仍保留函数汇总和堆快照，底部和命令行会提示丢弃数量。调用树最多保留 24000 个路径节点，达到上限后函数总量仍会继续累计。记录中包含程序名、函数名、类型名、信号名和性能数据，不保存命令行参数、对象地址或字符串内容。对外分享前请检查名称是否涉及敏感信息。

## 交互与导出

- 数字键 1 到 7 或左右方向键切换页面。O 打开文件，S 保存当前视图，Home 重置当前页，Esc 回到概览。
- 在时间线上滚轮缩放，按住拖动平移，双击复位。将指针移到左侧标签区滚动可切换可见轨道。悬停查看详情，单击固定事件。
- 点击火焰图区块进入相应调用路径，再点击选中的根区块可回到上一级。点击函数表头按调用次数、自身耗时、累计耗时或最长单次耗时排序。
- 使用表格上的滚轮或 PageUp 和 PageDown 浏览更多记录。内存页可在对象类型和引用关系之间切换。

直接分析二进制文件会读取文件头和分区表，不执行程序。离线导出生成 1240 × 820 的 PNG，末尾参数为从 0 开始的页码，依次对应概览、函数、并行、内存、异步、帧分析和体积。

```powershell
candlec devtools build/app.exe
./extensions/devtools/bin/candle-devtools.exe --png build/app.ctrace overview.png 0
./extensions/devtools/bin/candle-devtools.exe --png build/app.exe size.png 6
```

## 从源码构建和验证

```powershell
./scripts/install-sdk.ps1
./extensions/devtools/build.ps1
python extensions/devtools/tests/test-devtools.py --gui --bench
python scripts/test-native-cache.py
```

查看器源码位于 [DevTools](https://github.com/Spiritst/devtools/tree/main/lib)，[测试脚本](https://github.com/Spiritst/devtools/blob/main/tests/test-devtools.py) 会使用临时目录。GUI 测试需要 Windows 桌面会话，基准测试会轮换运行普通 Release 和三种采集方式，预热一轮后报告五轮中位数，计时区间不含编译、启动和记录写入。

普通构建与采集构建使用独立运行库和缓存。采集命令适用于原生程序，包括通过标准库运行 Wasm 模块的原生程序。浏览器内运行的 WebAssembly、解释器和远程进程暂不支持采集。
