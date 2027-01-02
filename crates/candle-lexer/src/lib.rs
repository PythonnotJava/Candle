//! Candle tokenizer.

use candle_diagnostics::Diagnostic;
use candle_source::{FileId, Span};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenKind {
    // Trivia retained for documentation tooling.
    DocComment,

    Identifier,
    Integer,
    Float,
    String,
    RawString,
    FormattedString,
    Character,

    Alias,
    Assert,
    Async,
    Await,
    Break,
    Catch,
    Class,
    Const,
    Delay,
    Ellipsis,
    Else,
    Except,
    Export,
    False,
    Final,
    For,
    Function,
    If,
    Implement,
    Import,
    In,
    Inherit,
    Lambda,
    Null,
    Parallel,
    Private,
    Public,
    Reflect,
    Required,
    Return,
    Section,
    Signal,
    Static,
    Super,
    Sync,
    This,
    Throw,
    True,
    Try,
    Typedef,
    When,
    Yield,

    LeftParen,
    RightParen,
    LeftBrace,
    RightBrace,
    LeftBracket,
    RightBracket,
    Comma,
    Dot,
    Colon,
    Semicolon,
    At,
    Question,
    QuestionQuestion,
    QuestionQuestionEqual,
    QuestionDot,
    QuestionLeftBracket,

    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Bang,
    Equal,
    Less,
    Greater,
    Ampersand,
    Pipe,
    Caret,
    Tilde,

    PlusPlus,
    MinusMinus,
    PlusEqual,
    MinusEqual,
    StarEqual,
    SlashEqual,
    PercentEqual,
    EqualEqual,
    BangEqual,
    LessEqual,
    GreaterEqual,
    AmpersandAmpersand,
    PipePipe,
    AmpersandEqual,
    PipeEqual,
    CaretEqual,
    ShiftLeft,
    ShiftRight,
    UnsignedShiftRight,
    ShiftLeftEqual,
    ShiftRightEqual,
    UnsignedShiftRightEqual,
    ReservedArrow,
    FatArrow,

    Eof,
    Error,
    Continue,

    // Appended after freeze; existing IDs must never be renumbered.
    StarStar,
    StarStarEqual,
    TildeSlash,
    TildeSlashEqual,
}

