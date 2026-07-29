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
