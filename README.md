# Candle 0.1.0

---

<div align="center">
  <img src="assets/logo/logo.png" alt="Logo" width="128" />
</div>

---

## 🔥 关于 Candle

**Candle**（汉译：**烛**，由"火"和"虫"组成）是一款现代化的多范式编程语言，专注于高性能、低占用、简洁语法和强大的并行计算能力，Candle的函数本身可以作为MCP服务传输。

### 设计理念

> **"Candle语法设计完后，剩下完全由Agent基于Rust实现编译器，基于GPT5.5、GPT5.6SOL、Opus4.8、Opus5、DeepseekV4pro、Grok4.5、Sonnet5、DeepseekV4.1Flash、GPT Astra 6.3这些LLM协作实现"**

> Candle由[RemindAI](https://github.com/PythonnotJava/RemindAI)设计

---

### 技术特点

- **LLVM 后端** - 利用 LLVM 生成优化的机器码
- **垃圾回收** - 自动内存管理，避免内存泄漏
- **原生编译** - 编译到独立的可执行文件
- **原生运行时** - 随生成的可执行文件链接。
- **性能实测** - [Candle、C++ 和 Rust 的单线程与并行基准](benchmarks/native/README.md)

---

### Hello, World!

创建 `hello.candle` 文件：

```candle
int main() {
    print("Hello, Candle!\n");
    return 0;
}
```

⚡ 并行计算特性

Candle 的 `parallel` 关键字让并行编程变得简单：

### parallel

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

## 📄 许可证

本项目采用 Apache-2.0 许可证 - 详见 [LICENSE](LICENSE) 文件。
