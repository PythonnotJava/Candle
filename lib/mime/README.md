# mime

用 `import mime;` 查询扩展名、检查二进制文件头或解析 Content-Type。所有输入均由调用方提供，查询不会打开文件或发起网络请求。

```candle
import mime;

int main() {
    print(Mime.lookup("https://example.org/logo.PNG?v=2")); // image/png
    print(Mime.fromExtension(".candle"));                   // text/x-candle
    print(Mime.extension("image/jpeg"));                    // jpg
    print(Mime.detect([137, 80, 78, 71, 13, 10, 26, 10])); // image/png

    MediaType type = MediaType.parse("Text/Plain; charset=UTF-8");
    print(type.charset);                                    // utf-8
    MimeRegistry types = MimeRegistry();
    types.register("tar.gz", "application/x-bundle");
    print(types.lookup("a.tar.gz"));                         // application/x-bundle
    return 0;
}
```

## 选择接口

- `Mime.lookup(path)` 支持两种路径分隔符，忽略扩展名大小写和 URL 查询、片段。文件名含字面量 `?` 或 `#` 时传入 `literal: true`。未知类型默认返回 `application/octet-stream`，可以传 `fallback` 修改。
- `Mime.fromExtension` 接受带点或不带点的扩展名。`extension` 返回首选扩展名，`extensions` 返回全部候选，均不带点。未知类型分别返回空串和空列表。
- `Mime.detect(bytes)` 接受 `List<int>`，`Mime.detectTyped(bytes)` 接受 `Uint8List`，包括带偏移量的视图。优先采用已识别的文件头，其次用可选的 `filename` 提示，最后回退到二进制类型。
- `Mime.matches(type, pattern)` 忽略参数，支持精确类型、`image/*`、`*/*` 和 `application/*+json` 等后缀通配。可直接用 `isText`、`isImage`、`isAudio`、`isVideo`。文本判断包括 JSON、XML、SVG 等。
- `MediaType.parse` 解析单个 Content-Type，支持带引号的参数和反斜线转义。可读取 `type`、`subtype`、`mimeType`、`charset`、`parameter(name)`、`parameterNames()`。遇到非法标记、重复参数或换行时抛出 `MimeFormatError`。`tryParse` 失败时返回 null。此接口不解析 Accept 权重。
- `MimeRegistry` 的注册只影响该实例。复合扩展名优先匹配最长后缀，注册类型不能带参数。应在共享给工作线程之前完成配置。

## 服务端与浏览器

[HTTP 静态目录](../http/README.md) 使用文件名推断类型，也可为每个挂载点单独传入 `registry`。`WebFiles.download` 省略类型时也按文件名推断，显式指定的 `contentType` 优先。

文件头检查通常最多查看 512 字节，ZIP 系容器最多查看前 64 KiB，不解压。无法从局部文件头确定 Office 等具体格式时可能只返回 `application/zip`。文件头匹配不保证文件完整或可信，上传时仍须限制大小并验证实际内容。

在 SDK 根目录运行 `candle run lib/mime/tests/regression.candle` 和 `candle run lib/mime/tests/signatures.candle` 可验证这些行为。
