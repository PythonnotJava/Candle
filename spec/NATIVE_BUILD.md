# Candle 原生程序的按需编译

## 日常使用

```powershell
candlec build app.candle --release
candlec run app.candle --release --grandeur cpu
```

原生 Release 在类型检查之后，从主函数和有副作用的静态初始化函数出发，沿调用关系筛选要交给 LLVM 的代码。即使从未调用某个函数，函数体里的语义错误仍会报告。生成的入口会注册保留下来的类型和父类，类型编号保持不变。程序中的函数值、闭包、动态分派、并行任务、异步续体和生成器都参与分析。

为了保留可观测行为，编译器保留运行时预留类型、动态分派的全部候选方法以及不能证明安全删除的静态初始化。未读取的纯标量常量可以删除。链接器根据保留的外部声明选择 Grandeur 和 Wasm 运行库。普通 Debug 继续保留便于调试的函数定义，显式选择 CPU 渲染时也会先分析可达代码。检查、解释执行、`emit` 和浏览器目标沿用各自的流程。

## Grandeur 渲染选项

| 参数 | 用途 |
| --- | --- |
| `--grandeur auto` | 默认方式，可由软件绘制切换到 GPU，保留 3D 和透明窗口能力 |
| `--grandeur cpu` | Windows MSVC 原生 2D，使用独立软件渲染库，移除 GPU 后端 |

两个参数都可用于 `build` 和原生 `run`。CPU 模式支持常规 2D 窗口、文字、变换、图片和 PNG 导出。可达代码使用原生网格、3D 场景或逐像素透明窗口时，编译器会指出相关接口并提示使用默认模式。需要频繁绘制大面积动画的应用，建议先对比两种模式的帧率。

Windows SDK 的 `scripts/install-sdk.ps1` 构建两份静态库，分别为 `bin/grandeur.lib` 和 `bin/grandeur_cpu.lib`。每个程序按选项链接其中一份。只分发 EXE 时无需附带这两份构建用静态库。

## 增量编译

原生构建默认启用项目内缓存，保存在当前目录的 `build/<配置>/<入口名>/`。CPU 模式使用子目录 `grandeur-cpu`，MCP 入口名带 `-mcp` 后缀。缓存记录文件内容、导入解析结果、编译器和工具链配置，验证目标文件和 IR 的完整性。

- 输入未变时，检查当前依赖路径与内容，复用目标文件，跳过前端和 LLVM 编译。
- 源文件变更后，复用文件编号、路径、内容和编译器均匹配的模块语法树，重新解析依赖关系并做语义检查。生成的 LLVM IR 相同时继续复用目标文件。
- 每次都重新链接，确保运行库、资源及输出路径的变化生效。带诊断的源码会重新检查。
- 清空项目中对应入口的构建目录即可清除缓存。只在可信的本地构建目录中复用中间产物。

以下命令仅在当前 PowerShell 会话中打开缓存日志，保留运行前的环境设置。

```powershell
$previous = $env:CANDLE_TRACE_CACHE
try {
    $env:CANDLE_TRACE_CACHE = '1'
    candlec build app.candle --release
    candlec build app.candle --release
} finally {
    $env:CANDLE_TRACE_CACHE = $previous
}
```

日志中的 `hit` 表示复用整份目标文件，`object reused` 表示重新分析后 IR 一致，`miss` 表示调用 Clang 重新编译。设置 `CANDLE_NO_CACHE=1` 可以临时绕过缓存，验证完整编译。

## 验证

```powershell
python scripts/test-native-cache.py
python scripts/test-native-opt.py --gui
```

本地存在分形示例时可添加 `--demo`，可用 `--gallery` 加测完整的 Grandeur Gallery。通过 `--baseline` 提供旧 SDK 的 `bin/candlec.exe`。测试脚本使用临时目录，分别测量首次构建耗时和随后多次构建的耗时中位数，验证两种渲染器导出的图片相同。

## 本机测量

Windows x64，Clang 18.1.8，使用同一套 Candle 源码和预编译运行库。旧版为此次优化前的本机 SDK。第一次在空构建目录运行，随后不修改任何源码再构建三次。表中重复构建取这三次的中位数，计入编译器进程启动和最终链接。此处的秒数只衡量构建速度。

| 项目 | 旧版首次 | 新版首次 | 旧版重复 | 新版重复 |
| --- | ---: | ---: | ---: | ---: |
| Hello World | 0.463 s | 0.475 s | 0.457 s | 0.362 s |
| 使用 zlib 压缩 | 0.693 s | 0.584 s | 0.647 s | 0.371 s |
| 分形，自动渲染 | 1.228 s | 1.178 s | 1.137 s | 0.826 s |
| Gallery，130 个模块 | 9.260 s | 9.082 s | 9.132 s | 0.899 s |

| Release 程序 | 旧版字节数 | 新版默认字节数 | 新版纯 CPU 字节数 |
| --- | ---: | ---: | ---: |
| Hello World | 488,960 | 487,936 | — |
| 只导入 zlib | 490,496 | 487,936 | — |
| 只导入 Grandeur FFI | 599,040 | 487,936 | — |
| Grandeur 空窗口 | 10,817,536 | 10,824,704 | 4,000,768 |
| 曼德布罗特分形 | 11,109,888 | 11,121,152 | 4,327,424 |
| 完整 Gallery | 14,498,816 | 14,504,448 | 含 3D，需默认模式 |

分形程序的 LLVM IR 从 1,140,100 字节降到 447,134 字节。默认模式保留全部 GPU 功能并补充了软件绘制能力，最终 EXE 比旧版略大。纯 CPU 模式的分形 EXE 比旧版小约 61%。两种模式导出的分形 PNG 和旧版逐字节相同。
