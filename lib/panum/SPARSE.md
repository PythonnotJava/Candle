# 稀疏矩阵与直接法

用 `import panum.sparse_factor;` 单独导入，或通过 `panum.linalg`、`panum` 使用。矩阵采用零基索引。以下例子替换首列，复用原来的分解，再恢复到换列前的状态。

```candle
import panum.sparse_factor;

int main() {
    SparseMatrix a = SparseMatrix.fromCOO(2, 2, [0,0,1,1], [0,1,0,1], [4.0,1.0,1.0,3.0]);
    SparseLU f = SparseLU.factor(a);
    Array<double> b = Array<double>.from_list([6.0,7.0]);
    print(f.solve(b).get([0]));   // 1
    int saved = f.updates();
    f.replaceColumn(0,[2.0,1.0]);
    print(f.solve(b).get([0]));   // 2.2
    f.rollback(saved);
    print(f.refine(a,b).get([0])); // 1
    return 0;
}
```

## [存储与乘法](sparse.candle)

- `SparseCOO(rows,cols)` 使用 `add(i,j,v)` 追加坐标。转为 `toCSR()` 或 `toCSC()` 时合并重复项，剔除抵消后的零项。
- `SparseMatrix` 使用 CSR，第 i 行位于 `[rowStart(i),rowStart(i+1))`，读取 `columnAt(p)` 和 `valueAt(p)`。调用 `toCSC()` 获得独立列存储，或用 `SparseCSC.fromCSC(...)` 导入列指针、行号和值。列访问用 `columnStart(j)`、`rowAt(p)` 和 `valueAt(p)`。已有的 `SparseMatrix.fromCSC(...)` 仍返回 CSR。
- `a.toBSR(blockSize)` 将方形块按行压缩，右侧和下侧边界块补零。块内部按行存储。建议仅在块内非零项较集中时使用，避免大块补零带来的内存开销。
- CSR、CSC 和 BSR 均支持 `matVec(x)`。CSR 和 CSC 的 `matVecInto(x,y,transposed:false)` 可复用两个独立的 `List<double>` 缓冲区。设置 `transposed:true` 可直接计算 Aᵀx。CSR 的 `cg(b)` 复用工作向量，回代核实实际残差。CSR 的 `matMul(x)` 接受形状为 `[cols,k]` 的稠密右端项，按输出行分块。三角方程使用 `a.solveTriangular(b,lower:true,unit:false)`，要求 b 为向量。单位对角可以省略，显式提供时必须为 1。

## [分解与求解](sparse_factor.candle)

| 接口 | 数值方法和限制 |
|---|---|
| `SparseLU.factor(a)`、`SparseLU.fromCSC(c)` | 按列消元，沿 L 的稀疏图遍历列依赖，部分行选主元。原始矩阵满足 `P A = L U`，用 `permutation()`、`lower()` 和 `upper()` 读取初始分解。 |
| `SparseLDLT.factor(a)` | 对称矩阵的单位下三角 L 与对角 D。使用一阶主元，允许负主元。若出现零主元，可改用带换行的 LU。 |
| `SparseCholesky.factor(a)` | 严格对称正定。内部只存 L 和 D，`lower()` 返回含对角缩放的 Cholesky 因子。 |
| `SparseQR.factor(a,tolerance:1e-13)` | 针对满列秩高矩阵或方阵，用稀疏 Givens 旋转求最小二乘解。按每列原始最大绝对值判断秩。`applyQ(b)` 计算 Qb，`applyTranspose(b)` 计算 Qᵀb，最后 m−n 行为正交残差分量。 |

`solve(b)` 支持向量和多列矩阵，每个右端项独立求解。多列时可指定 `grainSize` 作为每块的列数，0 自动选择，设为总列数可串行执行。并行期间须保持分解对象只读。使用 `SparseLU.solveTranspose(b)` 解转置方程。对性能敏感的循环可以复用 `List<double>`，调用 `solveInPlace(x)` 或 `solveTransposeInPlace(x)` 直接覆盖 x。

`replaceColumn(j,column)` 接收原始列 a。当已知当前基矩阵 B 对应的 B⁻¹a 时，使用 `update(j,transformed)` 或 `updateSparse(j,indices,values)` 追加一个乘积形式的逆更新。稀疏版本要求行号不重复且含非零主元。用 `rollback(saved)` 恢复更新深度。回退仅移动活动边界，可复用已分配的缓冲区。长期追加更新可能积累舍入误差，应按残差和填充程度重新分解。调用 `f.refine(current,b,iterations:3,tolerance:1e-14)` 时传入**包含所有换列的当前矩阵**，用补偿求和计算残差，仅接受残差无穷范数下降的校正。

算法没有预先分配 n×n 稠密矩阵，实际内存取决于消元填充和保存的旋转数量。当前使用自然列顺序。[直接法测试](tests/sparse_direct.candle) 覆盖重排、换列、回退、拒绝奇异输入和多列求解。[规模测试](tests/sparse_scale.candle) 比较两万阶三对角矩阵的串行与并行求解。
