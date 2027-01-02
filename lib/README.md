# Candle 标准库源码

该目录保存**用 Candle 自身编写和声明的标准库**。编译器与 Runtime 中只保留无法用普通 Candle 表达的底层原语。

目录约定：

```text
lib/
├── core/          Object、Type、String 与 Prelude 全局函数
├── collection/    基础集合、泛型队列、栈、排序与分组工具
├── path/          Windows、POSIX 与 URL 路径处理
├── mime/          文件类型查询、文件头识别与媒体类型解析
├── typed_data/   定宽标量、紧凑列表、二进制视图与向量
├── csv/          表格读写
├── toml/         TOML 配置读写
├── yaml/         YAML 文档读写
├── html/         HTML 片段、属性、元素与实体解析
├── xml/          文档树、事件流与路径查询
├── zlib/         二进制压缩、解压与校验
├── zip/          ZIP 与 ZIP64 读写、增删条目和修改归档
├── tar/          TAR、USTAR、PAX 和 TAR.GZ 读写
├── crypto/       摘要、消息认证、密钥派生、认证加密和签名
├── web/          浏览器 DOM、Canvas、Fetch、存储与事件
├── wasm/         WebAssembly 模块、运行实例、线性内存与宿主函数
├── io/            文件与流
├── system/        操作系统信息、CPU、内存、磁盘、网卡和后台采样
├── process/       进程快照、父子关系、资源统计与实例管理
├── cli/           命令行参数、子命令、帮助和终端输入输出
├── concurrent/    Future、Stream、TaskPool、AsyncTaskPool 与 parallel 支撑 API
├── panum/         多维数组、统计、线性代数、频谱与随机采样
├── net/           Socket、ServerSocket、UdpSocket 与 WebSocket
└── http/          HTTP 客户端和 HTTP/1.x 服务端、路由、上传、静态文件与 SSE
```

常用的类型和扩展由编译器随 Prelude 自动加载，无需 `import`。

`import system;` 提供[系统信息与后台采样](system/README.md)。`import process;` 提供[进程快照与管理](process/README.md)。两者均独立于第三方库。原有的 `Process.exec` 等调用仍可直接使用。

`import collection;` 提供[泛型容器与算法](collection/README.md)，包括双端队列、稳定优先队列、二分查找、滑动窗口和按键分组。

`import path;` 提供 [Windows、POSIX 和 URL 路径操作](path/README.md)。`import mime;` 提供[扩展名查询、文件头识别和 Content-Type 解析](mime/README.md)。[文件队列示例](collection/examples/file_queue.candle) 演示这三个库的组合用法。

`import crypto;` 提供基于 `Uint8List` 的[密码学接口](crypto/README.md)。[加密归档示例](crypto/examples/sealed_archive.candle) 组合了 ZIP、AES-GCM 和 TAR.GZ，支持原生、解释器和浏览器。

`import cli;` 提供 [Cli、CliResult 和 Console](cli/README.md)，支持子命令、类型校验、自动帮助、管道和交互式提示。

用 `import html;` 加载 [HTML 片段解析器](html/README.md)，读取标签、属性、实体和文本节点。

网络库按需导入。`import net.socket;` 提供 [TCP 和 UDP](net/README.md)，`import net.websocket;` 提供 [WebSocket 客户端和服务端](net/WEBSOCKET.md)。两个模块可一起使用。

`import http;` 提供 [HTTP 服务端](http/README.md)，支持路径参数、中间件、表单和文件上传、静态目录、分块传输及 SSE。只需要服务端时也可以用 `import http.server;`。

## 字符串、数值和集合

```candle
int main() {
    List<int> values = [5, 2, 5, 3];
    List<int> sorted = values.distinct().sortedAscending();
    StringBuffer out = StringBuffer();
    out.write("总和 = ");
    out.write(sorted.sumOf().toString());
    print(out.toString());                   // 总和 = 10
    print(sorted.binarySearch(3));           // 1
    print("ff".toRadixIntOr(16, -1));        // 255
    print("烛😀光".indexOfFrom("光", 1));    // 2
    return 0;
}
```

