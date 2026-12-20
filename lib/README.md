# Candle 标准库源码

该目录保存**用 Candle 自身编写和声明的标准库**。编译器与 Runtime 中只保留无法用普通 Candle 表达的底层原语。

目录约定：

```text
lib/
├── core/          Object、Type、String 与 Prelude 全局函数
├── collection/    Iterable、Iterator、Collection、List、Set、Map
├── io/            文件与流
├── concurrent/    Future、Stream、Task 与 parallel 支撑 API
└── http/          HTTP 客户端请求、响应与异常 API
```

`core` 和 `collection` 中指定的 Prelude 类型由编译器隐式注册，用户无需 import。当前 `.candle` 文件先作为标准库公开 API 的规范源；随着 native/ellipsis 声明和接口机制完善，会逐步由编译器直接加载和编译。

---

## 可用层（可 import、已跑通）

以下文件**已经被 `candlec` 真正加载并执行过**（`lib/stdlib_demo.candle` 是它们的验收用例，
解释器与原生后端输出逐字节一致）：

| 文件 | 提供 | 用法 |
|---|---|---|
| `lib/core/string_ext.candle` | `reflect String` 扩展：`repeat` / `split` / `trim` / `indexOf` / `containsSlow` / `replaceAll` / `padLeft` / `compareTo` | `import core.string_ext;` |
| `lib/core/list_ext.candle` | `List<int>` 顶层工具：`sumInts` / `maxInt` / `minInt` / `sortedInts` / `reversedInts` / `joinInts` / `indexOfInt` | `import core.list_ext;` |
| `lib/core/convert.candle` | `intToString` / `stringToInt` / `boolToString` / `charToString` | `import core.convert;` |

`lib/stdlib_demo.candle` 是验收脚本：

```bash
candlec run lib/stdlib_demo.candle --backend interpreter
candlec run lib/stdlib_demo.candle
```

### `reflect List<T>` 现在可用了

早期 `reflect List<int> { ... }` 能过 `check`，但运行时会报 `unknown method`——
单态化把扩展目标改写成了具体类名 `List__int`，而 CIR / 解释器的 extension
查找只匹配未特化的 `List`。现已按「去掉 `__` 后缀比基名」修好，
两种后端都可用，方法和 getter 都支持（见 `examples/reflect_generic.candle`）：

```candle
reflect List<int> {
    int sumOf() { ... }
    int firstOrZero => this.isEmpty ? 0 : this[0];
}
reflect List<String> {
    String joinWith(String separator) { ... }
}
```

因此 `list_ext.candle` 里的那些顶层函数，将来可以改写为 `reflect List<int>`
的方法（本轮未动它，避免影响已有 `stdlib_demo.candle`）。

### 本轮补齐（P0/P1）

1. **`toString()`**：`lib/core/tostring.candle`（`int` / `double` / `bool` / `char` / `String`），
   走 `reflect`，纯 Candle 实现，不改编译器。已进 prelude。
2. **prelude 自动加载**：`crates/candle-modules/src/lib.rs` 的 `PRELUDE_FILES` =
   `tostring` + `string_ext` + `list_methods`。任何 `.candle` 文件里
   `1.5.toString()` / `"a b".split(' ')` / `values.sumOf()` 都开箱可用。
3. **同一类型多个 `reflect` 块**：查找已改为扫描**全部**匹配的 extension
   （之前只取第一个，导致 prelude 的 `String#toString` 与 stdlib 的 `String#split` 互相遮蔽）。
4. **`reflect List<T>` 可用**：单态化把目标改写成 `List__int`，解释器与 CIR 现在按
   「去 `__` 后缀比基名」匹配，方法 + getter 都支持（见 `examples/reflect_generic.candle`）。
5. **`List<int>` / `List<String>` 方法**：`lib/core/list_methods.candle`（prelude）
   提供 `sumOf` / `maxOf` / `minOf` / `sortedAscending` / `reversed` / `indexOfValue` /
   `containsSlow` / `joinWith` / `indexOfText`。`lib/core/list_ext.candle` 保留旧顶层函数名，
   转调这些方法（需显式 import）。
