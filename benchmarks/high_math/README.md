# high_math 数值基准

在 SDK 根目录运行 `python benchmarks/high_math/compare.py`。Python 侧需要 NumPy、SciPy、mpmath 和 threadpoolctl。Windows 上安装 Cython、clang-cl 和 MSVC 链接工具后可加 `--compiled`，再测 SciPy 的 [Cython 求根接口](https://docs.scipy.org/doc/scipy/reference/optimize.cython_optimize.html) 与 [LowLevelCallable 积分回调](https://docs.scipy.org/doc/scipy/reference/generated/scipy.integrate.quad.html)。结果写入 `build/high_math/results.json`，包含每轮耗时和精度扫描。

## 测量方式

- 使用 SDK 的 `candlec build --release`。输入构造、编译、进程启动和预热不计时。每种工作负载运行五批，按每次操作的耗时取中位数。Candle 使用毫秒计时器，短任务通过批量循环计时。
- 数值类型为双精度。Candle 设置最大工作线程数和 `RAYON_NUM_THREADS`，Python 使用 threadpoolctl 限制 BLAS 线程数。实际使用的核心数由各自运行库调度。
- 求根解 cos(x) = x，区间 [0, 1]，两边传入 1e-12 容差。积分为 x² sin(x) 在 [0, π] 上的定积分，绝对容差 1e-10。Candle 使用自适应 Gauss–Kronrod 7/15，SciPy 使用 quad。编译回调组的求根循环由 Cython 执行，积分仍从 Python 调用 quad。
- 常微分方程为 y′ = −y，y(0) = 1，终点为 5。两边都保留自适应步点，最大步长 0.1，绝对容差 1e-9。SciPy RK45 另设相对容差 1e-13。该样例只代表单变量非刚性问题。
- 矩阵元素为相同的确定性有理数，主对角线加 n。求解取 b = A·1，乘法计算 A·A。计时含输出求和，校验和用于检测结果异常，不能替代逐元素残差或病态矩阵测试。
- 精度扫描独立于计时。用 mpmath 的 60 位十进制精度计算参考值，对比 0 至 100 整数点的 J₀ 及 0 至 5 间隔 0.05 的 erf。

## 本机结果

Ryzen 7 5800H，Windows，Candle 0.1.1，NumPy 2.3.5，SciPy 1.16.2，OpenBLAS。下表未标注时为单线程。

每行给出同一任务每次调用的时间中位数。旧版是本轮修改前保留的测量。新版与右侧参考实现在本轮交替计时。

| 任务 | Candle 旧版 | Candle 新版 | NumPy 或 SciPy | SciPy 编译回调 |
|---|---:|---:|---:|---:|
| Brent | 1.92 µs | 0.464 µs | 12.76 µs | 0.118 µs |
| 定积分 | 19.46 µs | 1.32 µs | 6.06 µs | 2.50 µs |
| ODE | 2.42 ms | 1.162 ms | 3.054 ms | — |
| 128 阶线性方程组 | 23.4 ms | 0.124 ms | 0.131 ms | — |
| 256 阶矩阵乘法 | 1.54 ms | 0.867 ms | 0.691 ms | — |
| 256 阶矩阵乘法，8 线程 | 0.554 ms | 0.512 ms | 0.310 ms | — |
| 1024 阶矩阵乘法 | 99.0 ms | 46.33 ms | 47.09 ms | — |
| 1024 阶矩阵乘法，8 线程 | 21.67 ms | 15.89 ms | 14.64 ms | — |

在本机这组输入上，稠密求解和 1024 阶矩阵乘法与 OpenBLAS 的耗时相差不到 10%。256 阶矩阵乘法和编译回调求根仍有差距。不同尺寸、处理器和线程数会改变结果。编译回调和 Python 调用的计时边界见上文。

## 正确性与规模

- J₀(50) 原先为 2351.2871，修正后为 0.055812327669251816。扫描点上 J₀ 与 erf 的最大绝对误差分别为 5.55×10⁻¹⁷ 和 2.22×10⁻¹⁶。
- 在 SDK 根目录执行 `python scripts/test-high-math.py --web --reference`。Web 部分需要 Playwright 和 Chrome，参考值部分需要 SciPy。该脚本验证原生程序、解释器和浏览器的运行结果，并在原生程序上比对 1,140 个特殊函数值。
- 用 `candlec build benchmarks/high_math/mesh.candle --release -o build/high_math/mesh.exe` 构建一维 Poisson 示例并运行。100,000 个单元的装配与求解耗时 80 ms，进程峰值工作集约 15.5 MiB，最大节点误差 1.15×10⁻⁸。这是单次测量。
