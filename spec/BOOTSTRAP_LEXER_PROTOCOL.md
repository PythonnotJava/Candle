# Bootstrap Lexer Token 与诊断协议

状态：Bootstrap 0 冻结

## 1. 数据模型

Candle 实现使用普通 class，避免依赖 enum 或模式匹配。

```candle
final class Span {
    final int start;
    final int end;
    Span(this.start, this.end);
}

final class Token {
    final int kind;
    final Span span;
    Token(this.kind, this.span);
}

final class LexDiagnostic {
    final String code;
    final Span span;
    final String message;
    LexDiagnostic(this.code, this.span, this.message);
}

final class LexResult {
    final List<Token> tokens;
    final List<LexDiagnostic> diagnostics;
    LexResult(this.tokens, this.diagnostics);
}
```

## 2. Token kind 编号

编号按 Rust `TokenKind` 当前顺序冻结。已有编号不得重排；未来新增 Token 只能追加。

| ID | Kind | ID | Kind |
|---:|---|---:|---|
| 0 | DocComment | 1 | Identifier |
| 2 | Integer | 3 | Float |
| 4 | String | 5 | RawString |
| 6 | FormattedString | 7 | Character |
| 8 | Alias | 9 | Assert |
| 10 | Async | 11 | Await |
| 12 | Break | 13 | Catch |
| 14 | Class | 15 | Const |
| 16 | Delay | 17 | Ellipsis |
| 18 | Else | 19 | Except |
| 20 | Export | 21 | False |
| 22 | Final | 23 | For |
| 24 | Function | 25 | If |
| 26 | Implement | 27 | Import |
| 28 | In | 29 | Inherit |
| 30 | Lambda | 31 | Null |
| 32 | Parallel | 33 | Private |
| 34 | Public | 35 | Reflect |
| 36 | Required | 37 | Return |
| 38 | Section | 39 | Signal |
| 40 | Static | 41 | Super |
| 42 | Sync | 43 | This |
| 44 | Throw | 45 | True |
| 46 | Try | 47 | Typedef |
| 48 | When | 49 | Yield |
| 50 | LeftParen | 51 | RightParen |
| 52 | LeftBrace | 53 | RightBrace |
| 54 | LeftBracket | 55 | RightBracket |
| 56 | Comma | 57 | Dot |
| 58 | Colon | 59 | Semicolon |
| 60 | At | 61 | Question |
| 62 | QuestionQuestion | 63 | QuestionQuestionEqual |
| 64 | QuestionDot | 65 | QuestionLeftBracket |
| 66 | Plus | 67 | Minus |
| 68 | Star | 69 | Slash |
| 70 | Percent | 71 | Bang |
| 72 | Equal | 73 | Less |
| 74 | Greater | 75 | Ampersand |
| 76 | Pipe | 77 | Caret |
| 78 | Tilde | 79 | PlusPlus |
| 80 | MinusMinus | 81 | PlusEqual |
| 82 | MinusEqual | 83 | StarEqual |
| 84 | SlashEqual | 85 | PercentEqual |
| 86 | EqualEqual | 87 | BangEqual |
| 88 | LessEqual | 89 | GreaterEqual |
| 90 | AmpersandAmpersand | 91 | PipePipe |
| 92 | AmpersandEqual | 93 | PipeEqual |
| 94 | CaretEqual | 95 | ShiftLeft |
| 96 | ShiftRight | 97 | UnsignedShiftRight |
| 98 | ShiftLeftEqual | 99 | ShiftRightEqual |
| 100 | UnsignedShiftRightEqual | 101 | ReservedArrow |
| 102 | FatArrow | 103 | Eof |
| 104 | Error | 105 | Continue |
| 106 | StarStar | 107 | TildeSlash |

`ReservedArrow` 是稳定 Token ABI 的保留槽位。Lexer 对 `->` 仍输出 kind 101，以保持 Rust 与 Bootstrap token dump 兼容；Parser 必须拒绝该 Token。Candle 的有效表达式体箭头是 `=>` (`FatArrow`, kind 102)。

## 3. 诊断代码

Bootstrap Lexer 与 Rust Lexer 共用稳定的 `L` 前缀和代码集合：

| Code | 含义 |
|---|---|
| L0001 | 非法/未识别字符；同时产生 `Error` Token |
| L0002 | 未终止的普通、字符、raw、formatted 或其他带前缀 quoted literal |

Lexer 只负责字符流到 Token 的边界错误。字符字面量是否恰好包含一个 Unicode 标量、数字是否可转换到目标数值范围等属于 Parser/后续阶段诊断，不在 Lexer 诊断协议中。当前 Lexer 仅支持行注释与文档行注释，不声明块注释诊断。

## 4. Span 规则

- `start` 包含，`end` 不包含。
- 单位为 UTF-8 字节偏移。
- EOF 为 `[source_byte_length, source_byte_length)`。
- 错误 Token 覆盖导致诊断的最小源码范围。
- 文档注释 Span 包含三个 `/` 以及注释正文，但不包含换行符。

## 5. Dump 编码

Token：

```text
T|kind|start|end
```

Diagnostic：

```text
D|code|start|end|escaped-message
```

消息转义：

- `\\` -> `\\\\`
- 换行 -> `\\n`
- 回车 -> `\\r`
- `|` -> `\\p`

差分测试首先比较 Token；若 Token 不同则报告首个差异及上下文。诊断单独比较。

## 6. 兼容策略

- Kind ID 一经发布不可重排。
- 新 Kind 追加到 `Error` 之后。
- 新诊断代码不得改变既有语义。
- 协议变更必须同步更新 Rust dump、Candle dump 和差分测试。
