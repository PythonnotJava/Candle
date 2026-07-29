# Candle 托管对象与 GC ABI（第 1 版）

状态：实现基线；Runtime ABI 版本 2。

## 1. 目标

第一版托管堆为后续 `String`、集合、类实例、闭包、异常与并行捕获环境提供统一基础。

```text
LLVM 生成代码
  ↓ C ABI
Candle Runtime
  ├── 托管对象分配
  ├── UTF-8 String
  ├── Shadow Root Stack
  └── Mark-Sweep GC
```

## 2. 对象引用

Candle 引用在生成代码中统一表示为 LLVM `ptr`。对象实际布局由 Runtime 私有管理；编译器不得直接依赖 Rust enum 或 Rust ABI。

Runtime C ABI 使用不透明指针：

```text
CandleObject* = ptr
CandleString* = ptr
```

空引用使用 `null`。

## 3. 对象头

逻辑对象头字段：

```text
type_id        对象种类
marked         GC 标记位
```

第一版 Runtime 内部使用 Rust 结构表达；正式跨语言对象布局稳定后再公开固定字节布局。

首个类型编号：

```text
1 = String
```

## 4. String

- 编码固定为 UTF-8。
- 字符串对象持有字节序列，不依赖 NUL 结尾。
- 字符串常量在程序启动/首次执行时复制到托管堆。
- `String + String` 创建新的托管字符串。
- String 对象不可变。

Runtime ABI：

```text
candle_rt_string_from_utf8(data, length) -> ptr
candle_rt_string_concat(left, right) -> ptr
candle_rt_print_string(value)
```

## 5. GC Roots

生成代码为每个引用类型局部槽注册 Shadow Root：

```text
candle_rt_gc_add_root(address_of_pointer_slot)
candle_rt_gc_remove_root(address_of_pointer_slot)
```

Root 保存的是“指针槽地址”，GC 收集时读取槽中的当前对象指针。因此变量重新赋值后无需重新注册。

所有函数出口（包括提前 return）都必须注销本函数注册的 roots。

## 6. Mark-Sweep

收集流程：

```text
清除全部 mark
→ 从 root slots 读取对象
→ 递归标记可达对象
→ sweep 未标记对象
→ 清除存活对象 mark
```

当前 trace 覆盖实例字段、List/Set/Map、Iterator、Closure、Cell、Generator、Future、Stream，以及 scheduler continuation/timer 和 pending exception 等 Runtime 隐式 roots。引用位由类型布局或 reference mask 精确标识。

## 7. 收集时机

Native LLVM 已为每个引用类型 SSA 临时值和引用类型局部槽注册 shadow root，普通分配点可以按阈值或 `CANDLE_GC_STRESS` 触发收集。

并行 worker 存在“Runtime 返回新指针到生成代码写入 root”之间的跨线程发布窗口。因此在完整 stop-the-world/safepoint handshake 建立前：

- parallel region 内允许并发分配，但推迟自动 collection；
- 最外层 worker team join 后立即在主线程执行一次安全 collection；
- caller roots 在 join 时仍有效，worker stack roots 已注销；
- `gc_shutdown` 清空 scheduler、timer、pending exception、全部 roots 并回收整个 heap。

静态引用字段在 Native `main` 执行 static initializer 前注册为进程生命周期 root。

## 8. 安全约束

- Runtime 不得解引用不属于托管堆的对象指针。
- null String 打印为 `null`。
- UTF-8 输入按字节复制；非法 UTF-8 输出时使用替换字符。
- 编译器必须在引用局部槽和 SSA root 槽注册前先写入 null。
- 所有 return、异常返回、async/stream suspend、yield、complete 和 fail 路径必须注销当前 stack roots。
- Future、Stream 与 Generator 进入终态后必须清除不再需要的 frame slots、awaiting 和 current 引用，避免逻辑保活泄漏。
- GC API 通过互斥锁保护；parallel region 使用 join safepoint，真正并行 stop-the-world GC 后续实现。
