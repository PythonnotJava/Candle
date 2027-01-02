//! Hand-written recursive-descent and Pratt parser for Candle.

use candle_ast::*;
use candle_diagnostics::Diagnostic;
use candle_lexer::{Token, TokenKind};
use candle_source::Span;

mod v2;

#[derive(Debug, Default)]
pub struct ParseResult {
    pub unit: Option<CompilationUnit>,
    pub diagnostics: Vec<Diagnostic>,
}

pub fn parse(source: &str, tokens: &[Token]) -> ParseResult {
    v2::parse(source, tokens)
}

struct Parser<'a> {
    source: &'a str,
    tokens: &'a [Token],
    cursor: usize,
    diagnostics: Vec<Diagnostic>,
    documentation: Vec<DocComment>,
}

impl<'a> Parser<'a> {
    fn new(source: &'a str, tokens: &'a [Token]) -> Self {
        Self {
            source,
            tokens,
            cursor: 0,
            diagnostics: Vec::new(),
            documentation: Vec::new(),
        }
    }

    fn parse_annotations(&mut self, docs: &mut Option<Span>) -> Option<Vec<Annotation>> {
        v2::parse_annotations(self, docs)
    }
    fn parse_expression(&mut self) -> Option<Expression> {
        v2::parse_expression(self)
    }
    fn parse_block(&mut self) -> Option<Block> {
        v2::parse_block(self)
    }
    fn parse_type(&mut self) -> Option<TypeRef> {
        v2::parse_type_reference(self)
    }
    fn parse_type_arguments(&mut self) -> Option<Vec<TypeRef>> {
        v2::parse_type_arguments(self)
    }
    fn parse_function(&mut self) -> Option<FunctionDeclaration> {
        v2::parse_function(self)
    }
    fn parse_function_mode(&mut self) -> Option<FunctionMode> {
        v2::parse_function_mode(self)
    }
    fn synchronize_statement(&mut self) {
        v2::synchronize_statement(self)
    }

    fn parse_name(&mut self, code: &'static str, message: &'static str) -> Option<Name> {
        if !self.at(TokenKind::Identifier) {
            self.diagnostics
                .push(Diagnostic::error(code, self.current().span, message));
            return None;
        }
        let token = self.advance();
        Some(Name {
            text: self.text(token.span).to_owned(),
            span: token.span,
        })
    }

    fn expect(
        &mut self,
        kind: TokenKind,
        code: &'static str,
        message: &'static str,
    ) -> Option<Token> {
        if self.at(kind) {
            Some(self.advance())
        } else {
            self.diagnostics
                .push(Diagnostic::error(code, self.current().span, message));
            None
        }
    }

    fn skip_doc_comments(&mut self) {
        while self.at(TokenKind::DocComment) {
            self.advance();
        }
    }

    // Ordinary comments and whitespace aren't tokens. Check the gaps in the
    // source so a blank line, a // comment or trailing /// breaks the group.
    fn take_docs(&mut self) -> Option<Span> {
        let mut group: Option<Span> = None;
        while self.at(TokenKind::DocComment) {
            let line = self.advance().span;
            let prefix = &self.source[..line.start as usize];
            let indent = prefix.rsplit_once('\n').map_or(prefix, |(_, tail)| tail);
            let gap = &self.source[line.end as usize..self.current().span.start as usize];
            if !indent.trim().is_empty()
                || !gap.strip_prefix('\n').is_some_and(|s| !s.contains('\n') && s.trim().is_empty())
            {
                group = None;
                continue;
            }
            group = Some(group.map_or(line, |first| join(first, line)));
        }
        group
    }

    fn attach_docs(&mut self, docs: Option<Span>, declaration: Span) {
        let Some(span) = docs else { return };
        let text = self.text(span).lines().map(|line| {
            let content = line.trim_start().strip_prefix("///").unwrap_or_default();
            content.strip_prefix(' ').unwrap_or(content)
        }).collect::<Vec<_>>().join("\n");
        self.documentation.push(DocComment {
            declaration,
            span,
            text: text.trim_end_matches('\r').into(),
        });
    }

    fn text(&self, span: Span) -> &str {
        &self.source[span.start as usize..span.end as usize]
    }
    fn current(&self) -> Token {
        self.tokens.get(self.cursor).cloned().unwrap_or_else(|| {
            self.tokens
                .last()
                .expect("parser requires an EOF token")
                .clone()
        })
    }
    fn peek_kind(&self, offset: usize) -> TokenKind {
        self.tokens
            .get(self.cursor + offset)
            .map(|token| token.kind)
            .unwrap_or(TokenKind::Eof)
    }
    fn previous(&self) -> Token {
        self.tokens[self.cursor - 1].clone()
    }
    fn at(&self, kind: TokenKind) -> bool {
        self.current().kind == kind
    }
    fn consume(&mut self, kind: TokenKind) -> bool {
        if self.at(kind) {
            self.advance();
            true
        } else {
            false
        }
    }
    fn advance(&mut self) -> Token {
        let token = self.current();
        if token.kind != TokenKind::Eof {
            self.cursor += 1;
        }
        token
    }
}

fn join(left: Span, right: Span) -> Span {
    left.join(right).expect("parser spans belong to one file")
}

