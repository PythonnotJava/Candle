# Candle ZIP

通过 `import zip;` 创建、编辑和读取经典 ZIP 与 ZIP64。归档结构由 Candle 处理，原始 DEFLATE 和 CRC-32 校验由 [zlib 标准库](../zlib/README.md) 提供。原生程序、解释器和 WebAssembly 均支持内存中的读写操作。

## 创建和编辑

```candle
import zip;

int main() {
    ZipWriter writer = Zip.create();
    writer.comment = "Candle";
    writer.addDirectory("docs");
    writer.addText("docs/hello.txt", "你好，烛光！", level: 6);
    writer.addBytes("data.bin", [0, 1, 255], compress: false);
    ZipArchive source = Zip.openBytes(writer.build());

    ZipWriter edit = Zip.edit(source, verify: true);
    edit.replaceText("docs/hello.txt", "Hello, Candle!");
    edit.rename("data.bin", "sample.bin");
    ZipArchive updated = Zip.openPacked(edit.buildPacked(forceZip64: true));
    print(updated.text("docs/hello.txt"));
    return 0;
}
```

| 接口 | 用法 |
|---|---|
| `Zip.create()`、`ZipWriter()` | 创建空写入器。新增条目默认使用 1980 年 1 月 1 日的 DOS 时间，便于重现结果 |
| `Zip.edit(archive, verify: false)`、`ZipWriter.fromArchive(archive, verify: false)` | 复制已有归档，校验本地头和范围。启用 `verify` 会额外解压并校验每项 CRC。源归档随后可关闭 |
| `addText(name, text)`、`addBytes(name, bytes)`、`addPacked(name, view)` | 分别添加 UTF-8 文本、`List<int>`、`Uint8List` 可见字节。默认使用方法 8，`level` 接受 -1 或 0 到 9，`compress: false` 使用方法 0 |
| `addFile(name, path)`、`addDirectory(name)` | 从本地文件添加成员，或添加显式目录标记。目录会补齐尾部斜线 |
| `replaceText`、`replaceBytes`、`replacePacked` | 参数同对应的添加方法。只替换已有文件，保留目录顺序和条目注释 |
| `rename(name, newName)`、`remove(name)` | 单个文件可直接改名。`remove` 返回是否实际删除。删除目录标记不会删除子项 |
| `comment`、`setComment(name, text)` | 修改归档或指定成员的注释，最多 65,535 个 UTF-8 字节 |
| `len()`、`has(name)`、`names()` | 查看条目数量、检查名称、获取按写入顺序排列的名称副本 |
| `build()`、`buildPacked()` | 返回新的 `List<int>` 或 `Uint8List`，可多次调用。浏览器可将 `buildPacked()` 交给 `WebFiles.download` |
| `save(path, overwrite: false)` | 写入本地文件。默认拒绝覆盖已有路径 |

三种输出接口都接受 `forceZip64: true`。当条目数达到 65,535 或大小、偏移达到经典格式的保留值时，自动启用 ZIP64。每次输出均重新计算头部和目录偏移。未替换成员的压缩字节按原样复制，保留原始时间和文件属性。名称、注释统一写成 UTF-8，使用完整本地头，移除旧的 ZIP64、Unicode 名称及注释扩展。自解压前缀、原数据描述符和目录数字签名不随编辑结果输出。

写入器把反斜线转成正斜线，拒绝重复名称、绝对路径、冒号、NUL、空段、`.` 和 `..` 段。已有归档包含这些名称、加密项或不支持的压缩方式时，`Zip.edit` 抛出 `ZipError`。编辑是内存快照，ZIP64 也受可用内存和单块字节视图容量限制。

## 读取

```candle
import zip;

int main() {
    ZipArchive archive = Zip.openFile("bundle.zip");
    print(archive.len().toString() + " entries, " + archive.comment);

    ZipEntry entry = archive.entry("docs/hello.txt");
    if (entry != null) {
        print(entry.compression() + " " + entry.uncompressedSize.toString() + " bytes");
        print(archive.text(entry.name));
    }

    List<int> raw = archive.read("data/repeat.txt");
    print(raw.length.toString());
    return 0;
}
```

完整示例见[写入及修改测试](tests/writer.candle)和[读取回归测试](tests/regression.candle)。测试归档由[生成脚本](tests/make_fixtures.py)产生。

## 门面 API

| 接口 | 说明 |
|---|---|
| `Zip.openFile(path, maxEntries: ..., maxOutput: ...)` | 读取本地文件并解析；文件缺失、是目录或无法读取时抛出 `ZipError` |
| `Zip.open(path, ...)`、`Zip.parseFile(path, ...)` | `openFile` 的别名 |
| `Zip.openBytes(bytes, ...)`、`Zip.parseBytes(bytes, ...)`、`Zip.parse(bytes, ...)` | 解析 `List<int>`，每项必须是 0 到 255 |
| `Zip.openPacked(view, ...)` | 读取 `Uint8List` 的可见字节区间 |
| `Zip.tryOpenFile(path, ...)`、`Zip.tryOpenBytes(bytes, ...)` | 不抛异常，返回 `ZipOpenResult`：`valid()`、`archive`、`error` |
| `Zip.crc32(bytes)` | 计算 IEEE 802.3 / ZIP CRC-32，结果为 0 到 4294967295 |
| `Zip.inflate(compressed, maxOutput: ...)` | 解压不带 gzip/ZIP 头的原始 DEFLATE（RFC 1951）字节 |
| `Zip.version()` | 返回本包版本 `0.1.0` |

