# csv

纯 Candle 实现的 RFC 4180 CSV 读写库。标准库入口为 `import csv;`（也支持 `import csv.csv;`），不依赖任何
Rust 引擎或外部库。适合解析导出表格、日志、配置清单这类表格文本。

```candle
import csv.csv;

int main() {
    CsvTable table = Csv.parse("name,age\nalice,30\nbob,25\n");
    print(table.field(0, "name"));        // alice
    print(table.intAt(1, 1).toString());  // 25
    print(Csv.dump(table));               // Serialize the table
    return 0;
}
```

## 门面

| 方法 | 说明 |
|---|---|
| `Csv.parse(text)` | 默认选项解析（逗号、双引号、首行表头） |
| `Csv.parseWith(text, options)` | 按选项解析 |
| `Csv.tryParse(text)` | 不抛异常，返回 `CsvParseResult`（`valid()` / `table` / `error`） |
| `Csv.tryParseWith(text, options)` | 同上，带选项 |
| `Csv.parseFile(path)` / `parseFileWith` | 读文件并解析 |
| `Csv.dump(table)` / `dumpWith(table, options)` | 写成 CSV 文本 |
| `Csv.writeFile(path, table)` / `writeFileWith` | 写成文件（覆盖） |
| `Csv.parseLine(line)` | 单行 → `List<String>`（空行 → `[""]`） |
| `Csv.fromRecords(records, columns)` | `List<Map<String,String>>` → `CsvTable` |

## 选项 `CsvOptions`

| 字段 | 默认 | 说明 |
|---|---|---|
| `delimiter` | `,` | 字段分隔符（`;` / Tab 等都可以） |
| `quote` | `"` | 引号字符 |
| `hasHeader` | `true` | 首行是不是表头 |
| `trimSpaces` | `false` | 裁掉**未加引号**字段的首尾空白 |
| `skipEmptyLines` | `true` | 跳过完全空白的行 |
| `comment` | `""` | 注释前缀（`""` = 不识别） |
| `crlf` | `false` | 输出用 `\r\n` 而不是 `\n` |
| `quoteAll` | `false` | 输出时所有字段都加引号 |

快捷构造：`CsvOptions.standard()`、`CsvOptions.noHeader()`、`CsvOptions.tsv()`、
`CsvOptions.semicolon()`、`CsvOptions.withDelimiter(c)`。
链式开关：`.withComment("#")`、`.trimmed()`、`.quoted()`、`.keepEmptyLines()`、
`.headerless()`、`.lineEnding("\r\n")`。

## 表 `CsvTable`

| 成员 | 说明 |
|---|---|
| `header` / `rows` | 列名列表 / 数据行（`List<List<String>>`） |
| `headerless` | 是不是无表头的表 |
| `rowCount()` / `columnCount()` / `isEmpty()` | 尺寸 |
| `cell(row, col)` | 按位置取格子（越界返回 `""`） |
| `field(row, name)` | 按列名取格子 |
| `columnIndex(name)` | 列名 → 下标（找不到 -1） |
| `rowAt(row)` / `column(name)` / `columnAt(col)` | 整行 / 整列（返回副本） |
| `headerNames()` | 列名副本 |
| `record(row)` / `records()` | 行 → `Map<String,String>` |
| `setCell(row, col, v)` / `setField(row, name, v)` | 改格子（越界自动补） |
| `addRow(values)` / `addRecord(map)` | 追加行 |
| `addColumn(name, values)` | 按表头位置插入一列。短行补空值，原有的超宽单元格右移，多余的输入值会扩展行数 |
| `intAt` / `doubleAt` / `boolAt` | 类型化读取 |
| `preview(maxRows)` | 调试文本（超出的行显示 `... (N rows)`） |

## 类型转换 `CsvConv`

`toInt(text)`（失败 0）、`toDouble(text)`（支持小数与 `e` 指数，失败 0.0）、
`toBool(text)`（`true/1/yes/on/y/t` 不区分大小写）、`fromDouble(value)`。
全部宽松、不抛异常。

## 支持的 CSV 子集

| 特性 | 支持 |
|---|---|
| 引号包裹字段 | ✅ 含字段内的分隔符、换行、引号 |
| `""` 转义引号 | ✅ |
| 字段内换行 | ✅ 引号内的 `\n` 保留 |
| 行尾 | ✅ `\n`、`\r\n`、`\r` 三种都认 |
| UTF-8 BOM | ✅ 自动剥离 |
| 注释行 / 空行 | ✅ 可选 |
| 自定义分隔符 | ✅ `;` / Tab / `\|` 等 |
| 无表头 | ✅ 列名自动生成 `0`、`1`、`2`… |
| 参差不齐的行 | ✅ 短的补 `""`，长的保留 |

**不支持**：流式分块解析（一次读全文）、多字符分隔符、`\` 转义字符、
写入时的自动折行。

## 写入规则

`Csv.dump` 默认 `\n` 行尾（`options.crlf` 时 `\r\n`）：

- 字段含分隔符 / 引号 / 换行 / **首尾空白** → 加引号
- 引号字符写两遍（`"` → `""`）
- `quoteAll` 时所有字段都加引号
- 空表（没有 header 也没有行）输出空串
- 无表头的表不写 header 行

## 文件

```text
lib/csv/
├── README.md
├── csv.candle      # 门面 Csv / CsvParseResult + export
├── types.candle    # CsvError / CsvOptions / CsvTable / CsvConv
├── reader.candle   # 解析器（CsvReader）
└── writer.candle   # 写入器（CsvWriter）
```

`csv.reader` / `csv.writer` 是实现细节，导入方只需要 `import csv.csv;`。

## 设计要点

- **逐字符视图**：Candle 的 `s[i]` 是 O(i)，逐字符扫长文本会变成 O(n²)。
  `CsvReader` 先把文本转成 `List<char>`（O(1) 索引）再扫，50KB 文本的
  逐字符扫描从 687ms 降到 112ms。
- **未加引号的字段直接 `substring` 切**（一次分配），只有带引号的字段才
  逐字符拼 —— 绝大多数字段走快路径。
- **状态机而非正则**：引号、`""`、换行、分隔符四种状态，RFC 4180 的
  边界（引号里换行、闭合后跟分隔符）都能处理。
- **容错**：引号闭合后、分隔符之前的杂字符跳过；未闭合引号抛 `CsvError`
  并带行号。
- 单列空值、第一列以注释前缀开头或以 BOM 开头时，写入器会自动加引号，避免重新读取时丢失内容。
- `trimSpaces` 只清理未加引号字段的首尾空白。`CsvConv.toInt` 和 `toDouble` 使用完整数值转换，不能解析的内容返回零。
