# tar

`import tar;` 提供 V7 TAR、USTAR、PAX 与 TAR.GZ 读写。归档和扩展头由 Candle 实现，gzip 使用 [zlib](../zlib/README.md)，二进制接口使用 [typed_data](../typed_data/README.md) 的 `Uint8List`。原生、解释器和 WebAssembly 均可使用内存接口。

## 在内存中创建与读取

```candle
import tar;
import typed_data;

int main() {
    TarWriter writer = Tar.create();
    writer.addDirectory("docs");
    writer.addText("docs/说明.txt", "Candle");
    writer.addBytes("data.bin", [0, 127, 128, 255]);

    Uint8List compressed = writer.buildPacked(gzip: true, level: 6);
    TarArchive archive = Tar.openPacked(compressed);
    print(archive.text("docs/说明.txt"));
    for (TarEntry item in archive.entries) {
        print(item.name + " " + item.size.toString());
    }
    return 0;
}
```

`Tar.openPacked` 自动识别 gzip，支持带偏移的字节视图。浏览器可直接传入 Fetch 响应的字节，或把 `buildPacked` 的结果交给 `WebFiles.download`。普通 `List<int>` 用 `Tar.openBytes` 和 `writer.build()`，每项必须是 0 到 255 之间的整数。

## 本地文件

```candle
import tar;

int main() {
    TarWriter writer = Tar.create();
    writer.addFile("docs/readme.md", "README.md");
    writer.save("docs.tar.gz", gzip: true);
    TarArchive loaded = Tar.openFile("docs.tar.gz");
    print(loaded.names().joinWith(", "));
    return 0;
}
```

`addFile(归档内名称, 本地路径)` 读取一个文件。`addDirectory` 添加目录记录，不扫描磁盘。`save` 按 `gzip` 参数选择是否压缩，扩展名不影响输出格式。已有目标默认会被拒绝，允许覆盖时传入 `overwrite: true`。浏览器请使用内存接口。

## 读写约定

| 调用 | 行为 |
|---|---|
| `Tar.create(format: TarFormat.pax)` | 默认尽可能写 USTAR，遇到中文、长路径、分数时间戳或大 UID/GID 时添加 PAX 扩展记录 |
| `Tar.create(format: TarFormat.ustar)` | 文件名最多 100 字节，可按斜线分出最多 155 字节的前缀。无法表示的属性会抛出 `TarError` |
| `Tar.create(format: TarFormat.v7)` | 传统 100 字节名称，不存储用户名和组名 |
| `writer.addText`、`addBytes`、`addPacked` | 写入 UTF-8 文本、整数列表或打包字节。写入时复制调用方的字节内容 |
| `writer.addSymlink`、`addHardlink` | 符号链接目标相对所在目录，硬链接目标相对归档根目录。只记录元数据 |
| `writer.addEntry(item)` | 复制已有成员和支持的元数据，适合按 `archive.entries` 顺序筛选后重建。不会逐字节保留厂商私有扩展 |
| `writer.length()`、`writer.size()` | 逻辑条目数和未压缩归档总字节数，含填充和尾部两块零记录 |
| `archive.entries`、`names()`、`length()` | 保留归档顺序及重名成员。PAX、GNU 辅助头不单独列出 |
| `archive.entry(name)`、`has(name)` | 同名取最后一项。未找到时分别返回 null 和 false |
| `archive.readPacked(name)`、`read(name)`、`text(name)` | 提取独立字节副本或解码文本，未找到时抛出 `TarError`。文本默认要求 UTF-8，可传 `strict: false` 替换无效字符 |

`TarEntry` 提供 `name`、`kind`、`linkName`、`mode`、`metadata`、`size`、`headerOffset` 以及 `isFile()`、`isDirectory()`、`isSymlink()` 和 `isHardlink()`。在条目上直接调用 `readPacked()`、`read()` 或 `text()` 可单独读取重名成员。

写入时可传入十进制权限位 `mode` 和 `metadata: info`。默认普通文件 420（0644），目录 493（0755）。`TarMetadata` 可设置 `uid`、`gid`、`user`、`group` 与 Unix 秒数 `mtime`，默认时间为 0。`timestamp` 非空时优先，允许十进制字符串精确保留 PAX 分数时间，如 `"-3.125"`，读回的 `mtime` 向零取整。修改已读元数据的整数时间时先清空 `timestamp`。

## 校验与限制

- 全部操作在内存中完成。读写的 `maxOutputBytes` 默认 64 MiB，范围为 1 KiB 到 512 MiB，限制整个未压缩 TAR。读取时默认最多 100000 个逻辑成员（`maxEntries`），辅助头和它们的填充合计最多 4 MiB（`maxMetadataBytes`）。`openFile` 另有 128 MiB 的默认输入上限（`maxInputBytes`）。Web 端解压所需工作内存可能明显超过输出字节数。
- 解析校验头部校验和、数值和记录边界、两个结尾零块、尾部填充以及 gzip 的 CRC 和长度。普通 TAR 校验和仅覆盖头部。支持读 GNU 长名称、长链接、二进制数字及 PAX 全局和局部记录。不处理稀疏文件、设备、管道、分卷或非 UTF-8 文件名。
- 成员名使用正斜线，中间的 `.` 及多余分隔符会被规范化，目录保留尾部斜线。拒绝绝对路径、父目录穿越、反斜线、Windows 设备名和非法字符，路径最多 16384 个 UTF-8 字节。库不会跟随链接，也不会自动解包到文件系统。
- 归档格式与输入错误会抛出 `TarError`。可读取 `message` 和 `offset`，无指定位置时 `offset` 为 -1。

在 SDK 根目录执行 `candle run lib/tar/tests/regression.candle` 可运行[内存回归测试](tests/regression.candle)。
