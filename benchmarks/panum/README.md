# Panum 与 Parallel 基准

## Web 定宽矩阵乘法

在同一台机器的 Chromium 中运行 [packed_web.candle](packed_web.candle)，比较本地安装版 Candle 0.1.3 的单线程与 4 线程 Web 构建。下面是每批 8 次 256 × 256 矩阵乘法的耗时，单位为毫秒。每种配置先预热一批，再取 5 批的中位数。每次乘法分配输出，读取一个元素做抽样校验。计时不含浏览器启动、Wasm 编译和首次线程池初始化。

| 输入 → 输出 | 1 线程 | 4 线程 | 加速比 |
|---|---:|---:|---:|
| Int8 → Int32 | 104 | 32 | 3.25× |
| Float16 → Float32 | 235 | 72 | 3.26× |
| Float32 → Float32 | 63 | 20 | 3.15× |
| Float64 → Float64 | 72 | 24 | 3.00× |

四线程构建包含页面主线程和 3 个实际参与计算的 Worker。两种构建中对应的抽样校验值均一致。64 × 64 的 Float32 小矩阵另测 128 次，耗时 15 和 9 毫秒。浏览器负载、CPU 调频和任务大小会影响结果。完整正确性检查见[边界与精度测试](../../lib/panum/tests/packed_kernel.candle)。

在 SDK 根目录分别构建后，依次运行下方两条服务器命令，在同一浏览器打开对应地址。服务器默认启用跨源隔离。使用开发者工具查看 `Candle.threads`，若显示 1，请检查响应头和浏览器的共享内存支持。

```powershell
bin/candle.exe build benchmarks/panum/packed_web.candle --release --target web --threads 1 -o build/web1
bin/candle.exe build benchmarks/panum/packed_web.candle --release --target web --threads 4 -o build/web4
python scripts/serve-web.py build/web1 --port 8081
python scripts/serve-web.py build/web4 --port 8084
```

## 定宽张量的单线程矩阵乘法

在 Ryzen 7 5800H 上，三个程序使用相同的 256 × 256 矩阵，元素为 `(7*i + 3*j) % 11 - 5`。初始化和一次预热后，连续进行 32 次矩阵自乘、分配输出并对全部结果求和。每次求和应为 558，最后一列的累计校验值应为 17856。下表为五次进程运行的中位数，单位为每 32 轮所用毫秒。

| 类型 | Candle 0.1.3 Release | Clang++ 18.1.8 | rustc 1.96.0 |
|---|---:|---:|---:|
| Int8 → Int32 | 20 | 25.96 | 20.86 |
| Float16 → Float32 | 20 | 未测 | 未测 |
| Float32 | 19 | 32.00 | 29.97 |
| double | 35 | 72.21 | 68.63 |

Candle 使用 `matmulFast`，其中浮点路径调用原生矩阵内核。C++ 和 Rust 对照均为编译器优化的 i-k-j 循环，未链接外部 BLAS。结果仅反映这些实现和输入规模，不适合作为语言整体速度排名。Candle 计时精度为 1 毫秒。

在 `benchmarks/panum` 打开 PowerShell，确保新版 Candle、Clang++ 和 rustc 在 PATH 中。以下命令将所有输出和临时配置放入新目录。

```powershell
$work = New-Item -ItemType Directory -Path (Join-Path $env:TEMP ([guid]::NewGuid()))
candle build packed.candle --release -o "$work\packed.exe"
clang++ -O3 -march=native -ffp-contract=off -std=c++17 packed.cpp -o "$work\cpp.exe"
rustc -O -C target-cpu=native packed.rs -o "$work\rust.exe"
Push-Location $work
$oldConfig = $env:CANDLE_CONFIG
try {
    $env:CANDLE_CONFIG = Join-Path $work 'candle.json'
    '{"parallel":{"max_workers":1}}' | Set-Content -Encoding Ascii $env:CANDLE_CONFIG
    1..5 | ForEach-Object {
        .\packed.exe
        .\cpp.exe
        .\rust.exe
    }
} finally {
    $env:CANDLE_CONFIG = $oldConfig
    Pop-Location
}
```

## Array<double> 与 Parallel

在 Windows x64、AMD Ryzen 7 5800H（8 核 16 线程）上使用 Candle `--release`。表内为每次运算的毫秒中位数，越小越快。最后一列为新版 1 线程耗时除以新版 8 线程耗时，反映同一实现提高并行度的收益。

