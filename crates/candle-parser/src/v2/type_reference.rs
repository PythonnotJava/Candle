//! Parser V2 type-reference parsing.

use candle_ast::{Name, TypeRef};
use candle_lexer::{Token, TokenKind};
use candle_source::Span;

use crate::{Parser, join};

pub(super) fn parse(parser: &mut Parser<'_>) -> Option<TypeRef> {
    if parser.consume(TokenKind::Function) {
        let token = parser.previous();
        parser.expect(
            TokenKind::LeftParen,
            "P0129",
            "expected `(` after `Function`",
        )?;
        let arguments = parse_function_arguments(parser)?;
        let end = parser
            .expect(
                TokenKind::RightParen,
                "P0130",
                "expected `)` after function parameter types",
            )?
            .span;
        // `Function(...)` 之后可以跟 `?`：`void Function()?` 就是可空函数值
        // （GUI 的 `onClick` 字段要能存 null）。之前这里直接 return，
        // `?` 没被消费，后面的字段名解析就报 P0093 expected member name。
        let mut span = join(token.span, end);
        let nullable = if parser.consume(TokenKind::Question) {
            span = join(span, parser.previous().span);
            true
        } else {
            false
        };
        return Some(TypeRef {
            name: Name {
                text: "Function".into(),
                span: token.span,
            },
            arguments,
            nullable,
            span,
        });
    }

    let name = parser.parse_name("P0001", "expected type name")?;
    if parser.consume(TokenKind::Function) {
        parser.expect(
            TokenKind::LeftParen,
            "P0129",
            "expected `(` after `Function`",
        )?;
        let mut arguments = vec![TypeRef {
            name: name.clone(),
            arguments: vec![],
            nullable: false,
            span: name.span,
        }];
        arguments.extend(parse_function_arguments(parser)?);
        let end = parser
            .expect(
                TokenKind::RightParen,
                "P0130",
                "expected `)` after function parameter types",
            )?
            .span;
        let mut span = join(name.span, end);
        let nullable = if parser.consume(TokenKind::Question) {
            span = join(span, parser.previous().span);
            true
        } else {
            false
        };
        return Some(TypeRef {
            name: Name {
                text: "Function".into(),
                span: name.span,
            },
            arguments,
            nullable,
            span,
        });
    }

    let arguments = parse_arguments(parser)?;
    let mut span = arguments
        .last()
        .map(|value| join(name.span, value.span))
        .unwrap_or(name.span);
    let nullable = if parser.consume(TokenKind::Question) {
        span = join(span, parser.previous().span);
        true
    } else {
        false
    };
    Some(TypeRef {
        name,
        arguments,
        nullable,
        span,
    })
}

fn parse_function_arguments(parser: &mut Parser<'_>) -> Option<Vec<TypeRef>> {
    let mut arguments = Vec::new();
    if !parser.at(TokenKind::RightParen) {
        loop {
            arguments.push(parse(parser)?);
            if !parser.consume(TokenKind::Comma) {
                break;
            }
        }
    }
    Some(arguments)
}

pub(super) fn parse_arguments(parser: &mut Parser<'_>) -> Option<Vec<TypeRef>> {
    if !parser.consume(TokenKind::Less) {
        return Some(Vec::new());
    }
    let mut arguments = Vec::new();
    loop {
        arguments.push(parse(parser)?);
        if !parser.consume(TokenKind::Comma) {
            break;
        }
    }
    consume_generic_closer(parser)?;
    Some(arguments)
}

fn consume_generic_closer(parser: &mut Parser<'_>) -> Option<()> {
    if parser.at(TokenKind::Greater) {
        parser.advance();
        return Some(());
    }
    if matches!(
        parser.current().kind,
        TokenKind::ShiftRight | TokenKind::UnsignedShiftRight
    ) {
        let token = parser.current();
        let start = token.span.start;
        let remaining = match token.kind {
            TokenKind::ShiftRight => TokenKind::Greater,
            TokenKind::UnsignedShiftRight => TokenKind::ShiftRight,
            _ => unreachable!(),
        };
        parser.tokens = Box::leak(
            parser
                .tokens
                .iter()
                .cloned()
                .enumerate()
                .flat_map(|(index, value)| {
                    if index == parser.cursor {
                        vec![
                            Token {
                                kind: TokenKind::Greater,
                                span: Span::new(token.span.file, start, start + 1),
                            },
                            Token {
                                kind: remaining,
                                span: Span::new(token.span.file, start + 1, token.span.end),
                            },
                        ]
                    } else {
                        vec![value]
                    }
                })
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        );
        parser.advance();
        return Some(());
    }
    parser.expect(
        TokenKind::Greater,
        "P0104",
        "expected `>` after type arguments",
    )?;
    Some(())
}
