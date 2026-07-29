# Candle 标准库源码

该目录保存**用 Candle 自身编写和声明的标准库**。编译器与 Runtime 中只保留无法用普通 Candle 表达的底层原语。

目录约定：

```text
lib/
├── core/          Object、Type、String 与 Prelude 全局函数
├── collection/    Iterable、Iterator、Collection、List、Set、Map
├── io/            文件与流
├── concurrent/    Future、Stream、Task 与 parallel 支撑 API
└── http/          HTTP 客户端请求、响应与异常 API
```

`core` 和 `collection` 中指定的 Prelude 类型由编译器隐式注册，用户无需 import。当前 `.candle` 文件先作为标准库公开 API 的规范源；随着 native/ellipsis 声明和接口机制完善，会逐步由编译器直接加载和编译。
