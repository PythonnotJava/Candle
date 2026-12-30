# Candle TOML

`import toml;`（也可写 `import toml.toml;`）提供纯 Candle 的 TOML 1.0.0 读写库。它把配置解析成可直接查询、修改的有序表树，并能重新写出合法 TOML；解释器与原生后端共用同一份实现，不需要额外的 Rust crate、FFI 或运行时注册。

```candle
import toml;

int main() {
    TomlDocument doc = Toml.parse("title = \"Candle\"\n[server]\nport = 8080\ntags = [\"fast\", \"safe\"]\n");
    print(doc.getString("title"));       // Candle
    print(doc.getInt("server.port"));    // 8080
    print(doc.getString("server.tags[1]")); // safe

    doc.setInt("server.port", 9090);
    print(doc.toToml());
    return 0;
}
```

完整可运行示例见[演示](../../examples/toml_demo.candle)，接口与错误路径回归见[回归测试](../../examples/toml_regression.candle)。

## 门面 API

| 接口 | 说明 |
|---|---|
| `Toml.parse(text, maxDepth: 256, maxBytes: 67108864)` | 严格解析已解码的 `String`，失败抛出 `TomlParseError` |
| `Toml.decode(text, ...)` | `parse` 的别名 |
| `Toml.tryParse(text, ...)` | 返回 `TomlParseResult`：`valid()`、`document`、`error` |
| `Toml.parseBytes(bytes, ...)` | 解析 `List<int>` 的 UTF-8 字节，拒绝非法 UTF-8 与 UTF-8 BOM |
| `Toml.tryParseBytes(bytes, ...)` | 字节版的不抛异常入口 |
| `Toml.parseFile(path, ...)`、`Toml.load(path, ...)` | 读取 UTF-8 文件并解析；文件缺失或为目录抛 `TomlError` |
| `Toml.stringify(doc)`、`Toml.encode(doc)`、`Toml.dump(doc)`、`doc.toToml()` | 编码整份文档 |
| `Toml.stringifyValue(value)`、`value.stringify()` | 把独立值写成字面量；数组/表用单行内联形式 |
| `Toml.save(doc, path)`、`Toml.writeFile(doc, path)` | 写 UTF-8 文件，文件写入失败返回 `false`；结构非法抛 `TomlError` |
| `Toml.table()`、`Toml.inlineTable()`、`Toml.array()` | 创建可编辑的空表/内联表/数组 |
| `Toml.string(v)`、`integer(v)`、`floating(v)`、`boolean(v)`、`dateTime(v)` | 创建标量值 |
| `Toml.isDateTime(text)` | 严格检查日期、时间或日期时间文本 |

`maxDepth` 限制表头路径、点号键产生的父表、数组和内联表的合计嵌套层数（1 到 4096），`maxBytes` 限制输入 UTF-8 字节数（1 到 1 GiB）。解析失败抛出的 `TomlParseError` 有 `message`、`line`、`column`、`offset`：行列从 1 开始，偏移按 Unicode 标量从 0 开始。`TomlError` 是基础错误类，提供 `message` 与 `toString()`。

## 值模型

所有值都是 `TomlValue`，根和子表都是表值。类型名由 `TomlKind` 提供，`value.kind()` 返回以下字符串：

| `TomlKind` 常量 | `kind()` | 含义 |
|---|---|---|
| `String` | `string` | 已解码的字符串 |
| `Integer` | `integer` | 64 位有符号整数 |
| `Float` | `float` | IEEE 754 双精度浮点数 |
| `Bool` / `Boolean` | `bool` | 布尔值 |
| `DateTime` / `OffsetDateTime` | `datetime` | 带偏移日期时间 |
| `LocalDateTime` | `datetime-local` | 本地日期时间 |
| `LocalDate` | `date-local` | 本地日期 |
| `LocalTime` | `time-local` | 本地时间 |
| `Array` | `array` | 数组 |
| `Table` | `table` | 表 |

`TomlDocument.root` 是根表，`doc.kind()` 始终为 `table`。文档还提供 `len()`、`size()`、`keys()`、`has(path)`、`get(path)`、`getPath(List<String>)` 与 `getString/getInt/getDouble/getBool(path, fallback: ...)`。

### 读取