`maxEntries` 默认 1,000,000（允许 1 到 100,000,000），限制中央目录条目数；`maxOutput` 默认 256 MiB（允许 1 到 1 GiB），限制单个条目解压后的最大字节数。单块 `Uint8List` 容量另有 512 MiB 上限。超限会抛出 `ZipError`。打开归档时只解析目录，内容在 `read`/`readEntry`/`text` 时按需解压。

`ZipError` 有可直接读取的 `message` 和 `offset`（归档内字节偏移；无法定位时为 -1），`toString()` 返回说明。`ZipOpenResult` 成功时 `archive != null`、`error == null`，失败时相反。

## 归档模型

`ZipArchive` 保存归档字节副本和中央目录信息：

| 字段/方法 | 说明 |
|---|---|
| `entries` | `List<ZipEntry>`，保持中央目录顺序 |
| `comment` | 归档注释；合法 UTF-8 按 UTF-8 解码，否则按 CP437 |
| `zip64` | 是否使用 ZIP64 EOCD 记录 |
| `centralDirectoryOffset`、`centralDirectorySize` | 校正后的中央目录偏移和大小 |
| `prefixOffset` | 自解压 stub/前置拼接数据被跳过的字节数，普通归档为 0 |
| `len()`、`size()`、`count()`、`isEmpty()` | 条目数量与空判断 |
| `entry(name)`、`find(name)`、`has(name)` | 按规范化后的名称查找第一个匹配条目，未找到返回 `null`/`false` |
| `names()` | 所有名称的列表副本 |
| `totalCompressedSize()`、`totalUncompressedSize()` | 各条目压缩/解压大小之和（解压大小来自中央目录声明） |
| `read(name)`、`bytes(name)`、`extract(name)` | 查找、解压、校验并返回字节副本；失败抛 `ZipError` |
| `readPacked(name)`、`readPackedEntry(entry)` | 直接返回校验后的 [Uint8List](../typed_data/README.md)，无需将输出展开为普通列表 |
| `readEntry(entry)`、`extractEntry(entry)` | 直接读取指定 `ZipEntry`，校验实际长度与 CRC-32 |
| `compressedEntry(entry)`、`localExtra(entry)` | 复制原始压缩字节或本地扩展字段，校验头部和边界，不解压或复算内容 CRC |
| `text(name, strict: false)`、`readText(name, strict: false)`、`textEntry(entry, strict: false)` | 解码为 UTF-8 文本；`strict: true` 时非法 UTF-8 报错，否则用 U+FFFD 替换 |
| `extractAll(includeDirectories: false)` | 返回 `Map<String, List<int>>`；默认跳过目录，同名条目后者覆盖前者 |
| `close()` | 释放归档字节和条目列表 |

`extractAll` 只在内存中返回字节，不写文件系统，因此不会自动造成路径穿越。若调用方要把条目名当作路径落盘，应自行拒绝绝对路径、`..` 段、驱动器前缀以及指向目录外的符号链接；库保留原始名称和 Unix 模式供检查。

### 条目元数据

`ZipEntry` 的字段来自中央目录：

| 字段 | 说明 |
|---|---|
| `name`、`rawName`、`comment` | 解码并把反斜杠规范为 `/` 后的条目名、规范化前名称与注释 |
| `extra` | 原始 Extra 字段字节 |
| `versionMadeBy`、`versionNeeded` | 创建软件版本与所需规范版本 |
| `flags` | 通用目的位标志 |
| `compressionMethod` | 0 = stored，8 = deflate，其他为未知方法 |
| `modifiedTime`、`modifiedDate` | MS-DOS 日期/时间原始字段 |
| `crc32`、`compressedSize`、`uncompressedSize` | CRC 与大小（ZIP64 扩展值已解析） |
| `diskNumberStart`、`internalAttributes`、`externalAttributes` | 磁盘号与属性 |
| `localHeaderOffset` | 校正后的本地文件头偏移 |
| `zip64` | 是否从 ZIP64 Extra 读到扩展大小或偏移 |
| `modifiedUnix`、`accessedUnix`、`createdUnix` | Extended Timestamp Extra 的 Unix 秒，缺失为 -1 |

