# Candle XML

`import xml;` 提供文档树、路径查询和写出功能。只需统计或提取大文件中的记录时，用 `import xml.reader;` 逐批处理事件。两个入口共用同一个解析器，解释执行和原生程序均可使用。

## 读写文档

```candle
import xml;

int main() {
    XmlDocument doc = Xml.parse("<catalog><book id='a'>Candle</book></catalog>");
    XmlNode book = doc.first("/catalog/book[@id='a']");
    book.setAttribute("lang", "zh");
    book.setText("蜡烛 & 光");
    print(doc.toXml());
    return 0;
}
```

输出为 `<catalog><book id="a" lang="zh">蜡烛 &amp; 光</book></catalog>`。

| 接口 | 用途 |
|---|---|
| `Xml.parse(text)` | 读取已经解码的 Candle 字符串。编码声明作为文档元数据保留，不对字符串再次转码 |
| `Xml.parseFile(path)`、`Xml.parseBytes(bytes)` | 读取本地常规文件或 `List<int>` 字节，每项为 0 到 255 |
| `Xml.tryParse(text)` | 返回 `XmlParseResult`。用 `valid()` 判断，再读 `document` 或 `error` |
| `XmlDocument()`、`doc.appendElement(name)` | 创建空文档和根元素 |
| `doc.toXml()`、`Xml.stringify(doc)` | 序列化整个文档，可传 `pretty: true` |
| `node.toXml()` | 独立输出子树，补齐所用的命名空间声明 |
| `Xml.save(doc, path)` | 写入 UTF-8 文件，可传 `pretty: true`。文件写入失败返回 `false`，文档结构非法抛出 `XmlError` |

解析错误为 `XmlParseError`，包含 `message`、`line`、`column`。行列从 1 开始，语法错误位置通常指向出错的标记。文件打开和编码探测错误可能指向首行。路径语法、节点编辑和序列化错误使用 `XmlError`。

### 查找和修改

文档的 `root` 指向根元素，`children` 按原顺序保留顶层注释、处理指令、文档类型、空白及根元素。声明信息保存在 `hasDeclaration`、`version`、`encoding` 和 `standalone`。节点的 `kind` 为 `element`、`text`、`cdata`、`comment`、`pi` 或 `doctype`。

- `child(name)` 取第一个直接子元素，`elements(name)` 和 `descendants(name)` 分别取直接子元素和所有后代元素。后两者可省略名称。`text()` 按文档顺序连接文本和 CDATA。
- `name` 保存带前缀的原名。通过 `namespaceUri` 和 `localName` 或 `childNS(uri, local)`、`elementsNS(uri, local)`、`descendantsNS(uri, local)` 按展开名查询。默认命名空间只影响元素。
- `attribute(name, fallback: "")` 和 `attributeNS(uri, local)` 读取属性。用 `hasAttribute(name)` 区分缺失与空值。`setAttribute` 可指定 `namespaceUri`，`removeAttribute` 删除属性。
- `appendElement` 沿用当前前缀的绑定，可显式指定 `namespaceUri`。`appendText` 追加文本，`setText` 替换元素的全部子节点。用 `append(node)` 移动已有子树，用 `detach()` 或 `remove(node)` 分离。请通过这些方法修改结构以维护父子关系。
- `first(path)` 未匹配时返回 `null`。`select(path)` 按文档顺序返回去重后的元素列表。

| 路径 | 结果 |
|---|---|
| `/catalog/book` | 从树顶依次匹配 |
| `./title`、`title` | 当前元素的直接子元素 |
| `//book[@id='a']` | 从树顶查找具有指定属性值的元素 |
| `.//book[@id][2]` | 当前子树中，每个父元素下第二个带 id 的 book |
| `//p:item`、`//{urn:shop}item` | 前者按字面前缀匹配，后者允许文档任意选择前缀 |
| `//*`、`//{urn:shop}*` | 所有元素或指定命名空间的所有元素 |

路径只支持这里列出的 XPath 常用子集。属性过滤可以叠加，位置从 1 开始且只能出现在该步的末尾。不支持函数、父轴、布尔运算或返回属性节点。

## 流式读取

```candle
import xml.reader;

int main() {
    XmlReader reader = XmlReader.fromFile("examples/xml/catalog.xml");
    try {
        for (XmlEvent e in reader) {
            if (e.kind == "start" && e.localName == "book") {
                print(e.namespaceUri);
            }
        }
    } final {
        reader.close();
    }
    return 0;
}
```

