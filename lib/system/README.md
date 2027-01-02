# 系统信息和实时采样

`import system;` 可在 Windows x64 读取本机的系统、CPU、内存、卷和网卡数据。原生程序和解释器共用一套实现，无需安装第三方包。用 `System.supported()` 检查是否能访问系统计数器。

## 读一次还是连续读

```candle
import system;

int main() {
    print(System.os() + " " + System.version() + " " + System.architecture());
    if (!System.supported()) { return 0; }
    SystemSnapshot first = System.snapshot(disks: false, network: false);
    print(first.cpu.name);
    print(first.memory.available);
    sleep(500);
    SystemSnapshot next = System.snapshot(disks: false, network: false);
    print(next.cpu.usage);
    return 0;
}
```

在命令行可直接采样。上述示例里的 `sleep` 会暂停调用线程。窗口程序请改用 [SystemMonitor 示例](examples/dashboard.candle) 中的后台采样器，在定时器或帧回调里调用 `poll()`。

```candle
SystemMonitor monitor = SystemMonitor(intervalMs: 500);
try {
    // The timer in a desktop UI replaces this loop.
    for (int i = 0; i < 60; i++) {
        sleep(20);
        SystemSnapshot? latest = monitor.poll();
        if (latest != null) { print(latest!.memory.used); }
    }
} final {
    // Keep the monitor between frames. Close it when the owning view goes away.
    monitor.close();
}
```

后台线程立即开始采样。每个采样器只保留最新的一份未读数据。`poll()` 没有新值时立即返回 `null`，`sequence` 跳号表示有更新覆盖了旧值。速率对应后台最近两个相邻样本，实际间隔见 `intervalMs`。每个进程的 `SystemMonitor` 和 `ProcessMonitor` 合计最多 32 个，间隔范围为 50 至 3600000 毫秒。退出时调用 `close()` 会唤醒等待中的线程，并等待正在执行的系统查询完成。重复关闭安全。

| API | 返回值 |
| --- | --- |
| `System.os()`、`architecture()` | 运行目标和程序架构 |
| `System.hostname()`、`version()` | 计算机名、内核版本号 |
| `System.uptime()` | 系统启动以来的毫秒数 |
| `System.cpu()` | `CpuInfo`，型号、物理核与逻辑核数量、频率、总使用率与各逻辑处理器使用率 |
| `System.memory()` | `MemoryInfo`，物理内存、提交量、缓存、分页池、非分页池、进程数、线程数和句柄数 |
| `System.disks()` | `List<Disk>`，本地固定卷的容量、空闲空间、调用者可用空间、读写、队列、活动率和响应时间 |
| `System.interfaces()` | `List<NetworkInterface>`，接口索引、名称、描述、状态、MTU、累计字节数和吞吐量 |
| `System.snapshot()` | 一组数据及 `errors`，可传 `disks: false`、`network: false` 跳过不需要的设备 |
| `SystemMonitor(...)` | 独立采样器，接受与 `snapshot` 相同的设备开关和 `intervalMs` |

## 读数口径

- 各种同步查询在同一线程上按所选指标组合分别保存上一份采样。请保持两次调用的参数一致。两个仪表需要互不影响时，各用一个 `SystemMonitor`。
- 首次采样、设备变化、计数器重置或数据不可用时，对应使用率或速率为 `-1`。有效的空闲读数为 `0`。操作系统不提供的频率、核心数用 `0` 表示。采集失败的分项见 `errors`。
- CPU 使用率按非空闲时间计算，范围为 0–100。频率来自系统电源管理信息，单位 MHz，可能是标称值。任务管理器的采样时刻和计算口径可能不同。
- 内存和容量单位为字节。`used` 等于 `total - available`。缓存与其他类别可能重叠，不能直接相加。系统可用物理内存总量可能低于所有内存条的标称容量。
- 磁盘按带盘符的本地固定卷展示，只读查询不要求提升权限。容量受磁盘配额影响。`responseMs` 按完成的 I/O 次数取平均，无完成请求时为 `-1`。物理设备清单请用独立的 `hardware` 包。
- 磁盘和网络的速率为字节每秒，网卡链路容量为比特每秒。列表包含虚拟、离线及回环接口，直接相加可能重复计数。
- 浏览器和独立 Wasm 的主机监控不可用，`supported()` 为假，`uptime()` 返回 `-1`，查询采样或启动监控会抛出 `StateError`。其他未实现主机计数器的目标也可通过能力查询判断。

相关接口见 [process](../process/README.md)。在 SDK 根目录运行 `candle run lib/system/tests/counters.candle --release` 检查桌面端，`tests/sandbox.candle` 用于 Web 与独立 Wasm。