impl TokenKind {
    pub fn keyword(text: &str) -> Option<Self> {
        Some(match text {
            "alias" => Self::Alias,
            "assert" => Self::Assert,
            "async" => Self::Async,
            "await" => Self::Await,
            "break" => Self::Break,
            "catch" => Self::Catch,
            "class" => Self::Class,
            "const" => Self::Const,
            "continue" => Self::Continue,
            "delay" => Self::Delay,
            "ellipsis" => Self::Ellipsis,
            "else" => Self::Else,
            "except" => Self::Except,
            "export" => Self::Export,
            "false" => Self::False,
            "final" => Self::Final,
            "for" => Self::For,
            "Function" => Self::Function,
            "if" => Self::If,
            "implement" => Self::Implement,
            "import" => Self::Import,
            "in" => Self::In,
            "inherit" => Self::Inherit,
            "lambda" => Self::Lambda,
            "null" => Self::Null,
            "parallel" => Self::Parallel,
            "private" => Self::Private,
            "public" => Self::Public,
            "reflect" => Self::Reflect,
            "required" => Self::Required,
            "return" => Self::Return,
            "section" => Self::Section,
            "signal" => Self::Signal,
            "static" => Self::Static,
            "super" => Self::Super,
            "sync" => Self::Sync,
            "this" => Self::This,
            "throw" => Self::Throw,
            "true" => Self::True,
            "try" => Self::Try,
            "typedef" => Self::Typedef,
            "when" => Self::When,
            "yield" => Self::Yield,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

#[derive(Debug, Default)]
pub struct LexResult {
    pub tokens: Vec<Token>,
    pub diagnostics: Vec<Diagnostic>,
}

pub fn lex(file: FileId, source: &str) -> LexResult {
    Lexer::new(file, source).run()
}

struct Lexer<'src> {
    file: FileId,
    source: &'src str,
    cursor: usize,
    tokens: Vec<Token>,
    diagnostics: Vec<Diagnostic>,
}

impl<'src> Lexer<'src> {
    fn new(file: FileId, source: &'src str) -> Self {
        Self {
            file,
            source,
            cursor: 0,
            tokens: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    fn run(mut self) -> LexResult {
        while self.cursor < self.source.len() {
            self.skip_whitespace_and_comments();
            if self.cursor >= self.source.len() {
                break;
            }
            self.scan_token();
        }

        let offset = self.cursor as u32;
        self.tokens.push(Token {
            kind: TokenKind::Eof,
            span: Span::empty(self.file, offset),
        });

        LexResult {
            tokens: self.tokens,
            diagnostics: self.diagnostics,
        }
    }

    fn scan_token(&mut self) {
        let start = self.cursor;
        let ch = self.advance_char().expect("cursor is inside source");

        if matches!(ch, 'r' | 'f') && matches!(self.peek_char(), Some('"' | '\'')) {
            let quote = self.advance_char().expect("quoted string prefix");
            if ch == 'r' {
                self.scan_prefixed_quoted(start, quote, true);
            } else {
                self.scan_formatted_quoted(start, quote);
            }
            return;
        }
        if is_identifier_start(ch) {
            self.scan_identifier(start);
            return;
        }
        if ch.is_ascii_digit() {
            self.scan_number(start);
            return;
        }

        match ch {
            '"' | '\'' => self.scan_quoted(start, ch),
            '(' => self.push(TokenKind::LeftParen, start),
            ')' => self.push(TokenKind::RightParen, start),
            '{' => self.push(TokenKind::LeftBrace, start),
            '}' => self.push(TokenKind::RightBrace, start),
            '[' => self.push(TokenKind::LeftBracket, start),
            ']' => self.push(TokenKind::RightBracket, start),
            ',' => self.push(TokenKind::Comma, start),
            '.' => self.push(TokenKind::Dot, start),
            ':' => self.push(TokenKind::Colon, start),
            ';' => self.push(TokenKind::Semicolon, start),
            '@' => self.push(TokenKind::At, start),
            '?' => {
                if self.consume_if('?') {
                    if self.consume_if('=') {
                        self.push(TokenKind::QuestionQuestionEqual, start);
                    } else {
                        self.push(TokenKind::QuestionQuestion, start);
                    }
                } else if self.consume_if('.') {
                    self.push(TokenKind::QuestionDot, start);
                } else if self.consume_if('[') {
                    self.push(TokenKind::QuestionLeftBracket, start);
                } else {
                    self.push(TokenKind::Question, start);
                }
            }
            '+' => self.two_char(
                start,
                '+',
                TokenKind::PlusPlus,
                '=',
                TokenKind::PlusEqual,
                TokenKind::Plus,
            ),
            '-' => {
                if self.consume_if('>') {
                    self.push(TokenKind::ReservedArrow, start);
                } else {
                    self.two_char(
                        start,
                        '-',
                        TokenKind::MinusMinus,
                        '=',
                        TokenKind::MinusEqual,
                        TokenKind::Minus,
                    );
                }
            }
            '*' => {
                if self.consume_if('*') {
                    self.one_or_equal(start, TokenKind::StarStarEqual, TokenKind::StarStar);
                } else {
                    self.one_or_equal(start, TokenKind::StarEqual, TokenKind::Star);
                }
            }
            '%' => self.one_or_equal(start, TokenKind::PercentEqual, TokenKind::Percent),
            '!' => self.one_or_equal(start, TokenKind::BangEqual, TokenKind::Bang),
            '=' => {
                if self.consume_if('>') {
                    self.push(TokenKind::FatArrow, start);
                } else if self.consume_if('=') {
                    self.push(TokenKind::EqualEqual, start);
                } else {
                    self.push(TokenKind::Equal, start);
                }
            }
            '<' => {
                if self.consume_if('<') {
                    if self.consume_if('=') {
                        self.push(TokenKind::ShiftLeftEqual, start);
                    } else {
                        self.push(TokenKind::ShiftLeft, start);
                    }
                } else {
                    self.one_or_equal(start, TokenKind::LessEqual, TokenKind::Less);
                }
            }
            '>' => {
                if self.consume_if('>') {
                    if self.consume_if('>') {
                        if self.consume_if('=') {
                            self.push(TokenKind::UnsignedShiftRightEqual, start);
                        } else {
                            self.push(TokenKind::UnsignedShiftRight, start);
                        }
                    } else if self.consume_if('=') {
                        self.push(TokenKind::ShiftRightEqual, start);
                    } else {
                        self.push(TokenKind::ShiftRight, start);
                    }
                } else {
                    self.one_or_equal(start, TokenKind::GreaterEqual, TokenKind::Greater);
                }
            }
            '&' => {
                if self.consume_if('&') {
                    self.push(TokenKind::AmpersandAmpersand, start);
                } else if self.consume_if('=') {
                    self.push(TokenKind::AmpersandEqual, start);
                } else {
                    self.push(TokenKind::Ampersand, start);
                }
            }
            '|' => {
                if self.consume_if('|') {
                    self.push(TokenKind::PipePipe, start);
                } else if self.consume_if('=') {
                    self.push(TokenKind::PipeEqual, start);
                } else {
                    self.push(TokenKind::Pipe, start);
                }
            }
            '^' => self.one_or_equal(start, TokenKind::CaretEqual, TokenKind::Caret),
            '~' => {
                if self.consume_if('/') {
                    self.one_or_equal(start, TokenKind::TildeSlashEqual, TokenKind::TildeSlash);
                } else {
                    self.push(TokenKind::Tilde, start);
                }
            }
            '/' => self.one_or_equal(start, TokenKind::SlashEqual, TokenKind::Slash),
            _ => {
                let span = self.span(start);
                self.tokens.push(Token {
                    kind: TokenKind::Error,
                    span,
                });
                self.diagnostics.push(Diagnostic::error(
                    "L0001",
                    span,
                    format!("unexpected character `{ch}`"),
                ));
            }
        }
    }

    fn skip_whitespace_and_comments(&mut self) {
        loop {
            while self.peek_char().is_some_and(char::is_whitespace) {
                self.advance_char();
            }

            if self.remaining().starts_with("///") {
                let start = self.cursor;
                while self.peek_char().is_some_and(|ch| ch != '\n') {
                    self.advance_char();
                }
                self.tokens.push(Token {
                    kind: TokenKind::DocComment,
                    span: self.span(start),
                });
                continue;
            }

            if self.remaining().starts_with("//") {
                while self.peek_char().is_some_and(|ch| ch != '\n') {
                    self.advance_char();
                }
                continue;
            }

            break;
        }
    }

    fn scan_identifier(&mut self, start: usize) {
        while self.peek_char().is_some_and(is_identifier_continue) {
            self.advance_char();
        }
        let text = &self.source[start..self.cursor];
        self.tokens.push(Token {
            kind: TokenKind::keyword(text).unwrap_or(TokenKind::Identifier),
            span: self.span(start),
        });
    }

    fn scan_decimal_digits(&mut self) {
        while self
            .peek_char()
            .is_some_and(|ch| ch.is_ascii_digit() || ch == '_')
        {
            self.advance_char();
        }
    }

    fn scan_number(&mut self, start: usize) {
        self.scan_decimal_digits();
        let mut kind = TokenKind::Integer;
        if self.peek_char() == Some('.')
            && self.peek_next_char().is_some_and(|ch| ch.is_ascii_digit())
        {
            kind = TokenKind::Float;
            self.advance_char();
            self.scan_decimal_digits();
        }

        if matches!(self.peek_char(), Some('e' | 'E')) {
            let mantissa = self.span(start);
            self.advance_char();
            if matches!(self.peek_char(), Some('+' | '-')) {
                self.advance_char();
            }
            let digits = self.cursor;
            self.scan_decimal_digits();
            let literal = &self.source.as_bytes()[start..self.cursor];
            if self.cursor == digits || literal[digits - start..].iter().all(|&b| b == b'_') {
                self.diagnostics.push(Diagnostic::error(
                    "L0003",
                    self.span(start),
                    "expected decimal digits after floating-point exponent marker or sign",
                ));
                // Consume the broken exponent but give the parser only the
                // mantissa, avoiding a second conversion error on the same span.
                self.tokens.push(Token { kind: TokenKind::Float, span: mantissa });
                return;
            }
            kind = TokenKind::Float;
            if literal.ends_with(b"_")
                || literal.windows(3).any(|w| {
                    w[1] == b'_' && !(w[0].is_ascii_digit() && w[2].is_ascii_digit())
                })
            {
                self.diagnostics.push(Diagnostic::error(
                    "L0003",
                    self.span(start),
                    "digit separators must occur between decimal digits",
                ));
            }
        }

        self.tokens.push(Token {
            kind,
            span: self.span(start),
        });
    }

    fn scan_prefixed_quoted(&mut self, start: usize, quote: char, raw: bool) {
        let mut terminated = false;
        while let Some(ch) = self.advance_char() {
            if !raw && ch == '\\' {
                self.advance_char();
                continue;
            }
            if ch == quote {
                terminated = true;
                break;
            }
            if matches!(ch, '\n' | '\r') {
                break;
            }
        }
        let span = self.span(start);
        self.tokens.push(Token {
            kind: if raw {
                TokenKind::RawString
            } else {
                TokenKind::FormattedString
            },
            span,
        });
        if !terminated {
            self.diagnostics.push(Diagnostic::error(
                "L0002",
                span,
                "unterminated prefixed string literal",
            ));
        }
    }

    fn scan_formatted_quoted(&mut self, start: usize, quote: char) {
        let mut terminated = false;
        let mut interpolation_depth = 0usize;
        let mut interpolation_quote = None;
        let mut escaped = false;
        while let Some(ch) = self.advance_char() {
            if let Some(inner_quote) = interpolation_quote {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == inner_quote {
                    interpolation_quote = None;
                }
                continue;
            }
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' {
                escaped = true;
                continue;
            }
            if interpolation_depth > 0 {
                match ch {
                    '\'' | '"' => interpolation_quote = Some(ch),
                    '{' => interpolation_depth += 1,
                    '}' => interpolation_depth -= 1,
                    '\n' | '\r' => break,
                    _ => {}
                }
                continue;
            }
            match ch {
                '{' => interpolation_depth = 1,
                current if current == quote => {
                    terminated = true;
                    break;
                }
                '\n' | '\r' => break,
                _ => {}
            }
        }
        let span = self.span(start);
        self.tokens.push(Token {
            kind: TokenKind::FormattedString,
            span,
        });
        if !terminated || interpolation_depth != 0 || interpolation_quote.is_some() {
            self.diagnostics.push(Diagnostic::error(
                "L0002",
                span,
                "unterminated formatted string literal",
            ));
        }
    }

    fn scan_quoted(&mut self, start: usize, quote: char) {
        let mut terminated = false;
        while let Some(ch) = self.advance_char() {
            match ch {
                '\\' => {
                    self.advance_char();
                }
                current if current == quote => {
                    terminated = true;
                    break;
                }
                '\n' | '\r' => break,
                _ => {}
            }
        }

        let kind = if quote == '\'' {
            TokenKind::Character
        } else {
            TokenKind::String
        };
        let span = self.span(start);
        self.tokens.push(Token { kind, span });
        if !terminated {
            self.diagnostics.push(Diagnostic::error(
                "L0002",
                span,
                if quote == '\'' {
                    "unterminated character literal"
                } else {
                    "unterminated string literal"
                },
            ));
        }
    }

    fn one_or_equal(&mut self, start: usize, equal: TokenKind, plain: TokenKind) {
        let kind = if self.consume_if('=') { equal } else { plain };
        self.push(kind, start);
    }

    fn two_char(
        &mut self,
        start: usize,
        first: char,
        first_kind: TokenKind,
        second: char,
        second_kind: TokenKind,
        plain: TokenKind,
    ) {
        let kind = if self.consume_if(first) {
            first_kind
        } else if self.consume_if(second) {
            second_kind
        } else {
            plain
        };
        self.push(kind, start);
    }

    fn push(&mut self, kind: TokenKind, start: usize) {
        self.tokens.push(Token {
            kind,
            span: self.span(start),
        });
    }

    fn span(&self, start: usize) -> Span {
        Span::new(self.file, start as u32, self.cursor as u32)
    }

    fn remaining(&self) -> &'src str {
        &self.source[self.cursor..]
    }

    fn peek_char(&self) -> Option<char> {
        self.remaining().chars().next()
    }

    fn peek_next_char(&self) -> Option<char> {
        let mut chars = self.remaining().chars();
        chars.next()?;
        chars.next()
    }

    fn advance_char(&mut self) -> Option<char> {
        let ch = self.peek_char()?;
        self.cursor += ch.len_utf8();
        Some(ch)
    }

    fn consume_if(&mut self, expected: char) -> bool {
        if self.peek_char() == Some(expected) {
            self.advance_char();
            true
        } else {
            false
        }
    }
}

fn is_identifier_start(ch: char) -> bool {
    ch == '_' || ch.is_alphabetic()
}

fn is_identifier_continue(ch: char) -> bool {
    ch == '_' || ch.is_alphanumeric()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(source: &str) -> Vec<TokenKind> {
        lex(FileId(0), source)
            .tokens
            .into_iter()
            .map(|token| token.kind)
            .collect()
    }

    #[test]
    fn scientific_literals_include_only_the_exponent_sign() {
        use TokenKind::*;
        assert_eq!(
            kinds("1e100 2E+3-1.2e-6 + 1_000.0_1E1_0 7.exp()"),
            vec![Float, Float, Minus, Float, Plus, Float, Integer, Dot, Identifier,
                 LeftParen, RightParen, Eof]
        );
    }

    #[test]
    fn malformed_exponents_are_diagnosed() {
        for source in ["1e", "2E-", "1e+", "1_e2", "1e_2", "4.0E+_1", "2e3_", "9e1__2"] {
            let tokens = lex(FileId(0), source);
            assert_eq!(tokens.diagnostics.len(), 1, "{source}");
            assert_eq!(tokens.diagnostics[0].code, Some("L0003"));
        }
    }

    #[test]
    fn lexes_mvp_program() {
        assert_eq!(
            kinds("int main() { alias value = 10 + 20; return value; }"),
            vec![
                TokenKind::Identifier,
                TokenKind::Identifier,
                TokenKind::LeftParen,
                TokenKind::RightParen,
                TokenKind::LeftBrace,
                TokenKind::Alias,
                TokenKind::Identifier,
                TokenKind::Equal,
                TokenKind::Integer,
                TokenKind::Plus,
                TokenKind::Integer,
                TokenKind::Semicolon,
                TokenKind::Return,
                TokenKind::Identifier,
                TokenKind::Semicolon,
                TokenKind::RightBrace,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn recognizes_all_declared_keywords() {
        let source = "alias assert async await break catch class const continue delay ellipsis else except export false final for Function if implement import in inherit lambda null parallel private public reflect required return section signal static super sync this throw true try typedef when yield";
        let result = lex(FileId(0), source);
        assert!(result.diagnostics.is_empty());
        assert!(
            result
                .tokens
                .iter()
                .take(result.tokens.len() - 1)
                .all(|token| token.kind != TokenKind::Identifier)
        );
    }

    #[test]
    fn keeps_doc_comments_and_skips_regular_comments() {
        assert_eq!(
            kinds("// hidden\n/// visible\nalias"),
            vec![TokenKind::DocComment, TokenKind::Alias, TokenKind::Eof]
        );
    }

    #[test]
    fn reports_bad_characters_without_stopping() {
        let result = lex(FileId(0), "alias x = `; alias y = 1;");
        assert_eq!(result.diagnostics.len(), 1);
        assert!(
            result
                .tokens
                .iter()
                .any(|token| token.kind == TokenKind::Error)
        );
        assert_eq!(result.tokens.last().unwrap().kind, TokenKind::Eof);
    }

    #[test]
    fn preserves_reserved_thin_arrow_token_abi() {
        let result = lex(FileId(0), "->");
        assert!(result.diagnostics.is_empty());
        assert_eq!(
            result
                .tokens
                .iter()
                .map(|token| token.kind)
                .collect::<Vec<_>>(),
            vec![TokenKind::ReservedArrow, TokenKind::Eof]
        );
    }

    #[test]
    fn lexes_raw_and_formatted_string_prefixes() {
        let source = r#"r"raw\n" f"value: {1 + 2}""#;
        let result = lex(FileId(0), source);
        assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
        assert_eq!(result.tokens[0].kind, TokenKind::RawString);
        assert_eq!(result.tokens[1].kind, TokenKind::FormattedString);
    }
}