fn statement_span(statement: &Statement) -> Span {
    match statement {
        Statement::Block(value) => value.span,
        Statement::Variable(value) => value.span,
        Statement::Expression(value) => value.span,
        Statement::If(value) => value.span,
        Statement::When(value) => value.span,
        Statement::For(value) => value.span,
        Statement::ForEach(value) => value.span,
        Statement::Break(value) | Statement::Continue(value) => *value,
        Statement::Return(value) => value.span,
        Statement::Yield(value) => value.span,
        Statement::Throw(value) => value.span,
        Statement::Try(value) => value.span,
        Statement::Parallel(value) => value.span,
        Statement::ParallelFor(value) => value.span,
        Statement::Signal(value) => value.span,
    }
}

fn assignment_operator(kind: TokenKind) -> Option<AssignmentOperator> {
    Some(match kind {
        TokenKind::StarStarEqual => AssignmentOperator::Power,
        TokenKind::TildeSlashEqual => AssignmentOperator::FloorDivide,
        TokenKind::Equal => AssignmentOperator::Assign,
        TokenKind::PlusEqual => AssignmentOperator::Add,
        TokenKind::MinusEqual => AssignmentOperator::Subtract,
        TokenKind::StarEqual => AssignmentOperator::Multiply,
        TokenKind::SlashEqual => AssignmentOperator::Divide,
        TokenKind::PercentEqual => AssignmentOperator::Remainder,
        TokenKind::AmpersandEqual => AssignmentOperator::BitwiseAnd,
        TokenKind::PipeEqual => AssignmentOperator::BitwiseOr,
        TokenKind::CaretEqual => AssignmentOperator::BitwiseXor,
        TokenKind::ShiftLeftEqual => AssignmentOperator::ShiftLeft,
        TokenKind::ShiftRightEqual => AssignmentOperator::ShiftRight,
        TokenKind::UnsignedShiftRightEqual => AssignmentOperator::UnsignedShiftRight,
        TokenKind::QuestionQuestionEqual => AssignmentOperator::NullCoalesce,
        _ => return None,
    })
}

fn postfix_operator(kind: TokenKind) -> Option<PostfixOperator> {
    Some(match kind {
        TokenKind::PlusPlus => PostfixOperator::Increment,
        TokenKind::MinusMinus => PostfixOperator::Decrement,
        TokenKind::Bang => PostfixOperator::NullAssert,
        _ => return None,
    })
}

fn binary_operator(kind: TokenKind) -> Option<(BinaryOperator, u8)> {
    Some(match kind {
        TokenKind::PipePipe => (BinaryOperator::LogicalOr, 2),
        TokenKind::AmpersandAmpersand => (BinaryOperator::LogicalAnd, 3),
        TokenKind::Pipe => (BinaryOperator::BitwiseOr, 4),
        TokenKind::Caret => (BinaryOperator::BitwiseXor, 5),
        TokenKind::Ampersand => (BinaryOperator::BitwiseAnd, 6),
        TokenKind::EqualEqual => (BinaryOperator::Equal, 7),
        TokenKind::BangEqual => (BinaryOperator::NotEqual, 7),
        TokenKind::Less => (BinaryOperator::Less, 8),
        TokenKind::LessEqual => (BinaryOperator::LessEqual, 8),
        TokenKind::Greater => (BinaryOperator::Greater, 8),
        TokenKind::GreaterEqual => (BinaryOperator::GreaterEqual, 8),
        TokenKind::ShiftLeft => (BinaryOperator::ShiftLeft, 9),
        TokenKind::ShiftRight => (BinaryOperator::ShiftRight, 9),
        TokenKind::UnsignedShiftRight => (BinaryOperator::UnsignedShiftRight, 9),
        TokenKind::Plus => (BinaryOperator::Add, 10),
        TokenKind::Minus => (BinaryOperator::Subtract, 10),
        TokenKind::Star => (BinaryOperator::Multiply, 11),
        TokenKind::Slash => (BinaryOperator::Divide, 11),
        TokenKind::Percent => (BinaryOperator::Remainder, 11),
        TokenKind::TildeSlash => (BinaryOperator::FloorDivide, 11),
        // Right-associative, tighter than * / % but looser than unary (12).
        TokenKind::StarStar => (BinaryOperator::Power, 12),
        _ => return None,
    })
}

enum FormatFragment {
    Text(String),
    Expression { source: String, offset: usize },
}

fn split_formatted_string(source: &str) -> Result<Vec<FormatFragment>, &'static str> {
    let chars: Vec<char> = source.chars().collect();
    let mut result = Vec::new();
    let mut text = String::new();
    let mut index = 0;
    while index < chars.len() {
        match chars[index] {
            '\\' if index + 1 < chars.len() => {
                text.push(chars[index]);
                text.push(chars[index + 1]);
                index += 2;
            }
            '{' if index + 1 < chars.len() && chars[index + 1] == '{' => {
                text.push('{');
                index += 2;
            }
            '}' if index + 1 < chars.len() && chars[index + 1] == '}' => {
                text.push('}');
                index += 2;
            }
            '{' => {
                if !text.is_empty() {
                    result.push(FormatFragment::Text(decode_format_text(&text)));
                    text.clear();
                }
                index += 1;
                let start = index;
                let mut depth = 1usize;
                let mut quote = None;
                let mut escaped = false;
                while index < chars.len() {
                    let ch = chars[index];
                    if let Some(current_quote) = quote {
                        if escaped {
                            escaped = false;
                        } else if ch == '\\' {
                            escaped = true;
                        } else if ch == current_quote {
                            quote = None;
                        }
                    } else {
                        match ch {
                            '\'' | '"' => quote = Some(ch),
                            '{' => depth += 1,
                            '}' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    index += 1;
                }
                if depth != 0 {
                    return Err("unterminated formatted string interpolation");
                }
                let expression: String = chars[start..index].iter().collect();
                if expression.trim().is_empty() {
                    return Err("formatted string interpolation cannot be empty");
                }
                let offset = chars[..start].iter().collect::<String>().len();
                result.push(FormatFragment::Expression {
                    source: expression,
                    offset,
                });
                index += 1;
            }
            '}' => return Err("unmatched `}` in formatted string"),
            ch => {
                text.push(ch);
                index += 1;
            }
        }
    }
    if !text.is_empty() {
        result.push(FormatFragment::Text(decode_format_text(&text)));
    }
    Ok(result)
}

fn decode_format_text(text: &str) -> String {
    decode_string(&format!("\"{text}\""))
}

fn decode_string(text: &str) -> String {
    let inner = if text.len() >= 2 {
        &text[1..text.len() - 1]
    } else {
        text
    };
    let mut result = String::new();
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            result.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => result.push('\n'),
            Some('r') => result.push('\r'),
            Some('t') => result.push('\t'),
            Some('0') => result.push('\0'),
            Some('\\') => result.push('\\'),
            Some('\'') => result.push('\''),
            Some('"') => result.push('"'),
            Some(other) => result.push(other),
            None => result.push('\\'),
        }
    }
    result
}

