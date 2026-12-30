# Build Candle from source

On Windows x64 install Git, Rust stable (1.88 or newer), LLVM Clang, the MSVC C++ build tools and the Windows SDK. Run the commands below in PowerShell from the repository root.

```powershell
.\scripts\install-sdk.ps1 -AudioVariants
.\bin\candle.exe --version
.\bin\candlec.exe --version
```

The installer runs [prepare-packages.ps1](prepare-packages.ps1) first. It fetches pinned sources from [pkgs](https://github.com/Spiritst/pkgs), [cmedia](https://github.com/Spiritst/cmedia) and [Grandeur](https://github.com/Spiritst/grandeur) for native bindings and DevTools. It leaves existing package directories untouched. To use Cargo directly, run the preparation script first. Use `-Offline` with the installer once those sources and the required Cargo dependencies are available locally.

Keep `bin` and `lib` together. The installer builds the launcher, compiler, runtimes, graphics backends and DevTools. Web apps use the bundled WebAssembly runtime.

## 从源码构建

Windows x64 需要 Git、Rust stable（至少 1.88）、LLVM Clang、MSVC C++ 构建工具和 Windows SDK。在仓库根目录执行上方 PowerShell 命令。

安装脚本先运行 `prepare-packages.ps1`，按固定提交获取原生接口和 DevTools 所需的包源码。已有包目录会保留。直接调用 Cargo 前也需要先执行一次该准备脚本。准备好包源码和 Cargo 依赖后，安装时可加 `-Offline`。

项目命令、编译器、静态运行时、图形后端和 DevTools 安装到 `bin`。请保留同一 SDK 下的 `lib` 目录。Web 构建使用 SDK 内置的运行时。

## 验证

```powershell
cargo test --locked --release -p candle-modules -p candle-interpreter -p candle-runtime --lib
python -X utf8 scripts/test-data-formats.py
python -X utf8 scripts/test-wasm.py
python -X utf8 scripts/test-zlib.py
```

[在线手册](https://www.robot-shadow.cn/extend/candle/docs/#catalog) 提供可复制和下载的程序。可从 [HTML 片段](https://www.robot-shadow.cn/extend/candle/docs/#html-fragment)、[矩阵乘法](https://www.robot-shadow.cn/extend/candle/docs/#matrix) 或 [Web 构建指南](../spec/WEB.md) 开始。

也可运行 `.\scripts\test-e2e.ps1 -Release` 安装 SDK 并依次运行上述三个 Python 套件。维护者脚本中使用顶层 `examples/` 或外部第三方包的完整开发测试需要另备对应夹具。上面的验证命令可以在公开仓库中独立执行。