| 类型 | 常用操作 | 行为 |
|---|---|---|
| `String` | `indexOfFrom`、`lastIndexOf`、`replaceFirst`、`splitBy`、`padLeft`、`padRight` | 索引按 Unicode 标量计数，查找失败返回 -1。空分隔符保留整串，空匹配串的全量替换在首尾和字符间插入 |
| `StringBuffer` | `write`、`writeChar`、`writeln`、`length`、`isEmpty`、`clear`、`toString` | 分段追加，取结果时拼接，长度按 Unicode 标量计数 |
| `String` 转换 | `toIntOr`、`toRadixIntOr`、`toDoubleOr`、`toBoolOr` | 去掉首尾空白，解析失败用调用者给定的值。整数支持 2 到 36 进制，溢出返回回退值。布尔值接受大小写混合的 true 和 false |
| `int` | `abs`、`clamp`、`gcd`、`toDouble` | 无法表示的绝对值、最大公约数或无效上下界会抛出 `MathRangeError` |
| `double` | `round`、`clamp`、`hypot`、`toRadians`、`toDegrees`、`isFinite`、`isNaN`、`isInfinite` | `round()` 返回 double，半整数向远离零的方向取整 |
| `List<int>` | `slice`、`firstOr`、`lastOr`、`distinct`、`map`、`where`、`fold`、`any`、`every` | 切片使用左闭右开区间并裁掉越界部分，去重保留首次出现的顺序 |
| `List<int>` 查找 | `sortedAscending`、`lowerBound`、`upperBound`、`binarySearch` | 排序返回稳定归并排序后的副本。后三者要求列表已升序，分别找首个 ≥、首个 > 和首个等值位置，未找到分别返回长度、长度、-1 |
| `List<String>` | `sliceText`、`firstTextOr`、`lastTextOr`、`distinctText`、`mapText`、`whereText`、`joinWith` | 文字去重保留首次出现的顺序，拼接只在元素间加分隔符 |
| `Utf8` | `encode`、`decode`、`byteLength`、`isValid` | 字节列表每项取低 8 位。解码时用 U+FFFD 替代非法序列，需要严格校验时先调用 `isValid` |

**兼容性**　`stringToInt("1a2")` 现在返回 0，整个输入必须是合法十进制整数。`double.toString()` 保留可往返的精度，整数值带小数点。处理二进制文件时使用 `Bytes.fromRaw` 和 `Bytes.toRaw` 保留字节值。

完整示例见 [字符串](../examples/stdlib_strings.candle)、[转换和编码](../examples/stdlib_conversion.candle)、[数学](../examples/stdlib_math.candle) 和 [集合](../examples/stdlib_collections.candle)。

## 其他标准库接口

底层原语在 Rust 的 `crates/candle-stdlib`（纯函数，无状态）里，Candle 侧的
门面在 `lib/core/*_ext.candle`，**全部进 prelude 自动加载**（不用 import）。

