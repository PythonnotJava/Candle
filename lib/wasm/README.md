# wasm

要将 Candle 源码编译为网页或独立模块，请参阅 [Web 编译目标与 Wasm 互调](../../spec/WEB.md)。本页介绍在本机加载和执行模块的宿主 API。

Candle 标准库。用 `import wasm;` 在解释器和原生程序中加载已有的 WebAssembly 核心模块。运行时采用 [Wasmtime](https://docs.wasmtime.dev/api/wasmtime/struct.Module.html)，SDK 自带引擎，无需另装 Wasmtime、浏览器或 JavaScript。

## 第一次调用

```candle
import wasm;

int main() {
    WasmModule module = WasmModule.fromWat("(module "
        + "(func (export \"add\") (param i32 i32) (result i32) "
        + "local.get 0 local.get 1 i32.add))");
    WasmInstance guest = module.instantiate();
    print(guest.callInt("add", [10, 20])); // 30
    int Function(int, int) add = guest.bindInt2("add");
    print(add(21, 21)); // 42
    guest.close();
    module.close();
    return 0;
}
```

在 SDK 根目录运行 [add.candle](examples/add.candle)。

```powershell
bin/candlec.exe run lib/wasm/examples/add.candle --backend interpreter
bin/candlec.exe build lib/wasm/examples/add.candle --release -o build/add.exe
build/add.exe
```

## 加载与复用

| 目的 | 接口 |
|---|---|
| 直接执行磁盘上的二进制模块 | `WasmInstance guest = Wasm.load("math.wasm");` |
| 一次编译，多次实例化 | `WasmModule m = WasmModule.fromFile("math.wasm");`，随后多次调用 `m.instantiate()` |
| 加载内存里的二进制 | `Wasm.validate(bytes)` 检查格式，`Wasm.compile(bytes)` 编译。`bytes` 可以是 [Uint8List](../typed_data/README.md) 的局部视图 |
| 解析 WebAssembly 文本 | `WasmModule.fromWat(text)` |
| 枚举导入与导出 | `m.imports()` 和 `m.exports()` 返回 `List<WasmSymbol>`。每项提供 `moduleName`、`name`、`kind`、`signature` |
| 复用文件编译结果 | `WasmEngine cache = WasmEngine();` 随后用 `cache.load(path)` 取得模块。以完整输入字符串为键，文件更新后调用 `cache.evict(path)` 或 `cache.clear()` |

编译不执行模块。实例化时会运行模块声明的 start 函数。名为 `_start` 的普通导出需要主动调用。每个实例有独立的线性内存和全局变量。`close()` 可重复调用，关闭模块后已创建的实例仍然有效。长时间运行的程序建议在用完后主动关闭大型实例和池。

## 调用约定

- `callInt(name, args)` 接受整数参数并返回一个整数，支持 `i32` 和 `i64`。`i32` 使用有符号范围，越界会抛出 `WasmError`。
- `callDouble(name, args)` 接受浮点参数并返回一个浮点数，支持 `f32` 和 `f64`。
- `callVoid(name, args)` 接受整数参数，要求导出没有返回值。无参数时传入 `[]`。
- `call(name, args)` 接受带类型的 `List<WasmValue>`，支持混合参数和多个返回值。用 `WasmValue.i32`、`i64`、`f32`、`f64` 构造参数，用 `asInt()` 或 `asDouble()` 读取对应结果。
- `bind(name)` 返回可重复调用的 `WasmFunction`。`bindInt2(name)` 把两个整数输入、一个整数输出的函数绑定成普通 Candle 闭包。绑定跟随实例或池的生命周期。

调用前会检查参数和结果类型。无效模块、缺少导入、内存越界、执行陷阱和预算耗尽均可以用 `catch (WasmError e)` 处理。已执行的访存和宿主操作不会自动回滚。

## 传递字节和图像

[灰度反色示例](examples/pixels.candle) 调用 [C 写的 WebAssembly 模块](examples/pixels.c)。运行以下命令需要带 WebAssembly 目标的 Clang 和 `wasm-ld`。

```powershell
clang --target=wasm32 -O3 -nostdlib '-Wl,--no-entry' '-Wl,--export=pixel_buffer' '-Wl,--export=invert' '-Wl,--export-memory' lib/wasm/examples/pixels.c -o build/pixels.wasm
bin/candlec.exe run lib/wasm/examples/pixels.candle --backend interpreter -- build/pixels.wasm
```

输出的 `573` 是四个像素反色后的总和，`191` 是第二个像素的新值。宿主传递的是模块线性内存中的偏移量。

```candle
int offset = guest.callInt("pixel_buffer", []);
Uint8List pixels = Uint8List.fromList([0, 64, 128, 255]);
guest.memory.writeBytes(offset, pixels);
int total = guest.callInt("invert", [pixels.length]);
guest.memory.readInto(offset, pixels);
```

`guest.memory` 默认选择名为 `memory` 的导出。其他名称用 `guest.memoryNamed(name)`。`readInto` 和 `writeBytes` 只复制指定视图覆盖的字节，`readBytes` 返回独立快照。`getInt32` 和 `setInt32` 使用小端序。`grow(n)` 按 64 KiB 页扩容，返回原页数。扩容后每次读写都会重新检查范围。模块导出兼容的 `malloc` 和 `free` 时，可以使用 `guest.allocate(length)` 和 `guest.free(offset)`。

`guest.global(name).get()` 读取数值全局变量，`.set(value)` 只接受匹配类型的可变全局变量。`guest.table(name).size()` 读取表长度。

## 宿主回调与 WASI

[字节混合示例](examples/memory.candle) 让 WebAssembly 通过 `env.blend` 调用 Candle。

```candle
WasmImports host = WasmImports();
host.define("env", "blend", lambda (int a, int b) => (a + b) ~/ 2);
WasmInstance guest = module.instantiate(imports:host);
```

只提供显式注册的导入。每个回调支持零至两个整数输入和零至一个整数输出。缺失的参数补零，空返回值会忽略回调结果。回调在调用线程同步运行。回调内再次进入同一个实例或池会报错。并行回调应自行同步共享数据。

WASI 默认关闭。给 `instantiate(wasi:options)` 传入 `WasiConfig` 可开启 Preview 1 的有限子集。

```candle
WasiConfig options = WasiConfig();
options.args.add("example");
WasmInstance app = module.instantiate(wasi:options);
app.callVoid("_start", []);
print(app.stdout());
print(app.exitCode());
app.close();
```

支持 `args_get`、`args_sizes_get`、空环境的 `environ_get` 与 `environ_sizes_get`、标准输出和错误输出的 `fd_write`、`fd_close`、`fd_seek`（控制台不可定位），以及记录退出码的 `proc_exit`。`stdout()` 和 `stderr()` 共用 1 MiB 输出上限，`clearOutput()` 清空缓冲。设置 `options.clocks = true` 可额外开启 `clock_time_get` 的实时时钟和单调时钟。默认关闭时钟，未开放文件、网络、标准输入或宿主环境变量。需要其他 WASI 接口的模块会在链接时报告缺失的导入。

## 并行与资源限制

[并行平方和示例](examples/parallel.candle) 使用 `Parallel.forRange`。也可以在多个 `parallel { section { ... } }` 中共享同一个池。

```candle
WasmConfig config = WasmConfig();
config.maxMemory = 16 * 1024 * 1024;
config.maxTableElements = 10000;
config.fuel = 5000000;
config.timeoutMs = 200;
WasmPool pool = WasmPool(module, workers:4, config:config);
AtomicInt total = AtomicInt(0);
Parallel.forRange(1, 101, lambda (int i) {
    total.add(pool.callInt("square", [i]));
}, grainSize:8);
pool.close();
print(total.load()); // 338350
```

- 单实例的并发访问会排队。池预先创建 1 至 256 个独立实例，共享编译结果。每次调用借用一个实例，返回后保留其状态。有关联的多次读写应放在同一个 `WasmInstance` 上。大量小任务适合先合并，再一次传入一批数据。
- 默认每实例线性内存上限 64 MiB，每张表上限 100,000 项，每次调用和启动各有 50,000,000 单位的 fuel。`remainingFuel()` 返回最近一次剩余预算。容量规划应将各实例的内存相加。
- `timeoutMs` 默认为 0，正值启用约 5 ms 粒度的[执行中断](https://docs.wasmtime.dev/examples-interrupting-wasm.html)。超时针对 Wasm 代码，不强制中止正在执行的 Candle 回调，也不覆盖编译与等待空闲实例的时间。
- 支持单线性内存的 wasm32 核心模块。模块输入最多 64 MiB，单实例配置的线性内存上限为 1 GiB。当前未提供组件模型、memory64、引用或向量参数跨语言传递。

## 验证

```powershell
python scripts/test-wasm.py
python scripts/test-wasm.py --clang
```

测试会在临时项目中放入同名旧包，核对解释器和原生 Release 的输出，检查 [完整用例](tests/conformance.candle) 在高频 GC 下的表现。`--clang` 额外从 C 源码构建独立的 WebAssembly 模块。SDK 源码构建需要 Rust 1.88 或更新版本，Windows 安装脚本为 [install-sdk.ps1](../../scripts/install-sdk.ps1)。原生程序按需链接 `candle_runtime_wasm.lib`，部署生成的程序时无需携带该静态库。