也可以从 `XmlReader(text)` 或 `XmlReader.fromBytes(bytes)` 创建读取器，用 `moveNext()` 和 `current` 逐个读取。事件类型为 `declaration`、`doctype`、`pi`、`comment`、`start`、`end`、`text`、`cdata`。空元素同样产生开始和结束事件。开始事件的 `attributes` 包含命名空间声明。已经返回的事件可以在关闭读取器后继续使用。

读取器在流结束和解析失败时自动关闭。提前退出时用 `final` 释放文件。需要确认整个文档良构时，请读到流末尾。文件输入按块解码，Candle 每批接收至多 64 个事件。单个大文本或 DOCTYPE 仍然需要缓存。

## 格式与限制

解析器按 [XML 1.0 第五版](https://www.w3.org/TR/xml/) 和 [XML 命名空间](https://www.w3.org/TR/xml-names/) 的规则处理文档，检查良构性。兼容形如 `1.7` 的版本标签，保留读入的版本号，始终采用 XML 1.0 字符规则并在写出声明时使用 `1.0`。不实现 XML 1.1 的专属语义。

- 字节输入支持 UTF-8、UTF-16、GBK、ISO-8859-1 及 [encoding_rs](https://docs.rs/encoding_rs/) 支持的其他编码。按字节序标记和声明探测，声明需落在开头 8 KiB 内。未知编码、标记冲突和损坏字节会报错。
- 支持预定义实体、十进制及十六进制字符引用、内部 DTD 的普通实体、默认属性和属性空白规范化。内部参数实体可在声明之间引入完整的声明。禁止加载外部 DTD。允许声明外部实体，引用或展开会报错。文档中的系统标识符不会触发文件读取或网络请求。
- 不执行 DTD 有效性检查或 XSD 验证。例如不会强制出现 `#REQUIRED` 属性，也不会检查显式属性是否等于 `#FIXED` 值。
- 即使声明了参数实体，引用无法解析的普通实体仍会报错。读取时允许 DOCTYPE 名与根元素名不同，写出完整文档时要求二者一致。
- 默认输出保留混合内容并处理转义和 CDATA 分段。格式化尊重 `xml:space="preserve"`。重新写出可能改变引号、空标签写法、实体拼写和编码，不提供逐字节还原或 XML 规范化签名功能。

以下可选参数同时适用于 `Xml.parse*`、`Xml.tryParse` 和 `XmlReader`。例如 `Xml.parse(text, maxDepth: 32, maxBytes: 1048576)`。

| 参数 | 默认值 | 允许的范围与含义 |
|---|---:|---|
| `maxDepth` | 256 | 1 到 4096，根元素深度为 1 |
| `maxNodes` | 1,000,000 | 1 到 100,000,000，结束标签不重复计数 |
| `maxBytes` | 64 MiB | 1 字节到 1 GiB，输入、解码和展开过程均受限 |

每个元素至多 4096 个属性，单个名称至多 16 KiB。实体嵌套最多 16 层，内部实体与默认属性共用至多 8 MiB 且不超过 `maxBytes` 的展开预算。输入限制不等于进程内存上限。文档树会保留所有节点，大文件优先使用流式接口。

## 源码和验证

[包入口](xml.candle)组合[类型](types.candle)、[事件读取器](reader.candle)、[文档](dom/document.candle)、[节点](dom/node.candle)、[路径](dom/path.candle)、[查询](dom/query.candle)和[写出](writer.candle)。Rust 侧的[输入解码](../../crates/candle-xml/src/input.rs)、[解析器](../../crates/candle-xml/src/parser.rs)、[内部 DTD](../../crates/candle-xml/src/parser/dtd.rs)和[读取器管理](../../crates/candle-xml/src/lib.rs)由两个后端共享。

首次从源码使用时需更新编译器及运行时。在仓库根目录运行下列命令。

```powershell
cargo build --release --locked -p candle-cli -p candle-runtime
bin/candlec.exe run examples/xml_demo.candle
bin/candlec.exe run examples/xml_stream.candle
bin/candlec.exe run examples/xml_regression.candle
cargo test --locked -p candle-xml
```

另可从 [W3C XML 测试集](https://www.w3.org/XML/Test/) 下载 `xmlts20130923.zip`，将原始压缩包放到 `build/xml/`，运行下面的脚本。

```powershell
python scripts/test-xml-conformance.py build/xml/xmlts20130923.zip
```

[脚本](../../scripts/test-xml-conformance.py)选取适用第五版、无需外部实体、启用命名空间的 562 个合法样例与 715 个不良构样例。解释器和原生程序都通过 [Candle 测试入口](tests/conformance.candle)检查流式与文档接口。对合法样例，写出再读回并比较元素顺序、名称、命名空间、属性和文本。该测试范围不含官方规范化输出、外部资源或有效性验证。
