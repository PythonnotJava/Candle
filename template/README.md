# Candle 语法模板

本目录是 Candle 语言的语法模板集合。**所有 8 个模板都已通过 `candlec check` 且可用
`candlec run <file> --backend interpreter` 正常执行**（exit code 0）。

如果某个写法在本目录里没出现，请以 `spec/GRAMMAR_COVERAGE.md` 与
`keywords.txt` 为准 —— 它们是权威清单。

## 模板文件

| 文件 | 内容 |
|---|---|
| `01_keywords.candle` | 关键字总览：类型、控制流、类与接口、空值、异常、lambda |
| `02_operators.candle` | 运算符与优先级表（含 `**` 幂、`~/` 整除） |
| `03_annotations.candle` | `@operator` / `@override` / `@deprecated` / `@builtin` |
| `04_classes.candle` | class、inherit、implement、ellipsis class、static、reflect、泛型类 |
| `05_generics.candle` | 泛型类、泛型函数、泛型容器、`typedef` 别名 |
| `06_exceptions.candle` | try / catch / final / throw、多 catch、异常传播 |
| `07_stdlib_api.candle` | List / Set / Map / String / Iterator / Type 的真实 builtin |
| `08_lambda_functional.candle` | 函数类型、lambda、闭包、可变捕获、默认/命名参数 |
| `09_ellipsis_placeholder.candle` | `ellipsis` 两种用法 + 新占位语法 `unimplemented()` |
| `10_enum_idiom.candle` | 没有 `enum` 关键字时的写法：`final class` + `static final` 常量 |

学习顺序建议：01 → 02 → 07 → 04 → 06 → 05 → 08 → 03，另见 09（ellipsis 占位）与 10（枚举惯用法）。

## 与旧版文档的差异（重要）

旧版模板与旧版 README 里有若干**并不存在**的关键字，已全部移除：

| 旧写法（错） | 现行写法（对） |
|---|---|
| `while` | `when` |
| `interface` | `ellipsis class` |
| `implements` | `implement` |
| `extends` | `inherit` |
| `extension` | `reflect` |
| 函数体里的 `ellipsis;` | `unimplemented();`（库函数，运行即抛 UnimplementedError） |
| `finally` | `final` |
| `new Dog()` | `Dog()` |
| `@async` `@parallel` `@inline` `@pure` `@test` | 都不存在（见下） |
| `/* */` 块注释 | 不支持，只有 `//` 与 `///` |

补充说明：

- `switch` / `case` / `enum` / `abstract` 属于**已冻结、暂不引入**的设计，不是遗漏。
- 注解实际只识别 4 个：`@operator`、`@override`、`@deprecated("...")`、`@builtin`
  （`@builtin` 由编译器注入，用户代码不写）。注解**只能写在类成员上**，
  不能写在顶层函数上。
- 三元 `? :`、空安全 `?.` `??` `??=`、非空断言 `!`、类型断言 `x assert T`
  **都已经实现**，不是"尚未定义"。
- `**`（幂，右结合）与 `~/`（整除，向下取整）已经实现：
  `2 ** 3 ** 2 == 512`，`-2 ** 2 == -4`，`7 ~/ 2 == 3`，`-7 ~/ 2 == -4`。
  它们也可以被 `@operator __pow__` / `__floordiv__` 重载。

## 已知实现限制（写模板时踩到过的坑）

这些都是在验证模板时真实撞到的问题，写 Candle 代码时要避开：

1. **lambda lifting 限制**：lambda 的返回值必须是"可直接推断"的表达式。
   以下两种写法会报 `Lambda lifting failed: a Lambda must return a directly
   inferable value in this implementation`：
   - lambda 体内先赋值给局部变量再 `return` 该变量；
   - lambda 体内返回另一个函数调用的结果，如 `=> s(f(value))`。
   （块形式 lambda 只做 `counter += step; return counter;` 这种是可以的。）
2. **接口方法不要标 `@override`**：`implement` 的接口不是父类，会报
   `S0072: method is marked @override but no superclass method exists`。
   `@override` 只用于 `inherit` 的父类方法。
3. **`List<T>` 目前只有** `add` / `contains` / `length` / `isEmpty`，
   没有 `remove`、`sort`、`indexOf` 等。
4. **`Math` 类不存在**：`Math.abs(...)` 会报 `S0025 undefined variable`。
   数学函数在 `lib/core/math.candle` 里，但 `lib/` 目前只是规范源，
   编译器**不加载**它们。
5. **没有内置 `Exception` 基类**：`throw Exception(...)` 运行时会报
   `undefined function Exception`。要自己声明异常类（见 `06_exceptions.candle`）。
6. **用 `: super(...)` 的构造器要显式赋值字段**：
   `Circle(double radius) : super("circle");` 不会初始化 `radius`，
   应写成 `Circle(this.radius) : super("circle");`。
7. **`this.items = [...]` 不能写在 `: super(...)` 槽位**：`:` 后面只接受 `super`。
8. **在类内 `this.count++` 报 S0028**（"increment or decrement target must be
   ..."），改用 `this.count = this.count + 1`。
9. **把 int 装箱成 `Object` 后访问成员**（`.hashCode` / `.runtimeType`）
   在解释器运行时会报 `member access requires an object`。引用类型没问题。
10. **`List<T>` 的 `contains` 返回 bool**，所以 `int x = list.remove(...)`
   这类期望 `T` 的调用来错了类型（S0043）。

## 使用

```bash
candlec check template/01_keywords.candle        # 类型检查
candlec run   template/01_keywords.candle        # 原生后端运行
candlec run   template/01_keywords.candle --backend interpreter
candlec build template/01_keywords.candle -o out.exe
```

## 主函数模板

```candle
int main() {
    print("Hello, Candle!");
    return 0;
}
```

注意 `print` 自带换行，不需要写 `\n`。

---

详细的功能覆盖矩阵见 `spec/GRAMMAR_COVERAGE.md`，
关键字清单见 `keywords.txt`。