| `ZipEntry` 方法 | 说明 |
|---|---|
| `isDirectory()`、`isFile()`、`isSymlink()` | 按名称、DOS 目录位和 Unix `st_mode` 判断 |
| `isEncrypted()`、`isStrongEncrypted()` | 加密标志；本库不解密 |
| `isUTF8()`、`usesDataDescriptor()` | 语言编码标志、数据描述符标志 |
| `compression()`、`size()` | 压缩方法名称；解压后大小（`uncompressedSize`） |
| `unixMode()` | 外部属性高 16 位的模式位 |
| `year()`、`month()`、`day()`、`hour()`、`minute()`、`second()`、`modifiedText()` | 解码 MS-DOS 修改时间；秒为两秒分辨率 |

## 支持范围

- **目录结构**：经典 EOCD、ZIP64 EOCD 记录/定位器、ZIP64 Extra 中的解压大小/压缩大小/本地头偏移/磁盘号、中央目录条目注释、中央目录数字签名跳过、自解压 stub/前置拼接数据的偏移校正。
- **压缩方法**：stored（0）和 raw deflate（8）。DEFLATE 支持 stored、固定 Huffman、动态 Huffman 三种块类型，以及重叠的 LZ77 距离复制；解压后校验实际长度与 CRC-32。
- **目录一致性**。读取时核对本地文件名的原始字节、压缩方式和关键标志。未使用数据描述符时也会核对本地 CRC 与长度。压缩数据不得与中央目录重叠。
- **数据描述符**：通用目的位 3 的条目使用中央目录中的 CRC/大小，本地头中的零值不影响读取；本地文件名和 Extra 长度仍按实际头解析数据起点。
- **名称与注释**：通用目的位 11 的 UTF-8 名称/条目注释、无标志时的 CP437、Info-ZIP Unicode Path Extra（0x7075，校验原名称 CRC）。为兼容 Windows 工具写出的非标准归档，`name` 把 `\` 规范为 `/`，`rawName` 保留规范化前的解码名称。归档注释在合法 UTF-8 时按 UTF-8，否则按 CP437。
- **时间戳**：MS-DOS 日期时间；Info-ZIP Extended Timestamp Extra（0x5455）的修改/访问/创建 Unix 秒。
- **Unix 元数据**：外部属性中的普通文件、目录、符号链接模式。符号链接内容按普通条目字节返回，不自动跟随。
- **流式/大文件**：支持 ZIP64 的 64 位大小与偏移（受 Candle `int` 的有符号 64 位范围限制），但整个归档会读入内存；不提供流式随机访问或分卷读取。

### 不支持与限制

- 不自动把归档解压到文件系统。读取和编辑均在内存中完成。
- 不支持加密（ZipCrypto、AES 等强加密）、Deflate64、bzip2、LZMA、Zstandard 等非 0/8 方法；这些条目仍可列出元数据，读取会抛出 `ZipError`。
- 不支持多磁盘/分卷归档（EOCD/ZIP64 的磁盘号必须为 0，条目数一致）。
- 不解码 NTFS Extra 的 100ns 时间戳、Unix Extra 的 atime/ctime，也不解释注释中的扩展属性。
- CRC 在读取内容时校验；打开归档只验证中央目录结构和边界，不提前解压所有条目。
- `maxOutput` 同时限制 stored 复制和 deflate 解压输出。`maxEntries` 只限制中央目录数量，不限制单个归档的总解压量；处理不可信归档时请按需读取并设置较小的 `maxOutput`。

## 源码与验证

```text
lib/zip/
├── README.md
├── zip.candle          # Zip / ZipOpenResult 门面与导出
├── zip_types.candle    # ZipError / ZipEntry
├── zip_bits.candle     # 位读取与 Huffman 码表工具
├── zip_crc.candle      # CRC-32 列表接口
├── zip_inflate.candle  # 原始 DEFLATE 适配与错误转换
├── zip_archive.candle  # EOCD、ZIP64、中央目录、Extra 与条目读取
├── zip_writer.candle   # 新建、编辑、压缩与 ZIP64 输出
└── tests/
    ├── writer.candle       # 跨后端写入、修改和回读
    ├── regression.candle   # 读取与错误诊断
    ├── make_fixtures.py    # 可复现的 ZIP / DEFLATE 夹具生成脚本
    └── fixtures/           # basic / ZIP64 / CP437 / descriptor / prefix 等
```

从仓库根目录运行：

```powershell
bin/candle.exe run lib/zip/tests/writer.candle
bin/candle.exe run lib/zip/tests/regression.candle --backend interpreter
bin/candle.exe build lib/zip/tests/writer.candle --target web -o build/zip-web
```

回归测试覆盖：stored 与 deflate 文本/二进制、长重复数据和空 deflate、目录/符号链接/Unix 模式、UTF-8 与 CP437 名称、Unicode Path Extra、Extended Timestamp、数据描述符、ZIP64 目录与条目扩展、自解压前缀、stored/fixed/dynamic 三种 DEFLATE 块、CRC 标准向量、加密/未知方法/CRC 错误、截断与坏签名、`maxEntries`/`maxOutput` 限制、内存解压与释放。夹具可用 `python lib/zip/tests/make_fixtures.py` 重新生成（仅依赖 Python 标准库）。
