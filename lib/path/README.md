# path

`import path;` 提供纯字符串路径操作。默认的 `Path.current` 在 Web 构建中使用 URL 规则，原生和解释器根据环境变量 `OS=Windows_NT` 选择 Windows，否则使用 POSIX。固定格式的数据建议直接选 `Path.windows`、`Path.posix` 或 `Path.url`，与构建机无关。

```candle
import path;

int main() {
    print(Path.joinAll(["assets", "icons", "logo.png"]));
    print(Path.windows.normalize("C:/work/tmp/../a.txt"));              // C:\work\a.txt
    print(Path.posix.relative("/data/a", from: "/data/b"));              // ../a
    print(Path.posix.extension("build.tar.gz", levels: 2));               // .tar.gz
    print(Path.url.resolve("https://example.org/docs/a.html", "../x"));  // https://example.org/x
    return 0;
}
```

| 用途 | 接口 |
|---|---|
| 选择语法 | `Path.current.style`、`Path.separator()`、`Path.windows.separator`、`PathContext("posix")` |
| 组合、拆分 | `join(left, right)`、`joinAll(parts)`、`split(path)`、`normalize(path)` |
| 提取名称 | `rootPrefix`、`dirname`、`basename`、`basenameWithoutExtension`、`extension` |
| 替换扩展名 | `setExtension(path, "webp")`、`withoutExtension(path)`，可用 `levels` 处理复合扩展名 |
| 定位 | `absolute(path, base: dir)`、`relative(path, from: dir)`、`resolve(base, reference)` |
| 关系 | `equals`、`isWithin(parent, child)`、`commonPath(paths)`、`isRoot`、`isRooted`、`isAbsolute`、`isRelative` |
| 文件 URI | `toUri`、`fromUri`，支持 UTF-8、Windows 盘符和 UNC 共享 |

**本地路径**　`absolute` 处理相对路径时须传入绝对基目录。Windows 支持正反斜线，比较时忽略大小写。`C:tmp` 相对该盘当前目录，`\tmp` 已有根但还缺盘符，`C:\tmp` 是绝对路径。不同盘符或共享间的 `relative` 保留目标路径。POSIX 区分大小写，反斜线是文件名字符。隐藏文件 `.env` 没有扩展名。转换文件 URI 需要绝对路径，非法转义、编码的分隔符及 NUL 会抛出 `PathError`。

**URL**　`join` 把左侧视为目录。`resolve` 按相对引用处理，基地址不以斜线结尾时会替换最后一段。查询和片段不参与文件名分析。规范化保留路径内部的空段，处理完整的 `%2e`、`%2e%2e` 等点段，不展开 `%2F`。仅面向分层 URL，不处理 `data:` 等不透明地址，也不做域名规范化。

**边界**　`commonPath` 按完整路径段取公共前缀，空输入或根不兼容返回空串。`isWithin` 判断严格后代，父子相等返回 false。所有操作均不读取磁盘、不解析符号链接或目录联接，不能独立用作文件访问授权。

在 SDK 根目录运行 `candle run lib/path/tests/regression.candle` 可同时检查三种语法。
