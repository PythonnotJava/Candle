# Panum 数值计算

Candle 自动加载 [Array<double>](array_bootstrap.candle)。用 `import panum;` 加载全部数值模块，或按需导入 `panum.array`、`panum.stats`、`panum.linalg`、`panum.fft` 和 `panum.random`。这些入口和原有的 `_bootstrap` 导入指向同一套实现，可以混用。当前运行时使用连续、行优先的双精度浮点存储，`DType.Double` 的值为 2。

```candle
import panum;

int main() {
    Array<double> x = Array<double>.arange(1.0, 7.0, 1.0);
    Array<double> a = x.reshape([2, 3]);
    Array<double> gram = LinAlg.matmul(a, a.transpose());
    print(gram.get([0, 1]));  // 32
    print(Stats.median(x));   // 3.5
    double bias = 2.0;
    Array<double> y = x.parallelMap(lambda (double v) => (v + bias).sqrt());
    print(y.parallelReduce(lambda (double a, double b) => a + b, 1.0));
    return 0;
}
```

## 数组

| 用途 | 接口 | 约定 |
|---|---|---|
| 构造 | `zeros`、`ones`、`full`、`eye`、`from_list`、`from_nested` | 嵌套列表每行长度相同 |
| 采样 | `arange(start, stop, step)`、`linspace(start, stop, num)` | 前者不含 stop，要求端点和步长有限，允许负步长。后者要求 num 非负，在 num ≥ 2 时包括两端，num 为 1 时仅含 start |
| 形状与访问 | `shape`、`ndim`、`size`、`dtype`、`get`、`set`、`copy`、`reshape`、`flatten` | 下标从 0 开始，每个维度单独检查。重塑保留元素总数 |
| 逐元素 | `add`、`sub`、`mul`、`div`、`pow`、`sqrt`、`exp`、`log`、`sin`、`cos` | 两个数组必须同形 |
| 归约 | `sum`、`mean`、`var`、`std`、`min`、`max`、`argmin`、`argmax` | 全数组归约，返回的索引是行优先扁平下标。样本方差用 `var(ddof: 1)` |
| 线性代数 | `dot`、`matmul`、`matmulFast`、`solve`、`transpose` | dot 对同形数组逐项乘加，矩阵乘法要求二维且内维相等，转置要求二维 |
| 自定义 | `parallelMap`、`parallelReduce` | 映射保持元素位置，归约按原顺序合并，初值仅用一次 |

普通赋值共享同一个数组。`copy()`、`reshape()` 和 `flatten()` 产生独立结果，可共享底层数据直到发生写入。底层 `_view` 支持正负步长，非连续视图会复制。空形状 `[]` 表示一个标量，有长度为 0 的轴时元素总数为 0。

空数组的 sum 为 0，min 为正无穷，max 为负无穷，parallelReduce 返回初值。形状或缓冲区不匹配、无效的扁平索引等原语错误抛出 `RangeError`。多维索引越界、空数组均值、非法自由度、零步长等接口错误抛出 `MathRangeError`。

## 并行策略

- 原生后端与 [Parallel 标准库](../concurrent/parallel.candle) 共用工作线程和 `parallel.max_workers`。数组操作在已有工作线程内执行时沿用外层并行度。解释器顺序执行。
- 大数组的逐项四则运算和填充从 65,536 个元素起使用并行路径。分块数值归约从 262,144 个元素起使用并行路径。自定义回调从 8,192 个元素起分块。矩阵乘法按计算量和可分配的行数决定。阈值属于当前实现，应用无需依赖它们。
- `sum`、`dot` 和方差按固定 8,192 元素分块、8 路累加，再按块号合并，线程数不会改变合并顺序。与逐项左折叠可能有浮点尾差。自定义归约要求满足结合律，分组会随并行度变化。
- 把多个逐项变换写进一个 `parallelMap` 可以少分配中间数组。点积与方差已有专用实现。回调应为纯函数，避免写共享状态。工作线程抛出的异常可以在外层捕获。
- x86-64 上的矩阵乘法检测 AVX 支持，其他环境走可移植内核。无需安装 BLAS。转置按块访问，两者都支持矩形和空矩阵。

## 矩阵和线性方程组

`import panum.linalg;` 或 `import panum;` 可直接使用 [Mat](mat.candle)、[Tridiagonal](banded.candle) 和 [SparseMatrix](sparse.candle)。矩阵均以二维 `Array<double>` 表示。原先导入 `high_math.mat` 的代码可继续使用。

```candle
import panum.linalg;

int main() {
    Array<double> a = Mat.of([[4.0, 1.0], [1.0, 3.0]]);
    Array<double> b = Array<double>.from_list([6.0, 7.0]);
    print(a.solve(b).get([0]));   // 1
    SparseMatrix s = SparseMatrix.fromCOO(2, 2, [0,0,1,1], [0,1,0,1], [4.0,1.0,1.0,3.0]);
    print(s.cg(b).get([1]));      // 2
    return 0;
}
```