| 门面 | 文件 | 提供 |
|---|---|---|
| `Json` / `JsonDoc` / `JsonValue` | `core/json_ext.candle` | 解析成值树、`get("a.b[0].c")` 路径、类型读取、`stringify`、`keys` |
| `Bytes` | `core/bytes.candle` | 二进制：`List<int>`(0..255) ↔ 一字符一字节串、大端/小端整数读写、slice/put/equals/toHex |
| `Utf8` | `core/utf8.candle` | UTF-8 编解码（`String` ↔ 字节）、按字节比较、`byteLength` |
| `Fs` | `core/fs_ext.candle` | 读写 / 追加 / 存在 / size / mtime / rename / copy / delete / `walk` / `glob` / `grep` / 路径工具 / 配置与临时目录 |
| `Encode` | `core/encode_ext.candle` | base64 / base64url / hex / url / urlPath / query / sha256 / sha1 / hmac / uuid / 随机数 / gzip |
| `Time` / `DateTime` | `core/time_ext.candle` | epoch 毫秒 ↔ 年月日、格式化、ISO-8601 解析、时长文本 |
| `Regex` / `RegexMatch` | `core/regex_ext.candle` | matches / find / findAll / replaceAll / replaceFirst / split / count（模式缓存） |
| `Process` / `ExecResult` / `CancelToken` | `core/process_ext.candle` | exec / execTimeout / execEnv（环境变量 + 取消令牌）以及进程快照入口 |
| `HttpStream` / `Http` | `core/http_ext.candle` | SSE 流式（poll/done/stop/status）、一次性 GET/POST（可设 header、**默认 60s 超时**）、`getTimeout` / `postTimeout`、`postJson`、`getRetry` / `postRetry` |
| `Config` / `Transcript` / `Secrets` / `AppDir` | `core/persist_ext.candle` | JSON 配置、JSONL 会话记录、凭据（env → secrets.json）、用户目录 |
| `Log` / `Diff` / `MsgQueue` / `Tokens` | `core/agent_ext.candle` | 分级日志、统一 diff、消息通道、token 估算与截断 |

验收脚本：`examples/stdlib_agent.candle`（双后端输出逐字节一致）。

### 原语表（一处定义）

`crates/candle-stdlib/src/primitives.rs` 声明了原语签名。新增原语时还需要实现原生桥接和解释器分发，并用两种后端运行相同的回归用例。

### 写库时要避开的坑（本轮踩过）

- `when` 是 while 循环，分支用 `if`。
- 类字段默认值（`int kind = 5;`）本轮才修好（CIR + 解释器）；之前一直是 0/null。
- 同名字段会遮蔽继承来的方法：`MdView.layout` 字段盖住了 `Widget.layout(x,y,w,h)`
  → 读到的永远是 0。字段名别和方法同名。
- 普通类可以实现自己的 `close()`。解释器区分该方法和生成器、文件的关闭操作。
- `String.toUpperCase()` 和 `toLowerCase()` 只转换 ASCII 字母。
- 字符串不能和 `int` 做 `+`（`transcript.count() + "/"` 会报 S0020）。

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

### Prelude 与扩展方法

自动加载的完整列表见 [PRELUDE_FILES](../crates/candle-modules/src/lib.rs)。同一个类型可以有多个 `reflect` 块。声明 getter 时写 `int x => ...;`。列表扩展中的排序、筛选、去重和切片都返回副本，保留原列表。`core.list_ext` 仍提供旧的顶层函数名。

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

## Parallel 并行标准库

[Parallel](concurrent/parallel.candle) 随 Prelude 加载。简单的独立循环可以用 `parallel for`。需要捕获局部变量、指定分块大小、计算浮点和或自定义合并规则时，可直接调用以下接口。

```candle
int main() {
    int offset = 3;
    int total = Parallel.sumInt(0, 100, lambda (int i) => i + offset);
    print(total);  // 5250

    Array<double> result = Array<double>.zeros([10000]);
    Parallel.forChunks(0, result.size, 512, lambda (int lo, int hi) {
        for (int i = lo; i < hi; i++) {
            result._set_flat(i, i * 0.5);
        }
    });
    print(result.sum());  // 24997500
    return 0;
}
```

| 接口 | 语义 |
|---|---|
| `Parallel.maxWorkers()` | 本次调用可用的并行度上限。解释器和正在执行任务的工作线程返回 1 |
| `Parallel.forRange(start, end, body)` | 对每个下标调用 `body(i)` |
| `Parallel.forChunks(start, end, chunkSize, body)` | 每块执行一次 `body(lo, hi)`，尾块可能较短 |
| `Parallel.sumInt(start, end, map)`、`sumDouble` | 把每个下标映射到对应数值类型后求和，无需构造数组 |
| `Parallel.reduceInt(start, end, map, combine, initial)`、`reduceDouble` | 将映射值分组归约，按区间顺序合并。初值恰好参与一次，空区间返回初值 |

