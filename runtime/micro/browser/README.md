# Candle Micro 网页工作台

将 [Candle-Micro-Pages.zip](./Candle-Micro-Pages.zip) 解压到 GitHub Pages 发布目录或任意子目录，保留同级文件和 `.nojekyll`。也可直接发布 `site/` 中的内容。入口是 `index.html`。所有运行资源使用相对路径，站点只需静态 GET，无需上传工程、启动编译服务或连接本地代理。访问者不需要安装 Candle、Python、Node、ESP-IDF 或 Arm 工具链。

## 从第一行代码到实板

1. 用桌面 Chrome 或 Edge 访问 HTTPS 站点或本机回环地址。请勿双击本地 HTML。浏览器不支持 [Web Serial](https://developer.chrome.com/docs/capabilities/serial) 时，仍可编译、仿真和下载固件。使用实板需要系统已能识别该串口、数据线和用户授权。
2. 选择目标。ESP32-C3 和 STM32F103C8 可从「初识 Candle」开始，C6 请选择「异步计时」或「GPIO 输出」。按 Ctrl + Enter 编译，点击「仿真」检查输出。右侧显示机器指令地址、函数、栈和内存池，可暂停和单步。示例草稿保存在当前浏览器中，分享电脑时请注意。
3. 先确认目标、供电、接线、串口和已有固件备份。关闭占用该串口的程序。点击「烧录运行」，选定设备并确认覆盖。成功后页面重新连接串口。只读取现有固件时，点击「连接串口」，无需重新烧录。
4. 运行带 `@register` 或 `@registerWrapper` 的代码后，可以在工具面板填写 JSON 参数并调用。连接现有固件时，选择编译该固件的同一份源码和板型，点「编译」生成对应工具目录。网页使用串口协议调用工具，无法作为任意外部 Agent 可以直连的常驻 MCP 服务。
5. 「彩虹流水灯」使用 GPIO8 上的 60 颗 WS2812B。接线不同时先改源码。点击「性能」查看帧数、绘制时间和错误数，点击「流水」恢复运行。控制台直接发送小写 `p` 可以测试回显。可选文本、换行或十六进制输入，可导出日志。

## 目标和限制

| 目标 | 运行时 | 用户代码上限 | 内存池 | 实板接口 |
| --- | --- | ---: | ---: | --- |
| ESP32-C3 | ESP-IDF / FreeRTOS | 192 KiB | 24 KiB | [esptool-js](https://espressif.github.io/esptool-js/) 与 USB 串口，4 MB 以上 Flash |
| STM32F103C6 | Cortex-M3 裸机 | 23,016 B | 2 KiB | USART1 系统引导程序，32 KiB Flash，10 KiB RAM |
| STM32F103C8 | Cortex-M3 裸机 | 47,960 B | 6 KiB | USART1 系统引导程序，64 KiB Flash，20 KiB RAM |

- ESP 下载的 `.bin` 是应用镜像，地址为 `0x10000`。仅支持匹配的 factory 分区，拒绝 OTA、加密和安全启动配置。已有分区时保留引导和数据区。若检测到目标区域为空，二次确认后才能写入引导和分区表。
- STM32 使用 [AN3155](https://www.st.com/resource/en/application_note/an3155-usart-protocol-used-in-the-stm32-bootloader-stmicroelectronics.pdf) 串口方式，需 3.3 V USB 转串口并共地，按具体板卡说明进入系统存储器引导模式。按 1 KiB 页擦除应用占用区域，分块写入回读。完成后恢复 BOOT0 为低并复位。未实现 ST-Link。C6 省略 MCP、typed_data 和并行运行时。C8 也精简了数学及浮点格式化函数。两种 STM32 模板只接入计时、GPIO 和串口。
- 在 Worker 内运行 Candle 0.1.3 的 Wasm 前端和中间代码生成器。浏览器后端将匹配的 IR 子集生成为 RISC-V 或 Thumb-2 指令，链接到预构建的运行时模板。固件镜像包含固定空间，尺寸和执行速度会与桌面 LLVM 优化构建不同。遇到不支持的指令、运行时符号或空间不足时停止编译。内存参数按模板容量核对，无法在页面任意重配运行时。
- 仿真执行生成的机器指令，并使用模拟运行时处理外设。只能近似计时、GPIO、串口及灯带行为。实板调试依靠串口、日志、性能计数器和工具调用，机器指令单步仅限仿真。
- 单文件可用 `int main()`。目录工程根目录放置 `main.candle`，有依赖时附上 `SKILL.md`，本地包放在 `pkgs/<包名>/SKILL.md` 和 `pkgs/<包名>/lib/<包名>.candle`。声明 `metadata.target: [embedded]`，依赖用版本范围或本地路径。内置 `device_tools`。网页不下载 Git 仓库或原生扩展。

## 维护者构建

以下命令从 `runtime/micro` 执行。已有站点可独立发布。重建才需要 Rust 的 wasm32-unknown-unknown 目标、Node、Micro 开发工具链、Clang 和 Wasm C 头文件。模拟器构建默认从 emcc 所在目录定位头文件，也可以设置 `WASM_SYSROOT`。

```powershell
npm ci --prefix browser --ignore-scripts
$env:CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$env:USERPROFILE=/home/build"+[char]31+"--remap-path-prefix=$((Resolve-Path ../..).Path)=/candle"
cargo build --locked --manifest-path browser/compiler/Cargo.toml --release --target wasm32-unknown-unknown
Copy-Item browser/compiler/target/wasm32-unknown-unknown/release/candlem_web.wasm browser/site/compiler.wasm
.\.local\venv\Scripts\python.exe browser/prepare.py stm32f103c6 stm32f103c8
$env:MICRO_ADC='1'
.\.local\venv\Scripts\python.exe browser/prepare.py esp32c3
Remove-Item Env:MICRO_ADC
.\.local\venv\Scripts\python.exe browser/prepare.py esp32c3
python browser/sim-build.py
node browser/bundle.mjs
python browser/pack.py
```

`browser/worker.js`、`browser/flash.js` 是源文件，`site/` 下同名文件由打包器生成。维护者重新构建时需保留 `site/NOTICE.txt` 及相关许可。不要将开发工具目录发布到 Pages。

## 本地验证

```powershell
node browser/tests/ir.mjs
node --experimental-global-webcrypto browser/tests/link.mjs
node browser/tests/sim.mjs
node browser/tests/flash.mjs
.\.local\venv\Scripts\python.exe browser/tests/verify.py
```

最后一项使用 QEMU 和 Unicorn 独立验证固件，需先生成本地模板。串口协议测试使用内存中的 ROM 模拟端，不会操作真实串口。页面测试要在另一终端启动本地静态服务器，并安装维护者使用的 Playwright Chromium。

```powershell
python -m http.server 8087 --bind 127.0.0.1 --directory browser/site
```

```powershell
$env:TEST_URL='http://127.0.0.1:8087/'
python browser/tests/page.py
```

