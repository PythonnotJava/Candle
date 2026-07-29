# Candle MVP 0 规范

状态：实现基线（后续兼容扩展）

## 1. 目标

MVP 0 用来打通以下完整链路：

```text
Candle 源码 → Lexer → AST → 语义检查 → 解释执行 → CIR → LLVM → 原生程序
```

MVP 0 只限制首轮实现范围，不删除 `keywords.txt` 与 `grammar_template/` 中已经设计的语法。

## 2. 源文件

- 源文件扩展名：`.candle`
- 源码编码：UTF-8
- 可执行程序入口：`int main()`
- 普通语句必须以分号结尾
- `//` 为行注释
- `///` 为文档行注释

## 3. 基础类型

| 类型 | 语义 |
|---|---|
| `int` | 有符号 64 位整数 |
| `double` | IEEE 754 双精度浮点数 |
| `bool` | `true` 或 `false` |
| `char` | Unicode Scalar Value |
| `String` | UTF-8 字符串 |
| `void` | 无返回值 |
| `null` | 空引用值 |

## 4. MVP 变量声明

```candle
alias inferred = 10;
int mutableValue = 20;
final answer = 42;
final int size = 100;
const version = 1;
```

首轮语义：

- `alias`：必须具有初始化表达式，由初始化表达式推断类型。
- 显式类型声明：可变绑定；使用前必须初始化。
- `final`：只允许初始化一次，之后不能重新绑定。
- `const`：Lexer 与 Parser 必须支持；完整编译期求值器在后续阶段实现。

## 5. MVP 表达式

支持：

- 字面量：整数、浮点数、布尔、字符、字符串、`null`
- 名称引用与函数调用
- 分组：`(expression)`
- 一元：`!`、`-`、`+`
- 算术：`+`、`-`、`*`、`/`、`%`
- 比较：`<`、`<=`、`>`、`>=`
- 相等：`==`、`!=`
- 逻辑：`&&`、`||`
- 赋值：`=`、`+=`、`-=`、`*=`、`/=`、`%=`
- 自增和自减：`++`、`--`

## 6. MVP 控制流

```candle
if (condition) {
    // ...
} else {
    // ...
}

when (condition) {
    // 条件为 true 时继续循环
}

for (alias i = 0; i < 10; i++) {
    // ...
}

break;
return value;
```

`when` 是 Candle 的条件循环关键字，首轮语义等价于常见语言中的 `while`。

## 7. MVP 函数

```candle
int add(int a, int b) {
    return a + b;
}

int main() {
    alias result = add(10, 20);
    print(result);
    return 0;
}
```

首轮支持普通位置参数。默认参数、命名参数、`required`、函数类型和 `lambda` 在后续垂直切片中实现。

## 8. 保留但暂缓执行语义的语法

Lexer 从第一版起识别全部既有关键字，包括：

- 类、继承、接口和泛型
- 空安全
- 异常
- `reflect`
- 装饰器和操作符重载
- FFI
- `parallel`、`section`、`signal`、`delay`

它们将在基础编译链稳定后逐项加入 Parser、语义检查器、CIR 和 Runtime。

## 9. 首轮验收程序

```candle
int factorial(int value) {
    if (value <= 1) {
        return 1;
    }

    return value * factorial(value - 1);
}

int main() {
    print(factorial(5));
    return 0;
}
```

预期输出：

```text
120
```
