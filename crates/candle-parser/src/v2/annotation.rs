//! Parser V2 annotation parsing.

use candle_ast::Annotation;
use candle_lexer::TokenKind;

use crate::{Parser, join};

pub(super) fn parse(parser: &mut Parser<'_>) -> Option<Vec<Annotation>> {
    let mut values = Vec::new();
    while parser.consume(TokenKind::At) {
        let start = parser.previous().span;
        let name = parser.parse_name("P0133", "expected annotation name")?;
        let mut arguments = Vec::new();
        let mut end = name.span;
        if parser.consume(TokenKind::LeftParen) {
            if !parser.at(TokenKind::RightParen) {
                loop {
                    arguments.push(parser.parse_expression()?);
                    if !parser.consume(TokenKind::Comma) {
                        break;
                    }
                }
            }
            end = parser
                .expect(
                    TokenKind::RightParen,
                    "P0134",
                    "expected `)` after annotation",
                )?
                .span;
        }
        values.push(Annotation {
            name,
            arguments,
            span: join(start, end),
        });
        parser.skip_doc_comments();
    }
    Some(values)
}