#[cfg(test)]
mod tests {

    /// 仓库里某个相对目录的绝对路径（`../../grammar_template` 等）。
    ///
    /// **不用 `env!("CARGO_MANIFEST_DIR")`**：那是编译期常量，会把「编译时
    /// 源码在哪」写进测试二进制 —— 仓库一搬（C: → D:）测试就找不到目录。
    /// 改成**运行时**读 `CARGO_MANIFEST_DIR`（`cargo test` 会设置它）；
    /// 没有就从当前目录往上找。
    fn repo_dir(relative: &str) -> PathBuf {
        let manifest = std::env::var_os("CARGO_MANIFEST_DIR")
            .map(PathBuf::from)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let joined = manifest.join(relative);
        if joined.exists() {
            return joined;
        }
        let mut cursor: Option<&Path> = Some(manifest.as_path());
        while let Some(directory) = cursor {
            let candidate = directory.join(relative);
            if candidate.exists() {
                return candidate;
            }
            cursor = directory.parent();
        }
        joined
    }

    use super::*;
    use candle_lexer::lex;
    use candle_source::FileId;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn parse_source(source: &str) -> ParseResult {
        let lexed = lex(FileId(0), source);
        assert!(
            lexed.diagnostics.is_empty(),
            "lex errors: {:?}",
            lexed.diagnostics
        );
        parse(source, &lexed.tokens)
    }

    fn assert_production_parse_is_stable(source: &str) {
        let lexed = lex(FileId(0), source);
        assert!(
            lexed.diagnostics.is_empty(),
            "lex errors: {:?}",
            lexed.diagnostics
        );
        let parsed = parse(source, &lexed.tokens);
        assert!(
            parsed.unit.is_some(),
            "production parser did not return an AST"
        );
    }

    #[test]
    fn scientific_notation_is_a_double_including_subnormals() {
        for (source, expected) in [
            ("1e100", 1e100_f64),
            ("2E+3", 2000.0),
            ("1.2e-6", 0.0000012),
            ("1_0.5_0E-0_1", 1.05),
            ("5e-324", f64::from_bits(1)),
            ("0e-9999", 0.0),
            ("1.7976931348623157e308", f64::MAX),
        ] {
            let lexed = lex(FileId(0), source);
            assert!(lexed.diagnostics.is_empty(), "{source}");
            let mut parser = Parser::new(source, &lexed.tokens);
            let Some(Expression::Float { value, .. }) = parser.parse_expression() else {
                panic!("expected float for {source}");
            };
            assert_eq!(value.to_bits(), expected.to_bits(), "{source}");
        }
    }

    #[test]
    fn scientific_literals_outside_double_range_are_rejected() {
        for literal in ["1e309", "1.8E+308", "1.0e-400"] {
            let parsed = parse_source(&format!("double value() => {literal};"));
            assert!(parsed.diagnostics.iter().any(|d| d.code == Some("P0061")), "{literal}");
        }
    }

    #[test]
    fn tool_annotations_preserve_docs_named_options_and_function_spans() {
        let parsed = parse_source(concat!(
            "/// Calculate cost.\n@register(name: \"cost\", timeout: 2000)\n",
            "double estimate(double price) => price;\n",
            "@registerWrapper()\ndouble estimateAgain(double price) => estimate(price);",
        ));
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let unit = parsed.unit.unwrap();
        let Declaration::Function(first) = &unit.declarations[0] else { panic!() };
        assert_eq!(unit.documentation[0].declaration, first.name.span);
        assert_eq!(unit.documentation[0].text.as_ref(), "Calculate cost.");
        assert_eq!(first.annotations[0].name.text, "register");
        assert!(matches!(&first.annotations[0].arguments[1],
            Expression::NamedArgument { name, value, .. } if name.text=="timeout"
            && matches!(value.as_ref(), Expression::Integer { value: 2000, .. })));
        let Declaration::Function(next) = &unit.declarations[1] else { panic!() };
        assert_eq!(next.annotations[0].name.text, "registerWrapper");
        assert_eq!(unit.documentation.len(), 1);
    }

