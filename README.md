<p align="center"><img src="assets/logo/logo.png" width="112" alt="Candle"></p>

# Candle

**English** · [简体中文](README.zh-CN.md) · [Website](https://www.robot-shadow.cn/extend/candle/?lang=en) · [Try Candle](https://www.robot-shadow.cn/extend/candle/docs/?lang=en#hello) · [Windows x64 SDK](https://github.com/Spiritst/Candle/releases/latest/download/Candle-windows-x86_64.zip)

Candle is a statically typed language for native, web and embedded applications. Use `parallel` for multicore work, expose documented functions as MCP tools, and share libraries as agent skills.

## Embedded development

[Open Candle Micro in your browser](https://www.robot-shadow.cn/extend/candle/micro/) to write, compile and simulate a program without installing the SDK. Select ESP32-C3 or STM32F103C6/C8 and use Web Serial in desktop Chrome or Edge to flash firmware and inspect serial output. Single stepping is available in the simulator. The Windows SDK also includes the [Micro command-line tools and examples](runtime/micro/README.md).

## Run a program

Extract the [Windows SDK](https://github.com/Spiritst/Candle/releases/latest/download/Candle-windows-x86_64.zip), add its `bin` directory to your PATH and save this program as `hello.candle`. The interpreter runs directly from the SDK. Native builds also require LLVM Clang, the MSVC C++ build tools and the Windows SDK.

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

For a browser project, see [Web builds](spec/WEB.md). To build the compiler itself, follow the [source build guide](scripts/README.md).

## Packages and skills

A Candle library can double as an agent skill. The YAML header of `SKILL.md` declares its package name, SDK requirements and dependencies. The Markdown body explains when to use it and how to call its API.

Install the libraries your program imports under `<SDK>/pkgs`, or set `CANDLE_LIB` to their parent directory. In a project with `main.candle`, run the following commands to generate a manifest, check installed dependencies and start the program.

```powershell
candle init
candle deps
candle run
```

The launcher checks installed packages without downloading them. Projects that use only local files and the standard library can omit the manifest.

[Package guide](https://www.robot-shadow.cn/extend/candle/docs/?lang=en#packages) · [Package repository](https://github.com/Spiritst/pkgs) · [Grandeur](https://github.com/Spiritst/grandeur) · [Vitality](https://github.com/Spiritst/vitality) · [cmedia](https://github.com/Spiritst/cmedia)

Native libraries live in each package's `bin` directory. Run the package's `build.ps1` once when installing from source. [Native builds](spec/NATIVE_BUILD.md) · [Optional DevTools](https://github.com/Spiritst/devtools)

## Parallel work

A `parallel` block waits for all its sections. When `signal(ready)` finishes, both waiting sections can read the published value while the producer continues. The fourth section can start immediately.

<details>
<summary>Run the four-section example</summary>

```candle
/// Each section writes to a separate result.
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

[Interactive examples](https://www.robot-shadow.cn/extend/candle/docs/?lang=en#signals) · [Candle, C++ and Rust benchmarks](benchmarks/native/README.md) · [DevTools](spec/DEVTOOLS.md)

## Functions as MCP tools

Candle uses the function signature and adjacent `///` comments to describe the tool and its parameters. [Run the example](https://www.robot-shadow.cn/extend/candle/docs/?lang=en#mcp) or see the [MCP guide](spec/MCP.md) for serving and wrapping existing functions.

```candle
/// Add two integers.
/// @param a First integer
/// @param b Second integer
/// @return Sum of the two integers
@register(timeout: 1000)
int add(int a, int b) => a + b;
```

## Project

[RemindAI](https://github.com/PythonnotJava/RemindAI) designed Candle (烛). After the language syntax was designed, AI agents collaborated on the Rust compiler.

<details>
<summary>Models credited by the project</summary>

GPT5.5, GPT5.6SOL, Opus4.8, Opus5, DeepseekV4pro, Grok4.5, Sonnet5, DeepseekV4.1Flash, GPT Astra 6.3

</details>

[Apache License 2.0](LICENSE)
