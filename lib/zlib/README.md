# zlib

Candle 标准库，随 SDK 安装。`import zlib;` 提供压缩、解压和校验。二进制接口使用 [typed_data](../typed_data/README.md) 的 `Uint8List`。需要按文件名创建和读取归档时，使用 [zip](../zip/README.md) 或 [tar](../tar/README.md)。

## 压缩文本和文件

```candle
import zlib;
import typed_data;

int main() {
    Uint8List compressed = Zlib.compressString("你好，Candle！", level:9);
    print(Zlib.decompressString(compressed));

    Uint8List original = Uint8List.fromUtf8("123456789");
    Uint8List member = Zlib.gzip(original);
    print(Zlib.gunzip(member).toUtf8());
    print(Zlib.crc32(original)); // 3421780262
    return 0;
}
```

压缩二进制文件时可直接使用 `Uint8List.readFile(path)` 和 `bytes.writeFile(path)`。传入 `Uint8List.sublistView` 时只处理视图内的字节。`compressString` 使用 UTF-8，`decompressString` 默认拒绝无效文本，可用 `strict:false` 替换错误字符。旧项目仍可使用 `Encode.gzipHex` 与 `Encode.gunzipHex`。

| 格式 | 编码 | 解码 | 用途 |
|---|---|---|---|
| `ZlibFormat.zlib` | `Zlib.compress(data)` | `Zlib.decompress(data)` | 默认封装，带 Adler-32 |
| `ZlibFormat.gzip` | `Zlib.gzip(data)` | `Zlib.gunzip(data)` | `.gz` 文件，支持连续多个 gzip 成员 |
| `ZlibFormat.raw` | `Zlib.deflate(data)` | `Zlib.inflate(data)` | 裸 DEFLATE，校验由外层协议负责 |
| `ZlibFormat.auto` | 仅解码 | `Zlib.decompress(data, format:ZlibFormat.auto)` | 自动识别 zlib 和 gzip，裸流需显式指定 |

`compress`、`decompress` 和字符串接口均可用 `format:` 选择封装。解压会检查流结束标志和封装自带的校验信息。数据截断、非法尾随字节、字典不匹配、超限或参数错误会抛出 `ZlibError`。

## 分块压缩和解压

```candle
import typed_data;
import zlib;

int main() {
    ZlibEncoder encoder = ZlibEncoder(format:ZlibFormat.gzip, level:6);
    ZlibDecoder decoder = ZlibDecoder(format:ZlibFormat.auto);
    BytesBuilder output = BytesBuilder();
    output.add(decoder.add(encoder.add(Uint8List.fromUtf8("Hello, "))));
    output.add(decoder.add(encoder.flush()));
    Uint8List last = encoder.finish(input:Uint8List.fromUtf8("Candle!"));
    output.add(decoder.finish(input:last));
    print(output.takeBytes().toUtf8());
    return 0;
}
```

- `add(chunk)` 可返回空结果。每次返回的字节都要按顺序消费，可以直接写给下游。示例为方便打印才合并到 `BytesBuilder`。
- `encoder.flush()` 使当前输入可以立即解码，并保留压缩历史。频繁调用会增加输出大小。
- `finish()` 或 `finish(input:last)` 发出或验证尾部并释放状态。解码器必须完成这一步，之前收到的数据可能尚未通过最终校验。
- `close()` 提前放弃流，不生成或验证尾部，可重复调用。`isClosed()` 在结束、出错或关闭后返回真。
- 一个流对应一个有序字节序列。独立数据块可通过 `parallel` 并发处理，每个任务使用自己的编码器或解码器。

## 参数与限制

| 参数 | 默认值 | 说明 |
|---|---|---|
| `level` | `-1` | 使用引擎默认值。`0` 仅存储，`1` 偏重速度，`9` 偏重压缩率 |
| `strategy` | `ZlibStrategy.normal` | 二进制压缩可选 `filtered`、`huffmanOnly`、`rle`、`fixed` |
| `dictionary` | `null` | zlib 和裸流支持非空的 `Uint8List` 预置字典。两端应使用相同字节。gzip 不接受字典 |
| `maxOutputBytes` | `67108864` | 解压默认最多 64 MiB。分块和多个 gzip 成员累计计数。设为 0 时只接受解压后为空的输入 |

单次调用返回的 `Uint8List` 最多 512 MiB。原生程序和解释器处理更大的数据流时，请按需设置总上限，并分批传入和消费数据。

## WebAssembly

在浏览器和独立 Wasm 中，`Zlib.crc32` 和 `Zlib.adler32` 直接扫描 `Uint8List` 的可见字节范围，支持增量校验。传入子视图无需复制整段输入，也不会把每个字节扩大为普通整数。见[偏移视图与增量校验测试](tests/checksum_views.candle)。

使用 `--target web` 时自动选择 [Web 入口](zlib.web.candle)。[纯 Candle DEFLATE](web_deflate.candle) 能解码 stored、固定与动态 Huffman 块。编码时使用有限窗口的 LZ77 匹配和固定 Huffman 码，遇到不可压缩的数据可输出 stored 块。支持 zlib 字典、[多成员 gzip](gzip.candle)、CRC-32 与 Adler-32。相同输入在不同后端生成的字节及压缩率可能不同。

[Web 分块接口](web_streams.candle) 在编码时缓存至 `flush` 或 `finish`，解码时保留压缩历史，在识别到完整同步标志或调用 `finish` 时解出数据并仅返回新增部分。完整性和尾部校验在 `finish` 完成。频繁刷新会增加解码时间，浏览器处理大文件时还要考虑压缩历史、完整输出和临时列表的内存开销。

## 增量和并行校验

```candle
Uint8List a = Uint8List.fromUtf8("1234");
Uint8List b = Uint8List.fromUtf8("56789");
int first = Zlib.crc32(a);
int continued = Zlib.crc32(b, initial:first);
int combined = Zlib.crc32Combine(first, Zlib.crc32(b), b.length);
print(continued == combined); // true
```

`crc32` 的初始值为 0，`adler32` 为 1。`crc32Combine` 和 `adler32Combine` 的第三个参数均为右段的字节数。独立计算后须按原始顺序合并。

## 源码与验证

[公开接口](zlib.candle)、[流对象](streams.candle)、[类型和参数](types.candle) 与 [FFI 声明](native.candle) 分开维护。解释器和原生后端共用 [Rust 编解码器](../../crates/candle-zlib/src/codec.rs) 和 [校验实现](../../crates/candle-zlib/src/checksum.rs)，底层用 `zlib-rs`，无需另装 DLL。

在 SDK 根目录运行 [基础示例](examples/basic.candle)、[分块示例](examples/stream.candle) 或双后端互操作测试。

```powershell
bin/candle.exe run lib/zlib/examples/basic.candle --backend interpreter
bin/candle.exe run lib/zlib/tests/portable.candle
bin/candle.exe build lib/zlib/tests/portable.candle --target web -o build/zlib-web
bin/candle.exe build lib/zlib/examples/stream.candle --release -o build/zlib_stream.exe
build/zlib_stream.exe
python scripts/test-zlib.py
python scripts/test-data-formats.py
```
