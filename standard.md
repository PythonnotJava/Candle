# Candle 设计标准

- 可执行的Candle文件下必须有main函数作为入口
- 语言大部分设计、API设计风格遵循Dart语言的，小部分参考Python的
- candle使用 `///` 表示文档注释，使用`//` 表示注释
- 必须有分号作为分隔
- candle的FFI和ellipsis接口功能面向Rust ABI，完全抛弃C ABI

int       = 有符号 64 位
double    = IEEE 754 双精度
bool      = true / false
char      = Unicode scalar value
String    = UTF-8
null      = 空引用
Map       = 字典

## 文档注释

把连续的 `///` 独立写在声明正上方。每行去掉 `///` 和紧随其后的一个可选空格，其余缩进保留，换行统一为 `\n`。用单独一行 `///` 分段。空白行、普通 `//` 注释和行尾的 `///` 会断开绑定。成员的文档可以写在已有注解之前。

内置函数 `docOf(声明)` 返回完整文档字符串，包含标签。可以直接打印、赋给 `const String` 或调用字符串方法。编译器按声明的作用域和可见性查找文档，不执行目标函数或 getter。已声明但未写文档的目标返回 `""`。未知名称、不可访问的成员、字符串形式的名字和函数调用表达式都会产生编译错误。

| 查询 | 读取的声明 |
| --- | --- |
| `docOf(add)`、`docOf(api.add)` | 函数、局部函数或模块别名下的函数 |
| `docOf(User)`、`docOf(UserId)` | 类、泛型声明或类型别名 |
| `docOf(User.new)`、`docOf(User.named)` | 显式声明的无名或命名构造函数 |
| `docOf(User.name)`、`docOf(user.greet)` | 字段、getter、方法或 `reflect` 扩展成员，按静态类型查找 |
| `docOf(x)` | 当前作用域中最近的形参、变量或常量。变量的文档不会随赋值改变 |

### 按标签读取

以下写法直接接在 `docOf(...)` 后，结果都是 `String`。赋值给字符串变量后，变量只保存查询结果。没有对应内容时返回 `""`。

| 写法 | 内容 |
| --- | --- |
| `docOf(add).description` | 第一个标签之前的说明 |
| `docOf(add).param("a")` | 形参前的 `///`，缺省时读取 `@param a`。名称必须是字符串字面量，在函数内也可用 `docOf(a)` |
| `docOf(add).returns` | `@return` 或 `@returns` |
| `docOf(add).throws` | `@throws` |
| `docOf(add).example` | `@example` |

标签从去掉注释前缀后的行首开始，内容可跨行，直到下一个标签。同名标签的内容用换行连接。三个反引号包围的代码块中的标签按普通文本保留。

运行 `candlec run examples/documentation.candle` 可查看[完整示例](examples/documentation.candle)。