区间均为左闭右开。`forRange`、两种求和和两种归约接受可选命名参数 `grainSize`，默认 0 为自动选择，负数抛出 `RangeError`。`forChunks` 要求正的 `chunkSize`。调用返回时所有任务已结束。回调可以捕获只读数据，共享写入应使用互不重叠的数组区间或 `AtomicInt`。合并函数必须满足结合律，浮点数分组求和可能和顺序求和有尾差。回调抛出的异常可在外层捕获，已完成的写入会保留。

原生后端读取 `candle.json` 的 `parallel.max_workers`，也可通过 `CANDLE_CONFIG` 指定文件。0 表示使用系统报告的可用并行度。Panum 和 Parallel 在已有工作线程内直接执行内层计算。解释器按下标顺序执行。详见[完整示例](../examples/stdlib_parallel.candle)、[调度规则](../spec/PARALLEL_1.md)和[实测数据](../benchmarks/panum/README.md)。

需要限制任务数量、取消排队任务或分开收集结果时，可使用 [TaskPool 和 AsyncTaskPool](concurrent/README.md)。`import concurrent;` 后即可创建 CPU 任务池或异步 I/O 任务池。

## Panum 数值数组

[定宽标量](typed_data/README.md)可以作为张量元素类型。`Array<Int8>` 每个元素使用 1 字节，`Array<Float16>` 和 `Array<BFloat16>` 每个元素使用 2 字节。矩阵乘法分别返回 `Array<Int32>` 和 `Array<Float32>`。

[Panum](panum/README.md) 中的 `Array<double>` 可直接使用。可用 `import panum;` 加载全部模块，或单独导入 `panum.stats`、`panum.linalg`、`panum.fft` 和 `panum.random`。大数组的四则运算、点积、方差、矩阵乘法和转置会自动选择并行路径，`parallelMap` 与 `parallelReduce` 接受自定义回调。

```candle
int main() {
    Array<double> a = Array<double>.arange(1.0, 5.0, 1.0);
    print(a.sum());       // 10
    print(a.mean());      // 2.5
    print(a.dot(a));      // 30
    Array<double> b = a.parallelMap(lambda (double x) => x * 2.0);
    print(b.get([3]));    // 8
    return 0;
}
```

## 文件格式与压缩

| 导入模块 | 主要用途 |
|---|---|
| [csv](csv/README.md) | 表头、分隔符、引号和多行字段 |
| [toml](toml/README.md) | 配置表、日期时间、表数组和写出 |
| [yaml](yaml/README.md) | YAML 1.2 核心模式子集，支持多文档、锚点和别名 |
| [xml](xml/README.md) | 文档树、路径查询、流式读取与写出 |
| [zlib](zlib/README.md) | zlib、gzip 和裸 DEFLATE，支持分块、字典、CRC-32 和 Adler-32 |
| [zip](zip/README.md) | 创建、编辑和读取 ZIP 与 ZIP64，支持存储和 DEFLATE 压缩 |
| [tar](tar/README.md) | V7、USTAR、PAX 和 gzip 包装的 TAR 归档 |

可直接使用 `import csv;` 等简写。原有的 `import csv.csv;` 和 `import yaml.yaml;` 等写法仍然可用。上述模块无需配置 `CANDLE_LIB`。

## 二进制数据与 WebAssembly

使用 [Web 编译目标](../spec/WEB.md) 构建页面时，导入 [web](web/README.md) 操作浏览器。

按需导入 [typed_data](typed_data/README.md) 和 [wasm](wasm/README.md)。两者随 SDK 安装，独立于第三方库路径 `CANDLE_LIB`。