    #[test]
    fn documentation_binds_only_the_contiguous_leading_group() {
        let source = concat!(
            "/// ignored\n\n/// 中文\n///\n///   code\nfinal class C {\n",
            "    /// field\n    private final int n; /// trailing\n",
            "    int m;\n    /// constructor\n    C(this.n);\n",
            "    /// method\n    @deprecated(\"old\")\n    String text(\n",
            "        /// argument\n        int x) {\n",
            "        /// detached\n        // regular\n        int z = 0;\n",
            "        /// local\n        const String word = \"one\";\n",
            "        /// orphan\n        return word;\n    }\n}\n",
            "/// detached\n\nint f() => 1;\n/// end",
        );
        for source in [source.to_owned(), source.replace('\n', "\r\n")] {
            let result = parse_source(&source);
            assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
            let unit = result.unit.unwrap();
            let names: Vec<_> = unit.documentation.iter().map(|doc| {
                let declaration = &source[doc.declaration.start as usize..doc.declaration.end as usize];
                assert!(source[doc.span.start as usize..].starts_with("///"));
                (declaration, doc.text.as_ref())
            }).collect();
            assert_eq!(names, [
                ("C", "中文\n\n  code"), ("n", "field"), ("C(this.n);", "constructor"),
                ("text", "method"), ("x", "argument"), ("word", "local"),
            ]);
        }
        let only_docs = parse_source("/// orphan\n/// still orphan");
        assert!(only_docs.diagnostics.is_empty());
        assert!(only_docs.unit.unwrap().documentation.is_empty());
    }

    #[test]
    fn production_parser_handles_types_and_annotations() {
        assert_production_parse_is_stable(
            r#"
typedef Nested = Map<String, List<List<int>?>>;
class Typed<T> {
    @deprecated("old", 1 + 2 * 3)
    @operator
    List<Map<String, List<T?>>>? __get__(int index) { ellipsis; }
}
int Function(String, List<int>?) callback() { ellipsis; }
Function(int, String?) visitor() { ellipsis; }
"#,
        );
    }

    #[test]
    fn production_parser_handles_type_and_annotation_diagnostics() {
        assert_production_parse_is_stable("int broken(List<List<int> value) { return 0; }");
        assert_production_parse_is_stable(
            r#"class Broken { @deprecated("old" int value() { return 0; } }"#,
        );
    }

    #[test]
    fn production_parser_handles_operator_indexing() {
        assert_production_parse_is_stable(
            r#"
class IndexedBox {
    int value;
    IndexedBox(this.value);
    @operator int __get__(int index) { return this.value + index; }
    @operator void __set__(int index, int value) { this.value = value - index; }
}
int main() {
    IndexedBox box = IndexedBox(40);
    box[2] = 44;
    return box[0];
}
"#,
        );
    }

    #[test]
    fn production_parser_handles_expression_matrix() {
        assert_production_parse_is_stable(
            r#"
Future<int> expressions(Box? box, List<int> values) async {
    alias integer = 1_000;
    alias floating = 1.25;
    alias strings = ["text", r"raw\n", f"value: {1 + 2 * 3}"];
    alias character = '字';
    alias flags = [true, false, null];
    alias map = {"one": 1, "two": 2};
    alias empty = {};
    alias grouped = (1 + 2) * 3;
    alias unary = !false || ~1 == -2 + +3;
    alias updates = ++integer + values[0]--;
    alias shifts = 1 << 2 >> 1 >>> 1;
    alias bits = 1 & 2 ^ 3 | 4;
    alias compare = 1 < 2 && 2 <= 3 && 3 > 2 && 3 >= 3;
    alias equality = 1 == 1 && 2 != 3;
    alias safe = box?.child?[0]?.name!;
    alias generic = factory<List<int>>(values, named: map);
    alias asserted = generic assert List<int>;
    alias fallback = box ?? const Box(value: 1);
    alias choice = compare ? generic : fallback;
    alias closure = lambda (int value) async => await save(value);
    values[0] += 1;
    box?.child?[1] = choice;
    integer ??= 5;
    return await compute<int>(closure(value: values[0]));
}
"#,
        );
    }

    #[test]
    fn production_parser_handles_expression_diagnostics() {
        for source in [
            "int main() { alias value = ; return 0; }",
            "int main() { alias value = (1 + 2; return 0; }",
            "int main() { alias value = list[0; return 0; }",
            "int main() { alias value = object?.; return 0; }",
            "int main() { alias value = call(1, 2; return 0; }",
            "int main() { alias value = true ? 1; return 0; }",
            "int main() { alias value = f\"broken: {}\"; return 0; }",
        ] {
            assert_production_parse_is_stable(source);
        }
    }

    #[test]
    fn production_parser_handles_statement_matrix() {
        assert_production_parse_is_stable(
            r#"
int helper(int value) { return value; }
sync* int statements(Stream<int> stream) {
    alias inferred = 1;
    final int fixed = 2;
    const constant = 3;
    int mutable = 4;
    int local(int value) { return value + 1; }
    { mutable += local(inferred); }
    if (mutable > 0) { mutable--; } else if (mutable == 0) { mutable++; } else { mutable = 1; }
    when (mutable < 10) { mutable += 2; }
    for (alias i = 0; i < 3; i++) { if (i == 1) { continue; } mutable += i; }
    for (int item in [1, 2, 3]) { if (item == 3) { break; } mutable += item; }
    await for (int item in stream) { mutable += item; }
    yield mutable;
    try { throw "failure"; }
    catch (StateError error) { mutable = 0; }
    catch (error) { mutable = 1; }
    final { mutable += 1; }
    parallel {
        section { mutable += helper(1); }
        delay(ready, loaded) section { mutable += helper(2); }
        { signal(ready) { mutable += helper(3); } }
    }
    parallel for (alias i = 0; i < 2; i++) { mutable += i; }
    ellipsis;
    return mutable;
}
"#,
        );
    }

