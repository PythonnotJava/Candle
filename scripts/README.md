# 从源码构建 Candle

在 Windows x64 上安装 Rust stable（至少 1.88）、MSVC C++ 构建工具、Windows SDK 和 LLVM Clang。在仓库根目录运行以下命令。

```powershell
.\scripts\install-sdk.ps1
.\bin\candlec.exe --version
```

脚本将编译器和静态运行时写入 `bin`。请保留同一 SDK 下的 `lib` 目录。若需要桌面 UI，可先将 [Grandeur](https://github.com/PythonnotJava/grandeur) 克隆到 `pkgs/grandeur`，安装脚本会自动构建它。命令行项目无需安装 Grandeur。公开源码仅构建语言和标准库，不包含私有第三方包的原生绑定。编译 Web 应用时使用 SDK 内置的运行时，只有重新生成这些运行时镜像才需要额外工具。

## 验证

```powershell
cargo test --locked --release -p candle-modules -p candle-interpreter -p candle-runtime --lib
python -X utf8 scripts/test-data-formats.py
python -X utf8 scripts/test-wasm.py
python -X utf8 scripts/test-zlib.py
```

[在线手册](https://www.robot-shadow.cn/extend/candle/docs/#catalog) 提供可复制和下载的程序。可从 [HTML 片段](https://www.robot-shadow.cn/extend/candle/docs/#html-fragment)、[矩阵乘法](https://www.robot-shadow.cn/extend/candle/docs/#matrix) 或 [Web 构建指南](../spec/WEB.md) 开始。

也可运行 `.\scripts\test-e2e.ps1 -Release` 安装 SDK 并依次运行上述三个 Python 套件。维护者脚本中使用顶层 `examples/` 或外部第三方包的完整开发测试需要另备对应夹具。上面的验证命令可以在公开仓库中独立执行。