- `a.solve(b)`、`Mat.solve(a,b)` 和 `LinAlg.solve(a,b)` 使用带部分选主元的 LU。支持形状为 [n] 或 [n,k] 的右端项，保留原始输入。求逆、伪逆和条件数等接口见 Mat。
- `a.matmul(b)` 依次累加每一项。`Mat.mul`、`LinAlg.matmul` 和 `a.matmulFast(b)` 可以使用分块及融合乘加。原生 x86-64 上自动检测 AVX2 和 FMA，其他架构也有通用实现。末位可能有舍入差异，跨后端比较时请设置容差。
- `Tridiagonal.factor(lower,diag,upper)` 支持相邻行交换，两个副对角线可按长度 n−1 传入，也可补齐为 n。可重复调用 `factor.solve(rhs)` 求解不同的向量。分解与每次求解均为 O(n)。
- `SparseBuilder` 可逐项装配。`fromCOO`、`fromCSR` 和 `fromCSC` 支持零基索引，合并重复项并使用 CSR 存储。`matVec` 和 `transpose` 无需转成稠密矩阵。`cg(b, tol: ..., maxIter: ...)` 使用 Jacobi 预条件共轭梯度法，要求对称正定，收敛时复核真实残差。

## 可选模块和限制

[Stats](stats_bootstrap.candle) 提供中位数、加权平均、相关与协方差、线性回归斜率、多项式拟合与求值、双样本 t 统计量、滑动平均和归一化。`Stats.pearson` 要求两组数据各自存在差异，常量输入会抛出 `MathRangeError`。t 检验返回统计量。滑动平均维护窗口和，时间复杂度为 O(n)。

[LinAlg](linalg_bootstrap.candle) 提供矩阵与向量运算、范数、Cholesky、行列式、求解、逆矩阵、矩阵幂、截断级数矩阵指数、奇异值、秩和条件数。`lstsq` 用 Householder QR 同时变换一个或多个右端项，要求行数至少等于列数且满列秩。奇异值通过单侧 Jacobi 旋转求得。`svd`、`qr`、`eig`、`lu`、`eigh` 均已实现：

| 分解 | 返回 | 说明 |
|---|---|---|
| `lu(A)` | `LuResult(lu, piv, sign)` | 列主元，`P A = L U`，打包在一个 n×n 矩阵里（严格下三角是 L，上三角是 U） |
| `qr(A)` | `QrResult(q, r)` | Householder，`A = Q R`，支持 m×n |
| `eigh(A)` | `EighResult(values, vectors)` | 对称矩阵，循环 Jacobi，特征值升序，V 的列是单位特征向量 |
| `svd(A)` | `SvdResult(u, s, vt)` | 单侧 Jacobi，`A = U diag(s) Vt`，奇异值降序；m≥n 时 U 是 m×n、Vt 是 n×n，m<n 时反之 |
| `eig(A)` | `EigResult(real, imag, vectors)` | 一般实矩阵：Hessenberg 化 + Wilkinson 位移 QR；复特征值成共轭对出现（`imag` 非零），此时对应特征向量列为零 |

`svd` 的 `s` 长度是 `min(m, n)`，不是补零到 n。`eigh` 只读上三角。

[FFT](fft_bootstrap.candle) 通过 `import panum.fft;` 加载。实向量的频谱用形状 [n, 2] 分别保存实部和虚部。长度为 2 的幂时使用 radix-2，其他长度用并行分块的直接 DFT，复杂度为 O(n²)。逆变换接受共轭对称的频谱。二维变换、Welch、STFT 和频谱图暂不支持。

[Random](random_bootstrap.candle) 通过 `import panum.random;` 加载。`Random(seed: 123)` 创建独立的 MINSTD 伪随机序列，适合可重复的数值示例。禁止用于安全凭据。支持均匀、正态、指数、Gamma、Beta、泊松、二项和几何采样，以及洗牌和无放回抽样。离散标量返回 int。由于当前只支持双精度存储，原先草案中的离散数组接口返回 `Array<double>`，其中保存整数值。整数采样区间最大宽度为 2147483646，超过双精度精确整数范围的数值转成数组元素时可能舍入。多线程任务应使用独立的生成器。

[数值边界测试](../../examples/panum_numeric.candle) · [数组回归](../../examples/panum_regression.candle) · [统计示例](../../examples/panum_stats.candle) · [线性代数示例](../../examples/panum_linalg.candle) · [频谱示例](../../examples/panum_signal.candle) · [随机示例](../../examples/panum_random.candle) · [可复现基准](../../benchmarks/panum/README.md)