    #[test]
    fn production_parser_handles_statement_recovery() {
        for source in [
            "int main() { alias = 1; alias good = 2; return good; }",
            "int main() { alias value = 1 alias next = 2; return next; }",
            "int main() { if true) { return 1; } return 0; }",
            "int main() { if (true { return 1; } return 0; }",
            "int main() { when (true) return 1; return 0; }",
            "int main() { for (alias i = 0 i < 3; i++) { break; } return 0; }",
            "int main() { await for (int item stream) { continue; } return 0; }",
            "int main() { yield 1 return 0; }",
            "int main() { break return 0; }",
            "int main() { continue return 0; }",
            "int main() { return 1 }",
            "int main() { throw error return 0; }",
            "int main() { try { return 1; } return 0; }",
            "int main() { try { return 1; } catch error) { return 2; } return 0; }",
            "int main() { parallel nope { return 1; } return 0; }",
            "int main() { parallel { delay(ready section { return 1; } } return 0; }",
            "int main() { signal ready) { return 1; } return 0; }",
            "int main() { ellipsis return 0; }",
            "int main() { call() return 0; }",
            "int main() { { return 0; }",
        ] {
            assert_production_parse_is_stable(source);
        }
    }

    #[test]
    fn production_parser_handles_declaration_recovery() {
        for source in [
            "import ; int good() { return 1; }",
            "import core. alias c; int good() { return 1; }",
            "export value; int good() { return 1; }",
            "export {value; int good() { return 1; }",
            "export {first}; export {second}; int good() { return 1; }",
            "typedef = int; int good() { return 1; }",
            "typedef Value int; int good() { return 1; }",
            "reflect { int value; } int good() { return 1; }",
            "reflect int int value; int good() { return 1; }",
            "class { int value; } int good() { return 1; }",
            "class Box<T { int value; } int good() { return 1; }",
            "class Box inherit { int value; } int good() { return 1; }",
            "class Box { int ; } int good() { return 1; }",
            "class Box { Box(this.); } int good() { return 1; }",
            "class Box { Box() : nope(); } int good() { return 1; }",
            "class Box { @operator int (int index) { return 0; } } int good() { return 1; }",
            "int (int value) { return value; } int good() { return 1; }",
            "int broken(int) { return 0; } int good() { return 1; }",
            "int broken({required int value) { return value; } int good() { return 1; }",
            "... int external(int value) int good() { return 1; }",
            "... class { int value; } int good() { return 1; }",
        ] {
            assert_production_parse_is_stable(source);
        }
    }

    #[test]
    fn production_parser_handles_project_candle_sources() {
        for relative in ["../../lib", "../../examples", "../../bootstrap"] {
            let root = repo_dir(relative);
            // `bootstrap/` is not part of every checkout (it is not shipped in
            // the public repository), so its absence must not fail this test.
            if !root.is_dir() {
                continue;
            }
            let mut files = Vec::new();
            collect_candle_files(&root, &mut files);
            files.sort();
            assert!(
                !files.is_empty(),
                "{} contains no Candle sources",
                root.display()
            );
            for path in files {
                let source = fs::read_to_string(&path).expect("read Candle source");
                let lexed = lex(FileId(0), &source);
                assert!(
                    lexed.diagnostics.is_empty(),
                    "{}: lex {:?}",
                    path.display(),
                    lexed.diagnostics
                );
                let parsed = parse(&source, &lexed.tokens);
                assert!(
                    parsed.unit.is_some(),
                    "{}: production parser returned no AST",
                    path.display()
                );
            }
        }
    }

    // Includes the package metadata reader in grammar_template/pkgs/main.candle.
    const GRAMMAR_TEMPLATE_COUNT: usize = 47;

    #[test]
    fn production_parser_handles_all_grammar_templates() {
        let root = repo_dir("../../grammar_template");
        let mut files = Vec::new();
        collect_candle_files(&root, &mut files);
        files.sort();
        assert_eq!(files.len(), GRAMMAR_TEMPLATE_COUNT);
        for path in files {
            let source = fs::read_to_string(&path).expect("read grammar template");
            let lexed = lex(FileId(0), &source);
            assert!(
                lexed.diagnostics.is_empty(),
                "{}: lex {:?}",
                path.display(),
                lexed.diagnostics
            );
            let parsed = parse(&source, &lexed.tokens);
            assert!(
                parsed.unit.is_some(),
                "{}: production parser returned no AST",
                path.display()
            );
            assert!(
                parsed.diagnostics.is_empty(),
                "{}: production parser diagnostics: {:?}",
                path.display(),
                parsed.diagnostics
            );
        }
    }

    fn collect_candle_files(directory: &Path, files: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(directory).expect("read grammar_template directory") {
            let path = entry.expect("read grammar_template entry").path();
            let name = path.file_name().and_then(|value| value.to_str());
            if path.is_dir() {
                // `build/` holds stage scratch output, not source.
                if name == Some("build") {
                    continue;
                }
                collect_candle_files(&path, files);
            } else if path.extension().and_then(|value| value.to_str()) == Some("candle") {
                // Stage drivers read their input from `input.candle`, so a file
                // by that name is a generated dump rather than Candle source.
                if name == Some("input.candle") {
                    continue;
                }
                files.push(path);
            }
        }
    }

