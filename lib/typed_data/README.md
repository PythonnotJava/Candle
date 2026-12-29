# typed_data

Candle 标准库，用连续的字节存储定长数字列表、二进制字段和多通道数据。接口参考 [Dart typed_data](https://api.flutter.dev/flutter/dart-typed_data/)，另提供四个双精度分量的 `Float64x4` 和 `Float64x4List`。可直接给 image 传递像素，也可用 `Uint8List` 读写 [WebAssembly 线性内存](../wasm/README.md)。

```candle
import typed_data;

int main() {
    Uint8List bytes = Uint8List(64);
    ByteData header = ByteData.sublistView(bytes, end:8);
    header.setUint32(0, 1920, endian:Endian.little);
    header.setUint32(4, 1080, endian:Endian.little);

    Float64x4List colors = Float64x4List.view(bytes.buffer, offsetInBytes:32);
    colors[0] = Float64x4(0.2, 0.4, 0.8, 1.0);
    colors.scaleInPlace(0.5);
    Float64List lanes = Float64List.sublistView(colors);
    print(lanes[2]);  // 0.4
    return 0;
}
```

## 类型选择

| 用途 | 类型 |
|---|---|
| 原始字节与二进制文件 | `Uint8List`、`ByteBuffer`、`ByteData`、`BytesBuilder`、`Endian` |
| 有符号整数 | `Int8List`、`Int16List`、`Int32List`、`Int64List` |
| 无符号整数 | `Uint8List`、`Uint16List`、`Uint32List`、`Uint64List` |
| 限制写入值在 0 到 255 | `Uint8ClampedList` |
| 浮点数 | `Float32List`、`Float64List` |
| 多通道值 | `Float32x4`、`Float64x2`、`Float64x4`、`Int32x4` |
| 紧凑的多通道列表 | `Float32x4List`、`Float64x2List`、`Float64x4List`、`Int32x4List` |

`Uint8List` 每项一个字节，写入 300 后读出 44。`Uint8ClampedList` 写入 300 后读出 255。`Uint64List` 保存全部 64 位，Candle 的 `int` 有符号，最高位为 1 时用 `unsignedText(i)` 获取完整无符号十进制文本。

## 内存、视图与批量操作

- `Uint8List(n)` 分配清零的固定长度空间。`length` 以元素计数，`offsetInBytes`、`lengthInBytes` 和 `elementSizeInBytes` 以字节计数。单块存储上限 512 MiB。
- `Uint8List.fromList(values)` 复制普通列表。`a.toList()` 转回普通列表。`a.sublist(start, end)` 复制左闭右开区间。
- `Uint8List.sublistView(a, start:2, end:6)` 共享原存储，起止位置按 **a 的元素** 计数。`Uint32List.view(a.buffer, offsetInBytes:4, length:2)` 的偏移相对于整块缓冲区，长度按 **目标元素** 计数。`a.buffer.asUint8List()` 可以访问整块存储，包含原视图以外的字节。
- 类型化视图的偏移和字节数必须是元素宽度的整数倍。列表以小端存储。`ByteData` 允许非对齐读写，`getUint32`、`setFloat64` 等默认大端，可传 `endian:Endian.little`。
- `a.setRange(start, end, source, skip:0)` 允许区间重叠。标量列表提供 `fillRange` 和 `sum()`，浮点列表及浮点向量列表提供 `scaleInPlace(factor)`。大批量操作优先使用这些方法，减少逐项访问开销。
- `Float64x4` 的四个分量为 `x`、`y`、`z`、`w`，支持按索引读取、逐分量算术、`dot`、`shuffle` 等操作。每个 `Float64x4List` 元素占 32 字节。向量类型描述数据布局，不保证每次运算都使用硬件 SIMD。
- `Uint8List.fromUtf8(text)` 直接编码 UTF-8，`bytes.toUtf8()` 解码当前视图，遇到无效编码抛出 `StateError`。`bytes.toUtf8(strict:false)` 使用替换字符。可与 [zlib](../zlib/README.md) 或 [zip](../zip/README.md) 直接交换压缩数据。
- `Uint8List.readFile(path)` 读取二进制文件，`bytes.writeFile(path)` 只写入当前视图。`BytesBuilder` 用 `addByte`、`add`、`addList` 追加数据，`toBytes()` 复制快照，`takeBytes()` 转移已使用区间并清空构建器。
- 越界、尺寸或对齐错误会抛出 `RangeError`，文件读写失败会抛出 `StateError`。视图持有存储，原列表离开作用域后视图仍然有效。

## 运行

`typed_data` 随 Candle SDK 安装，无需配置 `CANDLE_LIB`。原有项目保留 `import typed_data;` 即可。从 SDK 根目录运行下列命令。

```powershell
bin/candlec.exe run lib/typed_data/examples/packed.candle --backend interpreter
bin/candlec.exe build lib/typed_data/examples/benchmark.candle --release -o build/typed_bench.exe
build/typed_bench.exe
bin/candlec.exe run lib/typed_data/tests/buffer_conformance.candle --backend interpreter
```

[共享视图示例](examples/packed.candle) · [4K 缓冲区基准](examples/benchmark.candle) · [边界和数值测试](tests/buffer_conformance.candle)
