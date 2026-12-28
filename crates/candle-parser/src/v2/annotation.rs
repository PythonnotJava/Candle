//! Parser V2 annotation parsing.

use candle_ast::{Annotation, Expression};
use candle_lexer::TokenKind;

use crate::{Parser, join};

pub(super) fn parse(
    parser: &mut Parser<'_>,
    docs: &mut Option<candle_source::Span>,
) -> Option<Vec<Annotation>> {
    let mut values = Vec::new();
    while parser.consume(TokenKind::At) {
        let start = parser.previous().span;
        let name = parser.parse_name("P0133", "expected annotation name")?;
        let mut arguments = Vec::new();
        let mut end = name.span;
        if parser.consume(TokenKind::LeftParen) {
            if !parser.at(TokenKind::RightParen) {
                loop {
                    if parser.at(TokenKind::Identifier) && parser.peek_kind(1) == TokenKind::Colon {
                        let name = parser.parse_name("P0122", "expected named argument")?;
                        parser.advance();
                        let value = parser.parse_expression()?;
                        arguments.push(Expression::NamedArgument {
                            span: join(name.span, value.span()), name, value: Box::new(value),
                        });
                    } else {
                        arguments.push(parser.parse_expression()?);
                    }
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
        if parser.at(TokenKind::DocComment) {
            *docs = parser.take_docs();
        }
    }
    Some(values)
}