    #[test]
    fn parses_all_grammar_templates() {
        let root = repo_dir("../../grammar_template");
        let mut files = Vec::new();
        collect_candle_files(&root, &mut files);
        files.sort();
        assert_eq!(
            files.len(),
            GRAMMAR_TEMPLATE_COUNT,
            "grammar template count changed; review the new/removed templates and update this regression baseline"
        );
        let mut failures = Vec::new();
        for path in files {
            let source = fs::read_to_string(&path).expect("read grammar template");
            let lexed = lex(FileId(0), &source);
            if !lexed.diagnostics.is_empty() {
                failures.push(format!("{}: lex {:?}", path.display(), lexed.diagnostics));
                continue;
            }
            let parsed = parse(&source, &lexed.tokens);
            if !parsed.diagnostics.is_empty() || parsed.unit.is_none() {
                failures.push(format!(
                    "{}: parse {:?}",
                    path.display(),
                    parsed.diagnostics
                ));
            }
        }
        assert!(
            failures.is_empty(),
            "grammar template regressions:
{}",
            failures.join(
                "
"
            )
        );
    }

    #[test]
    fn parses_factorial_program() {
        let result = parse_source(
            "int factorial(int value) { if (value <= 1) { return 1; } return value * factorial(value - 1); } int main() { alias result = factorial(5); print(result); return 0; }",
        );
        assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
        assert_eq!(result.unit.unwrap().declarations.len(), 2);
    }

    #[test]
    fn respects_operator_precedence() {
        let result = parse_source("int main() { alias value = 1 + 2 * 3; return value; }");
        assert!(result.diagnostics.is_empty());
        let Declaration::Function(function) = &result.unit.unwrap().declarations[0] else {
            panic!()
        };
        let Statement::Variable(variable) = &function.body.statements[0] else {
            panic!()
        };
        let Expression::Binary {
            operator: BinaryOperator::Add,
            right,
            ..
        } = variable.initializer.as_ref().unwrap()
        else {
            panic!()
        };
        assert!(matches!(
            right.as_ref(),
            Expression::Binary {
                operator: BinaryOperator::Multiply,
                ..
            }
        ));
    }

    #[test]
    fn power_is_right_associative_and_tighter_than_unary() {
        // 2 ** 3 ** 2 == 2 ** (3 ** 2)
        let result = parse_source("int main() { alias value = 2 ** 3 ** 2; return value; }");
        assert!(result.diagnostics.is_empty());
        let Declaration::Function(function) = &result.unit.unwrap().declarations[0] else {
            panic!()
        };
        let Statement::Variable(variable) = &function.body.statements[0] else {
            panic!()
        };
        let Expression::Binary {
            operator: BinaryOperator::Power,
            right,
            ..
        } = variable.initializer.as_ref().unwrap()
        else {
            panic!("expected outermost **")
        };
        assert!(matches!(
            right.as_ref(),
            Expression::Binary {
                operator: BinaryOperator::Power,
                ..
            }
        ));

        // -2 ** 2 == -(2 ** 2)
        let result = parse_source("int main() { alias value = -2 ** 2; return value; }");
        assert!(result.diagnostics.is_empty());
        let Declaration::Function(function) = &result.unit.unwrap().declarations[0] else {
            panic!()
        };
        let Statement::Variable(variable) = &function.body.statements[0] else {
            panic!()
        };
        let Expression::Unary { operand, .. } = variable.initializer.as_ref().unwrap() else {
            panic!("expected unary negation to bind looser than **")
        };
        assert!(matches!(
            operand.as_ref(),
            Expression::Binary {
                operator: BinaryOperator::Power,
                ..
            }
        ));
    }

    #[test]
    fn parses_floor_divide_token() {
        let result = parse_source("int main() { alias value = 7 ~/ 2; return value; }");
        assert!(result.diagnostics.is_empty());
        let Declaration::Function(function) = &result.unit.unwrap().declarations[0] else {
            panic!()
        };
        let Statement::Variable(variable) = &function.body.statements[0] else {
            panic!()
        };
        assert!(matches!(
            variable.initializer.as_ref().unwrap(),
            Expression::Binary {
                operator: BinaryOperator::FloorDivide,
                ..
            }
        ));
    }

    #[test]
    fn parses_control_flow_and_assignments() {
        let result = parse_source(
            "int main() { int sum = 0; for (alias i = 0; i < 3; i++) { sum += i; } when (sum < 10) { sum++; } if (sum == 10) { return 0; } else { return 1; } }",
        );
        assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    }

    #[test]
    fn recovers_after_bad_statement() {
        let result = parse_source("int main() { alias = 1; alias good = 2; return good; }");
        assert!(!result.diagnostics.is_empty());
        let unit = result.unit.unwrap();
        let function = match &unit.declarations[0] {
            Declaration::Function(value) => value,
            Declaration::Class(_) | Declaration::TypeAlias(_) | Declaration::Extension(_) => {
                panic!()
            }
        };
        assert!(function.body.statements.len() >= 2);
    }

    #[test]
    fn parses_class_fields_constructor_and_methods() {
        let result = parse_source(
            "class Point { final int x; final int y; Point(this.x, this.y); int sum() { return this.x + this.y; } } int main() { alias point = Point(2, 3); print(point.sum()); return 0; }",
        );
        assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
        let unit = result.unit.unwrap();
        let Declaration::Class(class) = &unit.declarations[0] else {
            panic!()
        };
        assert_eq!(class.name.text, "Point");
        assert_eq!(class.fields.len(), 2);
        assert_eq!(class.constructors.len(), 1);
        assert_eq!(class.methods.len(), 1);
    }