| `TomlValue` 方法 | 行为 |
|---|---|
| `kind()` | 返回上表的类型名 |
| `isString/isStr`、`isInteger/isInt`、`isFloat`、`isBool`、`isNumber`、`isDateTime`、`isArray`、`isTable` | 类型判断 |
| `asString/asStr`、`asInt`、`asDouble`、`asBool` | 宽松转换；类型不匹配时返回空串/0/false，不抛异常 |
| `asDateTime()` | 返回 `TomlDateTime`；不是日期时间时为 `null` |
| `len()`、`count()`、`size()`、`isEmpty()`、`empty()` | 数组长度或表键数；其他类型为 0 |
| `at(index)` | 数组下标访问，越界或不是数组返回 `null` |
| `items()` | 数组元素列表的副本 |
| `get(keyOrPath)`、`path(keyOrPath)` | 先查同名直接键，再按点号/方括号路径查找 |
| `getPath(List<String>)`、`child(key)` | 不解释路径语法的逐段/直接访问 |
| `has(key)`、`containsKey(key)` | 表是否直接包含键 |
| `keys()`、`values()` | 表的键/值副本，按插入顺序 |
| `getString/getInt/getDouble/getBool(path, fallback: ...)` | 路径快捷读取；缺失时用回退值 |

路径示例：`doc.get("server.host")`、`doc.get("items[0].name")`、`doc.get("matrix[1][0]")`。如果表本身有名为 `server.host` 的完整键，`get("server.host")` 优先返回该直接键；需要明确按路径读取时用 `getPath(["server", "host"])`，需要取带点的键时用 `child("server.host")`。

宽松转换规则：`asString` 把整数/浮点/布尔转成文本，日期时间返回原拼写，容器返回空串；`asInt` 对浮点截断、对字符串按十进制解析；`asDouble` 支持数字/布尔/字符串；`asBool` 对数字看是否非零、字符串看是否非空。

### 日期时间

`asDateTime()` 返回结构化 `TomlDateTime`：`kind`、原始 `text`、`year/month/day`、`hour/minute/second`、小数秒数字串 `fraction`、`offsetMinutes`、`offsetText`，以及 `hasDate/hasTime/hasOffset`。小数秒按文本保留全部精度，不经过浮点转换；例如 `fraction == "123456789"`。`offsetMinutes` 东八区为 `480`，`Z` 为 `0`。

### 修改

| 方法 | 说明 |
|---|---|
| `doc.set(path, value)`、`root.put(key, value)` | 设置值；`doc.set` 对不存在的点号路径自动创建中间表，`put` 是 `TomlValue.set` 的别名 |
| `doc.setString/setInt/setDouble/setBool/setDateTime(path, value)` | 按路径设置标量 |
| `doc.setDirect(key, value)`、`root.set(key, value)` | 直接设置可能含点号的键，不解释路径 |
| `value.set/put(key, value)`、`setString/setInt/setDouble/setBool/setDateTime` | 修改表；覆盖已有键保留原顺序 |
| `value.setArray(key)`、`setTable(key)`、`setInlineTable(key)` | 创建并插入子容器，返回新容器 |
| `value.add(item)`、`addString/addInt/addDouble/addBool/addArray/addTable/addInlineTable` | 向数组追加；可链式调用 |
| `value.remove(key)` | 删除直接键并返回旧值 |

`doc.set` 的路径同时支持点号和方括号：`doc.setString("items[0].name", "first")` 会在缺失时创建 `items` 数组及其第 0 个表，`doc.setInt("matrix[0][1]", 2)` 会创建嵌套数组。数组下标只能覆盖已有位置或在当前末尾追加，留下空洞会抛出 `TomlError`。路径赋值失败时文档保持原状，不会留下中间表或新数组元素；键本身含有点号或方括号时请使用 `doc.setDirect(key, value)`。

### 构造示例

```candle
TomlDocument doc = TomlDocument();
doc.setString("title", "built by Candle");
doc.setInt("server.port", 8080);

TomlValue tags = TomlValue.array().addString("fast").add(TomlValue.ofString("safe"));
doc.set("server.tags", tags);

TomlValue plugins = TomlValue.array();
TomlValue first = plugins.addTable();
first.setString("name", "parser").setInt("priority", 1);
doc.set("plugins", plugins);

print(doc.toToml());
```

