# yaml

纯 Candle 实现的 YAML 1.2（core schema 子集）读写库。标准库入口为 `import yaml;`（也支持 `import yaml.yaml;`），
不依赖任何 Rust 引擎或外部库。适合解析配置文件、`docker-compose.yml`、
`github-actions` 工作流这类结构化文本。

```candle
import yaml.yaml;

int main() {
    YValue doc = Yaml.parse("name: alice\nage: 30\n");
    print(doc.get("name").asStr());     // alice
    print(doc.path("server.port").asInt().toString());
    print(Yaml.dump(doc));              // Serialize the value
    return 0;
}
```

## 门面

| 方法 | 说明 |
|---|---|
| `Yaml.parse(text)` | 解析第一个文档，出错抛 `YamlError` |
| `Yaml.parseAll(text)` | 解析 `---` 分隔的所有文档 → `List<YValue>` |
| `Yaml.tryParse(text)` | 不抛异常，返回 `YamlParseResult`（`valid()` / `value` / `error`） |
| `Yaml.parseFile(path)` | 读文件并解析 |
| `Yaml.dump(value)` | 写成 YAML 文本（块风格） |
| `Yaml.writeFile(path, value)` | 写成文件（覆盖） |

## 值模型

`YValue` 有 7 个种类（`YKind.Null / Bool / Int / Float / Str / Seq / Map`）：

| 访问 | 说明 |
|---|---|
| `isNull() / isBool() / isInt() / isFloat() / isStr() / isSeq() / isMap()` | 判断种类 |
| `isNumber() / isScalar()` | 组合判断 |
| `asBool() / asInt() / asDouble() / asStr()` | 转型取值（跨类型按规则转换，不会抛） |
| `get(key)` | mapping 取值，没有就返回 null 值对象 |
| `has(key)` | 键是否存在 |
| `keys()` | 键列表（**书写顺序**） |
| `size()` | mapping 键数 / sequence 长度 |
| `put(key, value)` | 写一个键（覆盖时保留原位置） |
| `add(value)` | sequence 追加 |
| `path("a.b.0.c")` | 点号路径取值（数字段当 sequence 下标） |
| `dump()` | 紧凑调试文本（flow 风格） |
| `YValue.ofNull() / ofBool / ofInt / ofFloat / ofStr / ofSeq / ofMap` | 构造 |

## 支持的 YAML 子集

| 特性 | 支持 |
|---|---|
| 块 mapping / sequence（缩进嵌套） | ✅ `- ` 前缀、`key: value` |
| 标量 | null（`null` / `~`）、bool（`true` / `false`，大小写变体）、int（十进制、`0x`、`0o`、正负号）、float（含 `3.5e2`）、string |
| 引号 | 单引号（`''` 转义）、双引号（`\n \t \r \" \\ \0 \uXXXX`） |
| flow | `[a, b]`、`{k: v}`，可嵌套，可跨行 |
| 块标量 | `|`（literal）、`>`（folded），含 `-` / `+` chomping 和显式缩进 |
| 注释 / 空行 | `#` 注释（引号内的 `#` 不算）、空行随意 |
| 文档分隔 | `---` / `...`、`%YAML` 指令跳过 |
| 锚点 / 别名 | `&name` / `*name`（同文档内） |
| 键顺序 | 保留书写顺序（`order` 单独维护） |
| 多文档 | `Yaml.parseAll` |

**不支持**：tab 缩进、复杂键 `? key`、标签（`!!str`）、时间戳隐式类型（一律字符串）、
merge key `<<`、`%TAG` 指令的解析、多行 flow 的特殊折行规则。

## 写入规则

`Yaml.dump` 写块风格，按需加引号：

- 文本看起来像 null / bool / 数字，或者首字符是 `- ? : , [ ] { } # & * ! | > ' " % @ \``，
  或者含 `: # , [ ] { }` 或换行 / tab → 加双引号
- 多行字符串写成 `|` 块标量
- 浮点保证带小数点（`3` 写成 `3.0`，否则读回来会变 int）
- 空 mapping 写 `{}`、空 sequence 写 `[]`
- sequence 里的 mapping 用 `- key: v` 首行 + 后续键缩进两格

## 怎么读

```candle
YValue doc = Yaml.parse(Fs.readText("config.yml"));
String host = doc.path("server.host").asStr();
int port = doc.path("server.port").asInt();
List<YValue> users = doc.get("users").asSeq();
int i = 0;
when (i < users.length) {
    print(users[i].get("name").asStr());
    i = i + 1;
}
```

## 文件

```text
lib/yaml/
├── README.md
├── yaml.candle      # 门面 Yaml / YamlParseResult + export
├── types.candle     # YKind / YValue / YamlError
├── scalars.candle   # 标量识别、注释剥离、引号反转义、key 定位
├── parser.candle    # 块解析器（YamlParser）
├── flow.candle      # flow 集合解析（YamlFlow）
└── writer.candle    # 块风格输出（YamlWriter）
```

`yaml.parser` / `yaml.flow` / `yaml.writer` / `yaml.scalars` 都是实现细节；
导入方只需要 `import yaml.yaml;`。

## 设计要点

- **过程式**：解析是「行数组 + 游标」，没有中间 token 流。YAML 的块结构本来
  就是缩进驱动的，直接读行比先切 token 简单。
- **`order` 与 `fields` 分开**：只靠 `Map.keys` 不保证顺序，所以 mapping 单独存
  `List<String> order`。
- 解析器会拒绝重复键、错配的括号、未闭合引号和不合法的转义。程序调用 `put` 更新已有键时仍保留位置。
- 每份文档独立保存锚点。流式集合和缩进块都限制嵌套深度，空文档返回 YAML 空值。
- 多行字符串使用能保留原始换行的表示。必要时写入器改用双引号转义，避免丢失尾随换行或缩进。
- 整数在有符号 64 位范围内解析，超出范围的整数字面量保留为文本。`asInt()` 对非有限数和越界浮点数返回零。
