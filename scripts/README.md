# Build Candle from source

On Windows x64 install Git, Rust stable (1.88 or newer), LLVM Clang, the MSVC C++ build tools and the Windows SDK. Run the commands below in PowerShell from the repository root.

```powershell
.\scripts\install-sdk.ps1
.\bin\candle.exe --version
.\bin\candlec.exe --version
```

The base SDK builds without a third-party package checkout. Use `-Offline` with cached Cargo dependencies. Keep `bin` and `lib` together. The compiler, project launcher, standard native runtime and Wasm-enabled native runtime are the only files installed in `bin`.

## Optional packages

```powershell
$env:CANDLE_ROOT = (Get-Location).Path
.\scripts\prepare-packages.ps1
.\pkgs\grandeur\build.ps1
.\pkgs\cmedia\build.ps1
.\pkgs\cpu\build.ps1
.\pkgs\image\build.ps1
.\pkgs\sciple\build.ps1
```

The optional preparation script fetches pinned sources into the first `CANDLE_LIB` directory or the SDK's `pkgs` directory, preserving existing packages. Adjust the paths above when using `CANDLE_LIB`. Build only the packages you use. Sciple also needs CPU sources. Native package builds use the helpers in `include/candle` and `scripts`. See [Candle DevTools](https://github.com/Spiritst/devtools) to install the profiler and viewer separately.

## 从源码构建

Windows x64 需要 Git、Rust stable（至少 1.88）、LLVM Clang、MSVC C++ 构建工具和 Windows SDK。在仓库根目录执行首组 PowerShell 命令。基础 SDK 不需要第三方包源码。已缓存 Cargo 依赖时可以加 `-Offline`。

第二组命令按需使用。`prepare-packages.ps1` 按固定提交获取可选包源码，保留已存在的包。若设置了 `CANDLE_LIB`，请将后续命令的 `pkgs` 替换为对应目录。包的 `build.ps1` 把静态库与解释器插件放到各自的 `bin`。Sciple 构建还需要相邻的 CPU 包源码。详见[原生构建](../spec/NATIVE_BUILD.md)和 [DevTools](../spec/DEVTOOLS.md)。

## 验证

```powershell
cargo test --locked --release -p candle-modules -p candle-interpreter -p candle-runtime --lib
python -X utf8 scripts/test-data-formats.py
python -X utf8 scripts/test-wasm.py
python -X utf8 scripts/test-zlib.py
```

[在线手册](https://www.robot-shadow.cn/extend/candle/docs/#catalog) 提供可复制和下载的程序。可从 [HTML 片段](https://www.robot-shadow.cn/extend/candle/docs/#html-fragment)、[矩阵乘法](https://www.robot-shadow.cn/extend/candle/docs/#matrix) 或 [Web 构建指南](../spec/WEB.md) 开始。

也可运行 `.\scripts\test-e2e.ps1 -Release` 安装 SDK 并依次运行上述三个 Python 套件。维护者脚本中使用顶层 `examples/` 或外部第三方包的完整开发测试需要另备对应夹具。上面的验证命令可以在公开仓库中独立执行。