非空且元素全为普通表的数组会写成 `[[plugins]]` 表数组；内联表（`TomlValue.inlineTable()`）以及位于普通数组里的表会写成 `{ ... }`。`TomlDocument.fromValue(root)` 可用已有表作为根创建文档。

## TOML 1.0 覆盖范围

- **键**：bare key、基本/字面量引号键、点号键与点号两侧空白；键保留原始 Unicode 与空键。表头、内联表和 dotted key 共用同一套重复/冲突检查。
- **表结构**：按出现顺序检查重复键；表头路径的隐式父表之后可显式定义；dotted key 建立的表不能再用表头重定义；内联表完整定义且不可从外部扩展；支持嵌套表数组，向静态数组追加表会报错，表数组元素之后的子表/子表数组归属于最近一个元素。
- **字符串**：单行/多行基本字符串、单行/多行字面量字符串；`\b \t \n \f \r \" \\ \uXXXX \UXXXXXXXX`；多行开头换行裁剪、CRLF 规范化、行尾反斜杠续行、多行引号规则。拒绝非法转义、代理区、超范围码点、裸控制字符与非法换行。
- **数字**：十进制（可带正负号）、`0x`/`0o`/`0b`、下划线规则、64 位范围检查；浮点小数/指数/下划线、`inf`/`nan`（可带符号）、负零。前导零、非法下划线、越界和错误大小写会被拒绝。
- **日期时间**：偏移日期时间、本地日期时间、本地日期、本地时间；`T`/`t`/单个空格分隔，`Z`/`z` 或 `+/-HH:MM` 偏移，任意长度小数秒，公历闰年与字段范围校验。
- **数组与内联表**：数组允许混合类型、换行、注释和尾逗号；内联表按 TOML 1.0 只允许空格/制表符分隔，不允许尾逗号和注释，但值内部（如多行字符串、数组）的换行合法。
- **空白与注释**：空格、制表符、LF/CRLF、行尾注释、文件末尾无换行；单独 CR 与控制字符按规则拒绝。输入必须是合法 UTF-8；`parseBytes`/`parseFile` 不自动去除 BOM，TOML 1.0 的 UTF-8 BOM 会被拒绝。

不实现 TOML 1.1 的扩展语法（例如可选秒、`\e`、`\xHH`、跨行内联表）。本库是数据模型与编解码器，不提供日期算术、注释保留或原始排版恢复。

## 写出规则

`Toml.stringify` 输出规范、可再次解析的 TOML：同层标量先于子表，子表用 `[a.b]` 表头，表数组用 `[[a.b]]`，内联表和数组用单行形式；键按插入顺序，不能直接作 bare key 的键自动加双引号。字符串统一用双引号并转义必须转义的字符，浮点保留 `.0` 且把 `NaN` 规范为 `nan`，整数按其数值输出（不保留十六进制等原始拼写），日期时间保留原始文本。写出会丢弃注释、空行和原始引号/进制选择，但保持 TOML 值的类型与语义。空文档写出空串。

## 源码与验证

```text
lib/toml/
├── README.md
├── toml.candle          # Toml / TomlParseResult 门面与导出
├── toml_types.candle    # TomlKind / TomlValue / TomlDocument / TomlDateTime / 错误
├── toml_parser.candle   # TOML 1.0 词法、语法、表结构状态机
└── toml_writer.candle   # 规范 TOML 编码与转义
```

在仓库根目录运行（若 `candlec` 已由当前源码构建，可直接使用 `bin/candlec.exe`）：

```powershell
bin/candlec.exe run examples/toml_demo.candle
bin/candlec.exe run examples/toml_regression.candle
bin/candlec.exe run examples/toml_regression.candle --backend native
```

回归测试覆盖值类型、Unicode 与转义、多行字符串、日期时间、点号键、隐式/显式表、嵌套表数组、内联表不可扩展、往返写出、从零构造、修改、文件读写、非法 UTF-8、BOM、深度/字节限制以及大量应拒绝的语法和语义错误。

实现还使用 [toml-test](https://github.com/toml-lang/toml-test) 的 TOML 1.0.0 文件清单做过对照验证：208 个合法样例全部解析、写回后由独立解析器核对语义；509 个非法样例（包括 `parseBytes` 的编码错误样例）全部拒绝。该套件仅作为开发期验证工具，不是运行时依赖，也未复制进仓库。