6. **`static` 字段可赋值**：`Counter.total = 5;`、static 方法内 `total = total + 1;`、
   `Counter.total += 1;`、`Counter.bump();`（static 方法当语句调用）全部支持
   （见 `examples/static_fields_mutation.candle`）。

### 两条已知限制（写标准库时要避开）

- **`reflect` 方法里不要改 `this`**：解释器按值传递 List，扩展方法拿到的是拷贝，
  `this.add(...)` / `this[i] = ...` 不会写回调用方（**原生后端会写回**）→ 两端不一致。
  所以 `list_methods.candle` 里的方法全是只读或返回新 List。
- **`reflect` 的 getter 不写 `get`**：`int x => ...;` 对，`int get x => ...` 报 P0137。

### 本轮新增：parallel 归约运算符（`examples/parallel_reduction_ops.candle`）

`parallel for` 的 worker-local 归约从单一 `total += expr` 扩展到 5 种：
`+=` / `-=` / `*=` / `if (x > best) best = x;`（max）/ `if (x < best) best = x;`（min）。
`i <= end` 闭区间现在也支持。详见 `spec/FROZEN_DECISIONS.md` §10。

### 已知冲突：reflect 方法与 prelude 重名会报 S0089

prelude 的 `lib/core/list_methods.candle` 已经占了 `sumOf` / `maxOf` / `minOf` /
`sortedAscending` / `reversed` / `indexOfValue` / `containsSlow` / `joinWith` /
`indexOfText` 这些名字。用户自己写 `reflect List<int> { int sumOf() ... }` 会报
`S0089 ambiguous reflect method`，换个名字即可（`examples/reflect_generic.candle`
用的是 `weightedSum` / `secondOrZero` / `allPositive` / `quoted`）。

另外，`reflect List<int>` 里写成 `bool allPositive(){ ... }`（带块体的方法）可以，
但 `bool allPositive => ...;` 这种 getter 形式在**调用**时仍要写 `x.allPositive`
（不带括号）；如果写 `x.allPositive()` 会报 S0056。想当方法用就别用 `=>` 简写。

### panum（`Array<T>`）已接入 prelude（本轮）

`lib/panum/array_bootstrap.candle` 现在是 prelude 的一部分：不需要 `import`
就能用 `Array<double>`。10 个 panum 文件里 4 个已完全可跑（仅缺 main）。

```candle
int main() {
    Array<double> a = Array<double>.arange(1.0, 5.0, 1.0);  // 1,2,3,4
    print(a.sum());       // 10   （runtime 用 rayon 并行归约）
    print(a.mean());      // 2.5
    print(a.mul(a).sum()); // 30
    Array<double> d = a._parallel_map(lambda (double x) => x * 2.0);
    print(d._get_flat(3)); // 8
    print(a.sqrt()._get_flat(3)); // 2
    return 0;
}
```

- 15 个 `@builtin` 原语已接到 `candle_array_*`（`candle_array_parallel_map_closure`
  是新增的闭包版 `_parallel_map`）。
- `size` / `ndim` / `dtype` / `shape` 通过新的 CIR 指令读取（之前是对象字段，
  恒为 0）。
- 解释器已支持 `Value::Array`（含原语与普通类方法）。
- 数学原语 `mathSqrt/mathPow/mathExp/mathLog/mathSin/mathCos/mathFloor/
  mathCeil/mathAbs` 已加入，并在 `lib/core/math_ext.candle` 挂成
  `double.sqrt()` / `.pow(e)` / `.exp()` / `.log()` / `.sin()` / `.cos()` /
  `.floor()` / `.ceil()` / `.abs()`（已进 prelude）。

**已知限制**：`Array<T>` 的**泛型**形态还不行 —— Candle 的类型系统不支持在
泛型类型参数 `T` 上调方法（`x.sqrt()` 当 `x: T` 报 S0057），所以
`array_bootstrap.candle` 的 `pow`/`sqrt`/`var`/`std` 等处对 `T` 的调用仍报错。
`Array<double>`（具体化）完全可用。