    #[test]
    fn parses_ellipsis_and_exception_syntax() {
        let source = r#"
ellipsis class Shape { double area(); }
ellipsis int nativeValue(int input);
int todo() { unimplemented(); return 0; }
int main() { try { throw "failure"; } catch (error) { print(error); } final { print("cleanup"); } return todo(); }
"#;
        let lexed = candle_lexer::lex(candle_source::FileId(0), source);
        let result = parse(source, &lexed.tokens);
        assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
        let unit = result.unit.unwrap();
        assert_eq!(unit.declarations.len(), 4);
        let Declaration::Function(main) = &unit.declarations[3] else {
            panic!("main expected")
        };
        assert!(matches!(
            main.body.statements.first(),
            Some(Statement::Try(_))
        ));
    }

    #[test]
    fn parses_defaults_required_named_arguments_and_lambdas() {
        let source = r#"
int add(int a, int b = 5, required int c) { return a + b + c; }
int main() { alias first = lambda (int value) => value * 2; alias second = lambda (int value) { return value; }; return add(1, c: 2); }
"#;
        let lexed = candle_lexer::lex(candle_source::FileId(0), source);
        let parsed = parse(source, &lexed.tokens);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let unit = parsed.unit.unwrap();
        let Declaration::Function(add) = &unit.declarations[0] else {
            panic!()
        };
        assert!(add.parameters[1].default_value.is_some());
        assert!(add.parameters[2].required);
        let Declaration::Function(main) = &unit.declarations[1] else {
            panic!()
        };
        assert!(
            matches!(&main.body.statements[0], Statement::Variable(value) if matches!(value.initializer, Some(Expression::Lambda { expression_body: true, .. })))
        );
    }

    #[test]
    fn parses_typedef_function_types_and_named_parameter_groups() {
        let source = r#"
typedef VoidFunction = void Function();
typedef IntFunction = int Function(int);
typedef IntList = List<int>;
int outer({required int Function(int) func}) { return func(5); }
int main() { return outer(func: lambda (int value) => value * 2); }
"#;
        let lexed = candle_lexer::lex(candle_source::FileId(0), source);
        let parsed = parse(source, &lexed.tokens);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let unit = parsed.unit.unwrap();
        assert!(matches!(unit.declarations[0], Declaration::TypeAlias(_)));
        let Declaration::Function(outer) = &unit.declarations[3] else {
            panic!()
        };
        assert!(outer.parameters[0].named && outer.parameters[0].required);
        assert_eq!(outer.parameters[0].ty.name.text, "Function");
        let nested_source = "int nested(List<List<int>?>? values) { return 0; }";
        let nested = parse_source(nested_source);
        assert!(nested.diagnostics.is_empty(), "{:?}", nested.diagnostics);
        let Declaration::Function(function) = &nested.unit.unwrap().declarations[0] else {
            panic!()
        };
        let outer = &function.parameters[0].ty;
        assert_eq!(
            &nested_source[outer.span.start as usize..outer.span.end as usize],
            "List<List<int>?>?"
        );
        let inner = &outer.arguments[0];
        assert_eq!(
            &nested_source[inner.span.start as usize..inner.span.end as usize],
            "List<int>?"
        );
    }

    #[test]
    fn parses_annotations_arrow_methods_and_getters() {
        let source = r#"
class Value { final int number; Value(this.number); @deprecated("old") int oldValue() => this.number; @override String toString() => "Value"; @operator bool __eq__(Value other) => other.number == this.number; static int doubled => 42; }
int square(int value) => value * value;
int main() { return square(Value.doubled); }
"#;
        let lexed = candle_lexer::lex(candle_source::FileId(0), source);
        let parsed = parse(source, &lexed.tokens);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let unit = parsed.unit.unwrap();
        let Declaration::Class(class) = &unit.declarations[0] else {
            panic!()
        };
        assert_eq!(class.methods[0].annotations[0].name.text, "deprecated");
        assert!(
            class
                .fields
                .iter()
                .any(|field| field.is_getter && field.name.text == "doubled")
        );
    }

    #[test]
    fn parses_reflect_extensions_and_null_assertions() {
        let source = r#"
reflect int { int square() => this * this; }
reflect List<List<T>> { List<int> shape => [this.length, this[0].length]; }
String requireName(String? name) { return name!; }
int main() { return 0; }
"#;
        let lexed = candle_lexer::lex(candle_source::FileId(0), source);
        let parsed = parse(source, &lexed.tokens);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let unit = parsed.unit.unwrap();
        assert!(matches!(unit.declarations[0], Declaration::Extension(_)));
        let Declaration::Function(function) = &unit.declarations[2] else {
            panic!()
        };
        assert!(
            matches!(&function.body.statements[0], Statement::Return(value) if matches!(value.value, Some(Expression::Postfix { operator: PostfixOperator::NullAssert, .. })))
        );
    }

