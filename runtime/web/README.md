# Candle Web 运行时维护说明

普通编译只需要 Candle SDK。应用开发者请看 [Web 指南](../../spec/WEB.md) 和 [浏览器标准库](../../lib/web/README.md)。

## 编译与链接

1. `candlec build` 解析源文件，完成类型检查和泛型展开，生成与原生目标共用的 CIR。
2. [candle-codegen-wasm](../../crates/candle-codegen-wasm/src/lib.rs) 从入口、显式导出和静态初始化器出发，跟踪虚调用候选、回调、信号分区和生成器。不可达的桌面接口不会导致 Web 链接失败。使用无对应绑定的操作时会提示所在函数和缺失符号。
3. [flow.rs](../../crates/candle-codegen-wasm/src/flow.rs) 将 CIR 块编码成 Wasm 结构化控制流。普通顺序边直接落入下一块，跳转和异步恢复使用分派表。Phi 输入在前驱边同时取值，再按逆序写入。等待、挂起和恢复操作使用 Candle 的类型化槽和引用掩码。
4. 值类型中 `int` 是 i64，`double` 是 f64，`bool`、`char` 和引用是 i32。对象字段、集合元素、闭包捕获与帧槽使用 64 位原始值。间接调用使用函数表索引。并行分区的环境数组与依赖边表存放在当前调用栈帧的临时区，分区汇合后可复用。
5. [linker.rs](../../crates/candle-codegen-wasm/src/linker.rs) 将代码、函数表与数据段合并进预编译镜像，静态字段与字面量保留 2 MiB。共享地址的闭包和静态根能被协作式 GC 识别。无服务依赖的标量库可以完全省掉运行时镜像。
6. [optimize.rs](../../crates/candle-codegen-wasm/src/optimize.rs) 对合并后的调用图做可达性分析，消除无用实现和导入，重新分配函数索引。需要函数表的调用保守保留间接目标。发布构建还会内联符合条件的双参数纯算术函数，压缩相邻的局部写入与读取。调试构建保留函数名。交付前使用 wasmparser 校验输出。

指令选择、控制流转换、ABI、链接和优化均在本仓库实现。二进制编码和格式校验分别使用 [wasm-encoder](https://crates.io/crates/wasm-encoder) 与 [wasmparser](https://crates.io/crates/wasmparser)。浏览器运行时使用 Candle 的线性内存堆，线程池使用预编译的 pthread 支持与 Web Workers。调度规则、分区依赖、归约、根管理和异常传递见 [parallel.md](parallel.md)。

## 内存和产物

浏览器主实例的线性内存从单线程 12 MiB、共享内存 12 MiB 加每个配置线程 1 MiB 开始，按需要增长。每个后台实例也有独立的线性内存。只执行串行代码的类型化任务使用单线程镜像，包含并行操作的任务按页面的共享内存能力选择镜像。池内只复用相同线程配置的实例。线性内存容量和操作系统记录的常驻内存含义不同。

发布构建会从最终 Wasm 的导入表读取实际引用的浏览器绑定，省去无用的 JS 实现和注册项。更新 Emscripten 时须让生成脚本中的绑定布局检查和 `candle-codegen-wasm/src/browser.rs` 保持一致。

用 `python benchmarks/web/measure.py --report build/web-metrics.json` 在 Chrome 中测量部署文件、编译时间和页面私有常驻内存。可指定 `--baseline 旧版编译器路径` 进行交替测试。每个安装版编译器从自己的 SDK 加载标准库，比较涉及运行时接口变化的版本时应当保留各自的标准库。

## 维护者重新生成镜像

运行时 C 代码和嵌入的浏览器桥接代码发生变更时，使用 Python 3 和 Emscripten 3.1.64 重新生成镜像。用与 Emscripten 配套的 LLVM 工具读取导出符号。已提交的镜像可以直接供 Rust 构建使用。普通 Candle 开发、编译和部署均不需要运行下面的脚本。

```powershell
python scripts/build-web-runtime.py
cargo build --release --locked -p candle-cli -p candle-runtime -p candle-runtime-wasm
```

- `images/standalone.wasm` 用于独立模块，按需要导入 WASI Preview 1 服务。JSON 解析使用纯 C 实现。
- `images/main.js` 和 `images/main.wasm` 用于单线程网页，`main.mt.js` 和 `main.mt.wasm` 用于共享内存网页。JS 包含 Emscripten 启动代码和 Candle 的浏览器绑定。生成脚本跳过旧版的空 Worker 占位文件。
- [Worker 入口](../../lib/web/worker.js)、[调度器](../../lib/web/scheduler.js) 和 [浏览器设备适配](../../lib/web/devices.js) 由 Web 标准库维护，编译器按可达调用嵌入。Worker 入口部署为 `compute.js`。运行时提供内存、Future、闭包和 JS 句柄之间的桥接。
- `browser*.h` 修改了 JS 回调入口时，同步检查链接器的导出过滤规则和生成脚本的 JS 包装函数保留逻辑。
- 工具链支持代码的许可声明见 [NOTICE.txt](NOTICE.txt)。运行时与编译器版本应一并发布。

## 验收

```powershell
cargo test --release --locked -p candle-codegen-wasm
python -X utf8 scripts/test-web.py --threads 16
python -X utf8 scripts/test-web-compute.py --threads 8
python -X utf8 scripts/test-web-io.py --threads 3
python -X utf8 scripts/test-web-devices.py --gpu
```

第一套端到端测试复制独立的 `bin` 和 `lib`，清空编译子进程的 PATH 并指向无效的 emcc 路径。它验证纯函数模块、WASI 宿主、DOM、JavaScript 互调、Web Worker 调度与非隔离回退。其余测试分别验证后台任务、网络与文件，以及设备功能。设备测试用模拟授权与拒绝保护真实的设备和剪贴板，`--gpu` 额外要求运行实际 WebGPU 着色器。浏览器测试依赖 Python Playwright 和本地 Chrome。
