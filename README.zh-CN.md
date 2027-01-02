<p align="center"><img src="assets/logo/logo.png" width="112" alt="Candle"></p>

# Candle

[English](README.md) · **简体中文** · [官网](https://www.robot-shadow.cn/extend/candle/) · [在线运行](https://www.robot-shadow.cn/extend/candle/docs/#hello) · [下载 Windows x64 SDK](https://github.com/Spiritst/Candle/releases/latest/download/Candle-windows-x86_64.zip)

Candle（烛）是一门支持原生应用、Web 和嵌入式开发的静态类型编程语言。你可以用 `parallel` 分配多核任务，把带文档注释的函数注册成 MCP 工具，也可以把第三方库作为智能体技能分发。

## 嵌入式开发

[打开 Candle Micro 网页串口工作台](https://www.robot-shadow.cn/extend/candle/micro/)，无需安装 SDK 即可编写、编译和仿真程序。支持 ESP32-C3 和 STM32F103C6/C8。桌面 Chrome 或 Edge 可授权串口，直接烧录和查看设备输出。单步执行仅限仿真。Windows SDK 同时提供 [Micro 命令行工具和示例](runtime/micro/README.md)。

## 运行第一个程序

解压 [Windows SDK](https://github.com/Spiritst/Candle/releases/latest/download/Candle-windows-x86_64.zip)，将其中的 `bin` 目录加入 PATH，把下面的程序保存为 `hello.candle`。解释器随 SDK 提供。生成原生可执行文件还需要 LLVM Clang、MSVC C++ 构建工具和 Windows SDK。

```candle
int main() {
    print("Hello, Candle!");
    return 0;
}
```

```powershell
candle run hello.candle --backend interpreter
candle build hello.candle --release -o hello.exe
```

开发浏览器应用请参阅 [Web 构建指南](spec/WEB.md)。自己构建编译器请参阅[源码构建说明](scripts/README.md)。

## 第三方库与智能体技能

一份 Candle 库也可以作为智能体的 Skill 分发。`SKILL.md` 的 YAML 文件头声明包名、SDK 要求和依赖，下面的 Markdown 正文说明这个库适合做什么、应该怎样调用。

将项目需要的库安装到 `<SDK>/pkgs` 下，或让 `CANDLE_LIB` 指向存放各个库的父目录。在已有 `main.candle` 的项目中依次执行以下命令，生成清单、检查依赖并运行程序。

```powershell
candle init
candle deps
candle run
```

命令行工具检查本地已安装的库，不会自动下载依赖。只使用标准库和项目内源码时，可以省略清单。

[安装和调用库](https://www.robot-shadow.cn/extend/candle/docs/#packages) · [第三方库仓库](https://github.com/Spiritst/pkgs) · [Grandeur](https://github.com/Spiritst/grandeur) · [Vitality](https://github.com/Spiritst/vitality) · [cmedia](https://github.com/Spiritst/cmedia)

原生库位于各自包的 `bin` 目录。从源码安装时运行包内的 `build.ps1`。参阅[原生构建](spec/NATIVE_BUILD.md)和[可选 DevTools](https://github.com/Spiritst/devtools)。

## 并行计算

`parallel` 会等所有分区完成。`signal(ready)` 块成功结束后，两个等待中的分区就能读取共享结果，生产者也能继续计算。第四个分区可以独立启动。

<details>
<summary>查看四个分区的完整示例</summary>

```candle
/// 四条数值迭代任务。两个消费者都使用生产者发布的数值，独立任务使用自己的初值。
final class Result {
    double value = 0.0;
}

double simulate(double x, int steps) {
    for (int i = 0; i < steps; i++) {
        x = 3.91 * x * (1.0 - x);
    }
    return x;
}

int main() {
    int steps = 12000000;
    Result shared = Result();
    Result tail = Result();
    Result a = Result();
    Result b = Result();
    Result c = Result();
    print(Parallel.maxWorkers());
    int start = now();
    parallel {
        section {
            signal(ready) {
                shared.value = simulate(0.17, 6000000);
            }
            tail.value = simulate(shared.value, 6000000);
        }
        delay(ready) section {
            a.value = simulate(0.2 + shared.value * 0.1, steps);
        }
        delay(ready) section {
            b.value = simulate(0.5 + shared.value * 0.2, steps);
        }
        section {
            c.value = simulate(0.73, steps);
        }
    }
    print(now() - start);
    print(shared.value);
    print(tail.value);
    print(a.value);
    print(b.value);
    print(c.value);
    return 0;
}
```

</details>

[在线示例](https://www.robot-shadow.cn/extend/candle/docs/#signals) · [Candle、C++ 和 Rust 性能实测](benchmarks/native/README.md) · [DevTools](spec/DEVTOOLS.md)

## 函数作为 MCP 工具

Candle 根据函数签名和紧贴声明的 `///` 注释生成工具说明和参数信息。可以[在线调用示例](https://www.robot-shadow.cn/extend/candle/docs/#mcp)，也可以阅读 [MCP 指南](spec/MCP.md)，了解怎样启动服务和包装现有函数。

```candle
/// 计算两个整数的和。
/// @param a 第一个整数
/// @param b 第二个整数
/// @return 两数之和
@register(timeout: 1000)
int add(int a, int b) => a + b;
```

## 项目

Candle 由 [RemindAI](https://github.com/PythonnotJava/RemindAI) 设计。语言语法确定后，多个智能体协作完成了 Rust 编译器的实现。

<details>
<summary>项目记录的参与模型</summary>

GPT5.5, GPT5.6SOL, Opus4.8, Opus5, DeepseekV4pro, Grok4.5, Sonnet5, DeepseekV4.1Flash, GPT Astra 6.3

</details>

[Apache 2.0 许可证](LICENSE)