    #[test]
    fn parses_parallel_signals_and_prefixed_strings() {
        let source = r#"
int main() { String raw = r"raw\n"; String formatted = f"value: {1 + 2}"; parallel { section { signal(ready) { print(raw); } } delay(ready) section { print(formatted); } { print("implicit"); } } return 0; }
"#;
        let lexed = candle_lexer::lex(candle_source::FileId(0), source);
        let parsed = parse(source, &lexed.tokens);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let unit = parsed.unit.unwrap();
        let Declaration::Function(main) = &unit.declarations[0] else {
            panic!()
        };
        let Some(Statement::Parallel(parallel)) = main.body.statements.get(2) else {
            panic!()
        };
        assert_eq!(parallel.sections.len(), 3);
        assert_eq!(parallel.sections[1].delays[0].text, "ready");
        assert!(parallel.sections[2].implicit);
        let Statement::Variable(formatted) = &main.body.statements[1] else {
            panic!("formatted variable expected")
        };
        let Some(Expression::FormattedString { parts, .. }) = formatted.initializer.as_ref() else {
            panic!("formatted string expected")
        };
        let Some(FormattedStringPart::Expression(expression)) = parts
            .iter()
            .find(|part| matches!(part, FormattedStringPart::Expression(_)))
        else {
            panic!("interpolation expression expected")
        };
        let expected_start = source.find("1 + 2").unwrap() as u32;
        assert_eq!(expression.span().start, expected_start);
        assert_eq!(expression.span().end, expected_start + 5);
    }

    #[test]
    fn parses_parallel_for_and_nested_formatted_interpolation() {
        let source = r#"
int main() { parallel for (int i = 0; i < 3; i++) { print(i); } String text = f"value: {identity("ok")}"; return 0; }
"#;
        let lexed = candle_lexer::lex(candle_source::FileId(0), source);
        assert!(lexed.diagnostics.is_empty(), "{:?}", lexed.diagnostics);
        let parsed = parse(source, &lexed.tokens);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let unit = parsed.unit.unwrap();
        let Declaration::Function(main) = &unit.declarations[0] else {
            panic!()
        };
        assert!(matches!(main.body.statements[0], Statement::ParallelFor(_)));
        assert!(matches!(
            &main.body.statements[1],
            Statement::Variable(value)
                if matches!(value.initializer, Some(Expression::FormattedString { .. }))
        ));
    }
    #[test]
    fn parses_map_literals() {
        let parsed = parse_source(
            r#"int main() { Map<int, String> values = {1: "one", 2: "two"}; Map<String, int> empty = {}; return 0; }"#,
        );
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let unit = parsed.unit.unwrap();
        let Declaration::Function(main) = &unit.declarations[0] else {
            panic!()
        };
        assert!(matches!(
            &main.body.statements[0],
            Statement::Variable(value)
                if matches!(
                    &value.initializer,
                    Some(Expression::MapLiteral { entries, .. }) if entries.len() == 2
                )
        ));
        assert!(matches!(
            &main.body.statements[1],
            Statement::Variable(value)
                if matches!(
                    &value.initializer,
                    Some(Expression::MapLiteral { entries, .. }) if entries.is_empty()
                )
        ));
    }

    #[test]
    fn preserves_const_constructor_expression() {
        let parsed = parse_source(
            "int main() { final durationValue = const Duration(seconds: 1); return 0; }",
        );
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let unit = parsed.unit.unwrap();
        let Declaration::Function(main) = &unit.declarations[0] else {
            panic!()
        };
        let Statement::Variable(delay) = &main.body.statements[0] else {
            panic!()
        };
        assert!(matches!(
            &delay.initializer,
            Some(Expression::Const {
                expression,
                ..
            }) if matches!(expression.as_ref(), Expression::Call { .. })
        ));
    }

    #[test]
    fn parses_async_generators_and_for_in() {
        let source = r#"
Future<int> load() async { return await fetch(); }
Iterable<int> values() sync* { yield 1; yield 2; }
Stream<int> events() async* { yield await fetch(); }
Future<int> main() async {
    for (int value in values()) { print(value); }
    await for (int value in events()) { print(value); }
    final callback = lambda (int value) async => await save(value);
    return 0;
}
"#;
        let parsed = parse_source(source);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let unit = parsed.unit.unwrap();
        let Declaration::Function(load) = &unit.declarations[0] else {
            panic!()
        };
        assert_eq!(load.mode, FunctionMode::Async);
        assert!(matches!(
            load.body.statements.first(),
            Some(Statement::Return(ReturnStatement {
                value: Some(Expression::Await { .. }),
                ..
            }))
        ));
        let Declaration::Function(values) = &unit.declarations[1] else {
            panic!()
        };
        assert_eq!(values.mode, FunctionMode::SyncGenerator);
        assert!(matches!(values.body.statements[0], Statement::Yield(_)));
        let Declaration::Function(events) = &unit.declarations[2] else {
            panic!()
        };
        assert_eq!(events.mode, FunctionMode::AsyncGenerator);
        let Declaration::Function(main) = &unit.declarations[3] else {
            panic!()
        };
        assert!(matches!(
            main.body.statements[0],
            Statement::ForEach(ForEachStatement {
                is_async: false,
                ..
            })
        ));
        assert!(matches!(
            main.body.statements[1],
            Statement::ForEach(ForEachStatement { is_async: true, .. })
        ));
        let Statement::Variable(callback) = &main.body.statements[2] else {
            panic!()
        };
        assert!(matches!(
            callback.initializer,
            Some(Expression::Lambda {
                mode: FunctionMode::Async,
                ..
            })
        ));
    }

    #[test]
    fn rejects_thin_arrow_function_syntax() {
        let parsed = parse_source("int value() -> int;");
        assert!(!parsed.diagnostics.is_empty());
    }

    #[test]
    fn rejects_bare_sync_function_modifier() {
        let parsed = parse_source("int value() sync { return 1; }");
        assert!(
            parsed
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == Some("P0160"))
        );
    }
}
