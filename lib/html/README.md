# html

The Candle standard library fragment reader for desktop and Web. It builds an inert tree for applications such as [Markdown](../../pkgs/markdown/SKILL.md). It does not start a browser, execute scripts, apply CSS or request network resources.

```candle
import html;

void main() {
    HtmlNode doc = Html.parse("<p>See <a href='guide.html'>A &amp; B</a></p>");
    HtmlNode link = doc.elements("a")[0];
    print(link.attr("href"));
    print(link.textContent());
}
```

`Html.parse` returns a synthetic `#document`. Nodes expose `tag`, `children`, `attributes`, `value` and the half-open character range `[start, end)`. Use `has` to distinguish a missing attribute from a boolean attribute such as `open`. Element and attribute names are case-insensitive. `Html.firstElement(source, offset)` reads one opening tag and its subtree into a fragment, preserving source offsets.

The reader handles comments, void elements, quoted and unquoted attributes, common optional closing tags, numeric character references and common named entities. `Html.decode` preserves unknown names. Nesting beyond 96 levels raises `MathRangeError`.

This module implements a subset of HTML fragment parsing. The raw tree may contain scripts, event attributes and unsafe URLs. Apply the destination's filtering rules before displaying or exporting untrusted input. The Markdown adapter does that separately.

Run `bin/candlec.exe run lib/html/tests/fragment.candle --backend interpreter` from the SDK root.