| 任务 | 优化前 8 线程上限 | 新版 1 线程 | 新版 8 线程 | 多线程加速比 |
|---|---:|---:|---:|---:|
| 512 × 512 矩阵乘法与求和 | 673.000 | 12.667 | 3.000 | 4.22× |
| 逐元素非线性变换与求和 | 376.000 | 47.800 | 8.800 | 5.43× |
| 方差 | 298.000 | 0.375 | 0.145 | 2.59× |
| 点积 | 11.700 | 0.507 | 0.307 | 1.65× |
| 求和 | 0.167 | 0.140 | 0.073 | 1.91× |
| 数组相加与求和 | 11.700 | 3.188 | 2.813 | 1.13× |
| 1024 × 1024 转置与求和 | 14.900 | 6.094 | 2.750 | 2.22× |
| 256 项相加与求和 | 0.115 | 0.001875 | 0.001925 | 0.97× |
| 8 个显式 parallel section | — | 53.000 | 10.600 | 5.00× |
| Parallel.sumDouble | — | 73.800 | 10.200 | 7.24× |
| Array.parallelReduce | — | 2.213 | 0.475 | 4.66× |
| 256 轮短 parallel for，含启动 | 30.585 | 8.132 | 15.666 | 0.52× |

## 如何看这些结果

- 矩阵乘法旧版串行执行。分块、连续读取、AVX 和去掉输入复制先改善了单线程性能，随后多线程把 12.667 ms 降至 3.000 ms。旧版与新版 8 线程上限下约 224 倍的差距包含所有这些变化。
- 旧版方差会生成两个中间数组，且闭包逐元素注册和移除 GC 根，多个工作线程争用全局锁。新版直接分块累加离均差平方。旧版耗时中的锁竞争很大，这个算例的前后差距不能推广到任意统计计算。
- 对百万项的非线性变换，显式分段和标准库求和都能从多核受益。简单相加需要读写大量内存，增加线程的收益较小。新版 256 项数组直接串行执行，两种配置之间的小差异属于测量波动。
- 256 次独立的短循环每次只处理 4096 个整数。新版复用配置和线程，仍需逐次唤醒与汇合。该例单线程更快。如果计算之间相互独立，可以合并循环或用 `Parallel.forChunks` 批量分配工作。

## 方法与复现

[测试脚本](run.py) 为每种组合预热一轮，随后用固定种子随机交错测量 7 轮。每次启动新进程，脚本核对独立计算的期望值。整数和可精确表示的浮点结果必须完全一致，非线性结果使用相对容差 1e-10。共 [231 条正式样本](results-5800h.csv)，包含各批重复次数、整批时间、单次均摊时间和校验值。

[数组基准](bench.candle) 和 [并行基准](parallel.candle) 用 `now()` 计量批次，排除进程启动、输入构造和打印，包含运算期间发生的分配、回收和调度。预热与计时在不同进程，首次建池若发生在计时内也计入。毫秒计时器对小任务使用批量重复，旧版较慢并且临时数组会累积，故每批次数较少。旧版矩阵、映射、方差每批各一次，新版每批分别 12、5、200 次。比较的是重复调用的均摊成本，单次冷启动延迟需另测。[短循环基准](../native/team.candle) 由 Python 计量整个进程，校验和为 5861914705920。

除表中注明的规模，输入长度均为 1,048,576。数组默认为全 1，方差测试将第一个值改为 1,048,577。非线性计算依次执行 sin、exp、cos、exp、sin、sqrt。section 与 Parallel.sumDouble 都计算 1 至 8 各 131,072 次。前者构建分段结果后求和，后者按下标直接求和。自定义归约以 7 为初值，验证初值只加入一次。

旧版数组可执行文件在本轮修改 Panum 前由当时工作区构建，短循环对照在加入配置缓存前构建。两者均为本机留存的中间版本，未单独提交。旧版 Rayon 使用 `RAYON_NUM_THREADS`，新版使用 `CANDLE_CONFIG` 中的 `parallel.max_workers`。脚本设置相同的线程上限，实际参与计算的线程数受任务规模影响。

在仓库根目录运行以下命令。结果保存在 `build/panum-bench/timings.csv`。只测当前版本时使用第一行。如果留有同一测试源码构建的旧版 `bench.exe` 与 `team.exe`，可使用第二行。

```powershell
python benchmarks/panum/run.py --workers 8 --rounds 7
python benchmarks/panum/run.py --workers 8 --rounds 7 --baseline-bin build/panum-bench/previous
```

[Panum 用法](../../lib/panum/README.md) · [Parallel 标准库](../../lib/README.md) · [Candle、C++、Rust 整数任务对照](../native/README.md)
