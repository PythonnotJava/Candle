# Candle Micro

[打开网页串口工作台](https://www.robot-shadow.cn/extend/candle/micro/) · [浏览器版说明](browser/README.md)

网页支持编辑、编译、指令仿真、USB 烧录和串口调试。桌面 Chrome 或 Edge 可通过 Web Serial 选择系统已识别的串口。无需在电脑上安装编译器。STM32 网页烧录使用 USART1，桌面命令行使用 ST-Link。只有仿真支持指令单步。

Windows SDK 已包含 `runtime/micro/bin/candlem.exe` 和 `runtime/micro/browser/site`。在本地运行静态网页时需要通过 localhost 提供该目录。若使用桌面命令行，先按照下方安装说明准备 Python 环境及目标工具链。预编译 SDK 无需 Rust。

这个目录包含独立的嵌入式命令行工具、运行时、平台适配器、串口工作台和示例。构建时只读取上层 Candle 源码和标准库，私有编译产物、工具链、日志和设备信息保存在这里。`candlem` 在电脑上把 Candle 编译成目标机器码，单片机不需要安装 Python、Rust 或桌面版 Candle。

## 本机启动

在 PowerShell 中进入 `D:\SDK\Candle\runtime\micro`。已有本地安装时无需再次安装。

```powershell
.\bin\candlem.exe version
.\bin\candlem.exe boards
.\bin\candlem.exe ports
.\bin\candlem.exe web -b esp32c3 -p COM6
```

打开 [串口工作台](http://127.0.0.1:8073/)。程序默认使用 115200、8N1。应用右侧的工具来自**最后一次成功烧录的固件**。选择或编辑左侧代码不会修改板端，只有确认“烧录运行”才会替换程序。按 `Ctrl+C` 退出。串口只能由一个程序占用，工作台运行期间请用它来烧录，或先退出工作台再用命令行。

| 功能 | 命令或操作 |
| --- | --- |
| 检查语言、包依赖和平台符号 | `.\bin\candlem.exe check examples/flow -b esp32c3` |
| 生成固件 | `.\bin\candlem.exe build examples/flow -b esp32c3` |
| 编译并写入应用分区 | `.\bin\candlem.exe run examples/flow -b esp32c3 -p COM6` |
| 写入该目标上次成功构建的镜像 | `.\bin\candlem.exe flash -b esp32c3 -p COM6` |
| 在 ESP32-C3 QEMU 中执行 | `.\bin\candlem.exe simulate examples/async.candle -b esp32c3` |
| 在 Cortex-M3 指令模拟器中验证 MCP | `.\bin\candlem.exe simulate examples/device_tools -b stm32f103c6` |
| 测试本机纯计算 | `.\bin\candlem.exe run tests/parallel.candle -b host` |
| 只读串口 | `.\bin\candlem.exe monitor -p COM6` |

ESP-IDF 默认先读取现有分区表，只写偏移与容量都匹配的 factory 应用分区。`--full` 会额外覆盖引导程序和分区表，只适用于明确要重新部署的设备。烧录前先保存原有固件。ARM 的 `flash` 适配器使用 ST-Link 和 OpenOCD。`simulate` 也会生成构建镜像，`check` 的中间文件在独立子目录。推荐直接 `run` 指定文件，避免误用旧镜像。

## 已接入的流水灯

[examples/flow](examples/flow/main.candle) 在应用层定义 `PixelStrip(8, 60)`，适用于本次实测的 GPIO8、60 颗 WS2812B、GRB 顺序。更换板子或灯带需要先核对引脚和供电。灯带 DIN 接数据输出，电源与开发板需共地。示例只点亮一段低亮拖尾。不要把示例的低亮运行结果当作板载 5V 可以供整条灯带满亮的依据。参考 [Adafruit 供电说明](https://learn.adafruit.com/adafruit-neopixel-uberguide/powering-neopixels)。

| 串口单字符 | MCP 工具 | 作用 |
| --- | --- | --- |
| `R` | `flow` | 继续，默认 28 ms 一帧。传入 `{"period":45}` 可调慢，支持 20 到 200 ms |
| `H` | `freeze` | 定格当前画面 |
| `0` | `blackout` | 停止并清空灯带。复位后默认自动播放 |
| `M` | `metrics` | 查看累计帧数、绘制和发送耗时、错误数、内存和运行状态 |
| `m` | `status` | 查看运行时间和 Candle 内存池情况 |
| `p`、`f`、`t`、`?` | | Ping、斐波那契、运行时间和帮助 |

`examples/strip` 提供一次性的单灯和逐颗测试，上电不驱动引脚。`examples/device_tools` 不驱动任何灯，提供基础诊断。`lib/embedded/pixels.candle` 提供复用帧缓冲的 `PixelStrip`。硬件驱动缓存一个 RMT 发送通道，切换引脚会重建，调用 `PixelBus.close()` 可主动释放。

## 函数即工具，库即 Skill

直接使用 Candle 的注释和注册语法，入口只公开显式注册的顶层同步函数。`@registerWrapper` 从逐参数直接转发的函数继承文档。例子可单独保存为 `main.candle`。

```candle
import embedded;

/// Read the time since power-on.
/// @return Elapsed milliseconds.
@register(timeout: 1000)
int uptime() => millis();
```

编译器从语法树提取工具描述、参数、默认值和返回类型，生成一个经 Candle 类型检查的串口调度循环。只有工具且没有 `main` 时自动生成入口。若已有本地 `main`，可用 `--mcp` 或指定 `metadata.mcp.entry` 选择工具入口。可选生命周期函数有 `void onStart()`、`void onSerial(int key)`、`int onTick()`，最后一个返回下一次唤醒前可等待的毫秒数。耗时函数会阻塞本轮调度，应拆成多帧工作。

板子只执行编译好的已注册函数。电脑端处理 JSON-RPC、类型检查、超时和传输，串口使用带固件标识、请求号及 CRC 的小帧。每次调用最多 384 字节输入载荷、393 字节输出载荷，每个列表至多 32 项。支持 `int`、`double`、`bool`、`String`、`List<T>` 和具有公开字段的简单记录。暂不支持可空参数、跨请求 Handle、进度通知和取消板端已开始的计算。超时终止的是主机等待。固件标识和 CRC 用于检测不匹配和传输错误，不提供身份认证。

保持工作台运行。在 Agent 的 MCP 客户端中使用以下 stdio 配置，客户端需支持本 SDK 的 `2026-07-28` 协议、`server/discover`、`tools/list` 和 `tools/call`。前端通过回环连接复用串口，无需第二次打开 COM6。

```json
{
  "mcpServers": {
    "candle-micro": {
      "command": "D:\\SDK\\Candle\\runtime\\micro\\bin\\candlem.exe",
      "args": ["mcp", "--http", "8073", "-b", "esp32c3", "-p", "COM6"]
    }
  }
}
```

按需改用 HTTP，在退出现有工作台后启动下列命令。客户端向 `http://127.0.0.1:8073/mcp` 发 POST，携带 Bearer 令牌和与请求体匹配的 `Mcp-Method`、`Mcp-Protocol-Version`、`Mcp-Name`（仅调用工具时）。`--http` 指电脑的 TCP 端口，`-p` 指串口。`mcp` 默认使用 stdio，传入项目目录时读取 manifest 的 transport，显式参数优先。

```powershell
$env:CANDLEM_MCP_TOKEN = [Guid]::NewGuid().ToString("N")
.\bin\candlem.exe mcp --transport http -b esp32c3 -p COM6 --http 8073
```

`web` 默认仅监听本机。本机界面能构建和烧录，应只运行可信源码。局域网串口需明确设置随机 `CANDLEM_WEB_TOKEN`（至少 24 个字符）和 `--bind` 指定电脑实际的局域网 IPv4。远程页面仅开放串口收发，不开放编译、烧录、复位或 MCP。它使用明文 HTTP，只适合可信隔离网络。设备本身无需 Wi-Fi。

### SKILL.md

[示例库](examples/device_tools/SKILL.md) 可作为 Agent Skill 供发现，也可被 [流水灯项目](examples/flow/SKILL.md) 直接导入。上层 `name` 和 `description` 面向 Agent，`metadata` 面向编译器。标准库和无依赖的独立程序可以不写清单。

```yaml
---
name: my-device
description: Read the onboard clock when diagnosing a device.
metadata:
  format: "1"
  package: my_device
  sdk: ">=0.1.3"
  target: [embedded]
  embedded:
    architectures: [arm, riscv32]
    peripherals: [clock, uart]
  mcp:
    entry: main.candle
    transport: stdio
---
```

`metadata.dependencies` 可指定相对包目录，已安装的包按 SDK 规则校验版本和来源。Micro 优先查找私有 `pkgs`，再看 `CANDLE_LIB` 或 SDK 的 `pkgs`。会递归检查目标平台和使用的库。`metadata.embedded` 还接受 `board`、`boards`、`os`、`framework`、`runtime.pool`、`runtime.roots`、`runtime.stack`、`runtime.async`。`profile: bare` 适用于无托管分配的程序，见 [tests/bare](tests/bare/SKILL.md)。

## 架构与验证范围

* `src/` 和 `build.rs` 只读复用 SDK 的模块加载、依赖检查、注册规则、固定宽度类型、语义分析、CIR 和 LLVM 代码生成。`lower.py` 将可验证的字符串字面量放入只读区。`runtime/` 是受限的 C11 运行时，覆盖基本对象、字符串、集合子集、typed_data、异常、协作式 Future、定时器和单核任务依赖。`parallel` 在当前单核目标上按依赖顺序执行。
* `boards/*.json` 定义架构、资源与能力。`platforms/` 负责启动、时钟与硬件接口，`adapters/` 负责构建、模拟和刷写。新增同系列设备先添加目标描述，新增芯片系列则还需提供平台实现和构建适配。`lib/embedded` 存放面向应用的 Candle API。
* ESP32-C3 使用 RV32IMC 和 ESP-IDF FreeRTOS。已实板验证串口、MCP、RMT 灯带、异步、typed_data、内存回收和任务依赖。ADC、SPI、I²C 和 PWM 目前只测试了参数保护。QEMU 不替代真实外设，当前拒绝会依赖 ADC、灯带 RMT 的固件。
* STM32F103C6 与 C8 使用 Cortex-M3 裸机启动、8 MHz HSI、SysTick 和 USART1（PA9/PA10）。已编译并通过 Thumb 指令仿真，串口与时钟由模拟器提供。尚未实板验证。`host` 只适合逻辑回归。
* 当前没有完整移植所有桌面标准库、操作系统 API 和第三方原生库。不可用的运行时符号在检查或链接阶段报告。资源预算应按业务设置，内存池耗尽会停止程序并报告错误。

## 安装与回归

本机开发环境为 Windows x64、Python 3.12、Rust、LLVM/Clang、CMake。首次在新的 Candle 源码目录安装可运行以下命令。ESP 安装会下载官方 ESP-IDF 5.4.2、RISC-V GCC、ROM 文件和 QEMU。ARM 另需 `arm-none-eabi-gcc` 与可选的 OpenOCD，可来自 PATH 或本机 PlatformIO。

```powershell
python setup.py --esp
python setup.py --esp --verify
python tests/smoke.py --arm --esp
python tests/tools.py --stress 195
```

前三条命令不会刷写设备。最后一条需要已运行的串口工作台和诊断、流水灯或单灯示例，测试不主动调用改变灯光的工具。设备原始镜像和私有安装数据在 `.local` 下，不应提交或随示例分发。
