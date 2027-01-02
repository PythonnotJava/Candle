//! Parser V2 Pratt expression parser.
//!
//! This module owns expression precedence, prefix forms, postfix forms, calls,
//! indexing, assignments, literals, lambdas, and formatted-string interpolation.

use std::ops::{Deref, DerefMut};

use candle_ast::*;
use candle_diagnostics::Diagnostic;
use candle_lexer::{Token, TokenKind};
use candle_source::Span;

use crate::{
    FormatFragment, Parser, assignment_operator, binary_operator, decode_string, join,
    postfix_operator, split_formatted_string,
};

pub(super) fn parse(parser: &mut Parser<'_>) -> Option<Expression> {
    ExpressionParser { parser }.parse_expression()
}

struct ExpressionParser<'parser, 'source> {
    parser: &'parser mut Parser<'source>,
}

impl<'parser, 'source> Deref for ExpressionParser<'parser, 'source> {
    type Target = Parser<'source>;

    fn deref(&self) -> &Self::Target {
        self.parser
    }
}

impl DerefMut for ExpressionParser<'_, '_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.parser
    }
}

impl ExpressionParser<'_, '_> {
    fn parse_expression(&mut self) -> Option<Expression> {
        self.parse_precedence(1)
    }

    fn parse_precedence(&mut self, min_precedence: u8) -> Option<Expression> {
        let mut left = self.parse_prefix()?;
        loop {
            if self.at(TokenKind::Less) {
                if 12 < min_precedence {
                    break;
                }
                if let Some(applied) = self.try_finish_type_apply(left.clone()) {
                    left = applied;
                    continue;
                }
            }
            if self.at(TokenKind::LeftBracket) {
                if 12 < min_precedence {
                    break;
                }
                self.advance();
                let index = self.parse_expression()?;
                let right =
                    self.expect(TokenKind::RightBracket, "P0081", "expected `]` after index")?;
                let span = join(left.span(), right.span);
                left = Expression::Index {
                    object: Box::new(left),
                    index: Box::new(index),
                    span,
                };
                continue;
            }
            if self.at(TokenKind::QuestionLeftBracket) {
                if 12 < min_precedence {
                    break;
                }
                self.advance();
                let index = self.parse_expression()?;
                let right = self.expect(
                    TokenKind::RightBracket,
                    "P0133",
                    "expected `]` after safe index",
                )?;
                let span = join(left.span(), right.span);
                left = Expression::SafeIndex {
                    object: Box::new(left),
                    index: Box::new(index),
                    span,
                };
                continue;
            }
            if self.at(TokenKind::Dot) {
                if 12 < min_precedence {
                    break;
                }
                self.advance();
                let member = self.parse_name("P0080", "expected member name after `.`")?;
                let span = join(left.span(), member.span);
                left = Expression::Member {
                    object: Box::new(left),
                    member,
                    span,
                };
                continue;
            }
            if self.at(TokenKind::QuestionDot) {
                if 12 < min_precedence {
                    break;
                }
                self.advance();
                let member = self.parse_name("P0131", "expected member name after `?.`")?;
                let span = join(left.span(), member.span);
                left = Expression::SafeMember {
                    object: Box::new(left),
                    member,
                    span,
                };
                continue;
            }
            if self.at(TokenKind::LeftParen) {
                if 12 < min_precedence {
                    break;
                }
                left = self.finish_call(left)?;
                continue;
            }
            if let Some(operator) = postfix_operator(self.current().kind) {
                if 12 < min_precedence {
                    break;
                }
                let token = self.advance();
                let span = join(left.span(), token.span);
                left = Expression::Postfix {
                    operand: Box::new(left),
                    operator,
                    span,
                };
                continue;
            }
            if self.at(TokenKind::Assert) {
                let precedence = 2;
                if precedence < min_precedence {
                    break;
                }
                self.advance();
                let target = self.parse_type()?;
                let span = join(left.span(), target.span);
                left = Expression::TypeAssert {
                    expression: Box::new(left),
                    target,
                    span,
                };
                continue;
            }
            if self.at(TokenKind::QuestionQuestion) {
                let precedence = 2;
                if precedence < min_precedence {
                    break;
                }
                self.advance();
                let right = self.parse_precedence(precedence)?;
                let span = join(left.span(), right.span());
                left = Expression::NullCoalesce {
                    left: Box::new(left),
                    right: Box::new(right),
                    span,
                };
                continue;
            }
            if self.at(TokenKind::Question) {
                let precedence = 1;
                if precedence < min_precedence {
                    break;
                }
                self.advance();
                let then_expression = self.parse_expression()?;
                self.expect(
                    TokenKind::Colon,
                    "P0132",
                    "expected `:` in conditional expression",
                )?;
                let else_expression = self.parse_precedence(precedence)?;
                let span = join(left.span(), else_expression.span());
                left = Expression::Conditional {
                    condition: Box::new(left),
                    then_expression: Box::new(then_expression),
                    else_expression: Box::new(else_expression),
                    span,
                };
                continue;
            }
            if let Some(operator) = assignment_operator(self.current().kind) {
                let precedence = 1;
                if precedence < min_precedence {
                    break;
                }
                self.advance();
                let right = self.parse_precedence(precedence)?;
                let span = join(left.span(), right.span());
                left = Expression::Assignment {
                    target: Box::new(left),
                    operator,
                    value: Box::new(right),
                    span,
                };
                continue;
            }
            // Membership has the same precedence as relational comparison.
            // Use the ordinary contains method (including its operator fallback).
            if self.at(TokenKind::In) {
                if min_precedence > 8 {
                    break;
                }
                let member_span = self.current().span;
                self.advance();
                let receiver = self.parse_precedence(9)?;
                let span = join(left.span(), receiver.span());
                left = Expression::Call {
                    callee: Box::new(Expression::Member {
                        object: Box::new(receiver),
                        member: Name {
                            text: "contains".into(),
                            span: member_span,
                        },
                        span,
                    }),
                    arguments: vec![left],
                    span,
                };
                continue;
            }
            let Some((operator, precedence)) = binary_operator(self.current().kind) else {
                break;
            };
            if precedence < min_precedence {
                break;
            }
            self.advance();
            // `**` is the only right-associative operator: 2 ** 3 ** 2 == 2 ** (3 ** 2).
            let next_min = if operator == BinaryOperator::Power {
                precedence
            } else {
                precedence + 1
            };
            let right = self.parse_precedence(next_min)?;
            let span = join(left.span(), right.span());
            left = Expression::Binary {
                left: Box::new(left),
                operator,
                right: Box::new(right),
                span,
            };
        }
        Some(left)
    }

    fn parse_prefix(&mut self) -> Option<Expression> {
        let token = self.advance();
        match token.kind {
            TokenKind::Integer => self.integer_literal(token),
            TokenKind::Float => self.float_literal(token),
            TokenKind::String => Some(Expression::String {
                value: decode_string(self.text(token.span)),
                span: token.span,
            }),
            TokenKind::RawString => {
                let text = self.text(token.span);
                Some(Expression::String {
                    value: text[2..text.len() - 1].to_owned(),
                    span: token.span,
                })
            }
            TokenKind::FormattedString => self.formatted_string_literal(token),
            TokenKind::Character => self.character_literal(token),
            TokenKind::True => Some(Expression::Bool {
                value: true,
                span: token.span,
            }),
            TokenKind::False => Some(Expression::Bool {
                value: false,
                span: token.span,
            }),
            TokenKind::Null => Some(Expression::Null { span: token.span }),
            // `const` on a construction/call expression is a compile-time
            // evaluation marker. Semantic analysis validates the wrapped expression.
            TokenKind::Const => {
                let expression = self.parse_precedence(12)?;
                let span = join(token.span, expression.span());
                Some(Expression::Const {
                    expression: Box::new(expression),
                    span,
                })
            }
            TokenKind::This => Some(Expression::Name(Name {
                text: "this".into(),
                span: token.span,
            })),
            TokenKind::Super => Some(Expression::Name(Name {
                text: "super".into(),
                span: token.span,
            })),
            TokenKind::Lambda => self.parse_lambda(token.span),
            TokenKind::Await => {
                let expression = self.parse_precedence(12)?;
                let span = join(token.span, expression.span());
                Some(Expression::Await {
                    expression: Box::new(expression),
                    span,
                })
            }
            TokenKind::Identifier => Some(Expression::Name(Name {
                text: self.text(token.span).to_owned(),
                span: token.span,
            })),
            TokenKind::LeftBrace => {
                let mut entries = Vec::new();
                if !self.at(TokenKind::RightBrace) {
                    loop {
                        let key = self.parse_expression()?;
                        self.expect(TokenKind::Colon, "P0162", "expected `:` after map key")?;
                        let value = self.parse_expression()?;
                        entries.push((key, value));
                        if !self.consume(TokenKind::Comma) {
                            break;
                        }
                        if self.at(TokenKind::RightBrace) {
                            break;
                        }
                    }
                }
                let right = self.expect(
                    TokenKind::RightBrace,
                    "P0163",
                    "expected `}` after map literal",
                )?;
                Some(Expression::MapLiteral {
                    entries,
                    key_type: None,
                    value_type: None,
                    span: join(token.span, right.span),
                })
            }
            TokenKind::LeftBracket => {
                let mut elements = Vec::new();
                if !self.at(TokenKind::RightBracket) {
                    loop {
                        elements.push(self.parse_expression()?);
                        if !self.consume(TokenKind::Comma) {
                            break;
                        }
                        if self.at(TokenKind::RightBracket) {
                            break;
                        }
                    }
                }
                let right = self.expect(
                    TokenKind::RightBracket,
                    "P0082",
                    "expected `]` after list literal",
                )?;
                Some(Expression::ListLiteral {
                    elements,
                    span: join(token.span, right.span),
                })
            }
            TokenKind::LeftParen => {
                let expression = self.parse_expression()?;
                let right = self.expect(
                    TokenKind::RightParen,
                    "P0050",
                    "expected `)` after expression",
                )?;
                Some(Expression::Group {
                    span: join(token.span, right.span),
                    expression: Box::new(expression),
                })
            }
            TokenKind::Bang
            | TokenKind::Tilde
            | TokenKind::Minus
            | TokenKind::Plus
            | TokenKind::PlusPlus
            | TokenKind::MinusMinus => {
                let operator = match token.kind {
                    TokenKind::Bang => UnaryOperator::Not,
                    TokenKind::Tilde => UnaryOperator::BitwiseNot,
                    TokenKind::Minus => UnaryOperator::Negate,
                    TokenKind::Plus => UnaryOperator::Positive,
                    TokenKind::PlusPlus => UnaryOperator::PreIncrement,
                    TokenKind::MinusMinus => UnaryOperator::PreDecrement,
                    _ => unreachable!(),
                };
                let operand = self.parse_precedence(12)?;
                let span = join(token.span, operand.span());
                Some(Expression::Unary {
                    operator,
                    operand: Box::new(operand),
                    span,
                })
            }
            _ => {
                self.diagnostics.push(Diagnostic::error(
                    "P0051",
                    token.span,
                    "expected expression",
                ));
                None
            }
        }
    }

    fn try_finish_type_apply(&mut self, callee: Expression) -> Option<Expression> {
        if !matches!(callee, Expression::Name(_) | Expression::Member { .. }) {
            return None;
        }
        let saved_cursor = self.cursor;
        let saved_diagnostics = self.diagnostics.len();
        let Some(arguments) = self.parse_type_arguments() else {
            self.cursor = saved_cursor;
            self.diagnostics.truncate(saved_diagnostics);
            return None;
        };
        // `Type(args)` is a constructor / generic call; `Type.` is a static member
        // access on a generic type, e.g. `Array<float>._allocate(shape, 1)`.
        if arguments.is_empty() || !(self.at(TokenKind::LeftParen) || self.at(TokenKind::Dot)) {
            self.cursor = saved_cursor;
            self.diagnostics.truncate(saved_diagnostics);
            return None;
        }
        let end = arguments.last().expect("non-empty type arguments").span;
        Some(Expression::TypeApply {
            span: join(callee.span(), end),
            callee: Box::new(callee),
            arguments,
        })
    }

    fn formatted_string_literal(&mut self, token: Token) -> Option<Expression> {
        let text = self.text(token.span);
        let inner = &text[2..text.len() - 1];
        let fragments = match split_formatted_string(inner) {
            Ok(value) => value,
            Err(message) => {
                self.diagnostics
                    .push(Diagnostic::error("P0150", token.span, message));
                return None;
            }
        };
        let mut parts = Vec::new();
        for fragment in fragments {
            match fragment {
                FormatFragment::Text(value) => {
                    if !value.is_empty() {
                        parts.push(FormattedStringPart::Text(value));
                    }
                }
                FormatFragment::Expression { source, offset } => {
                    let absolute_offset = token.span.start as usize + 2 + offset;
                    let nested_source = format!("{}{}", " ".repeat(absolute_offset), source);
                    let lexed = candle_lexer::lex(token.span.file, &nested_source);
                    let mut nested = Parser::new(&nested_source, &lexed.tokens);
                    let Some(mut expression) = nested.parse_expression() else {
                        self.diagnostics.extend(lexed.diagnostics);
                        self.diagnostics.extend(nested.diagnostics);
                        return None;
                    };
                    // Format text belongs to the class. Punctuation in that
                    // text does not have to be a valid Candle source token.
                    let spec_start = nested
                        .at(TokenKind::Colon)
                        .then(|| nested.current().span.end);
                    nested.diagnostics.extend(
                        lexed.diagnostics.into_iter().filter(|d| {
                            spec_start.is_none_or(|start| d.primary.span.start < start)
                        }),
                    );
                    // A colon left after parsing a complete expression begins
                    // its format specifier. Conditional colons are consumed by
                    // the nested parser and never reach this branch.
                    if nested.at(TokenKind::Colon) {
                        let colon = nested.current().span;
                        let spec = nested_source[colon.end as usize..].to_owned();
                        let span = expression.span();
                        expression = Expression::Call {
                            callee: Box::new(Expression::Name(Name {
                                text: magic::FORMAT_INTERPOLATION.into(),
                                span: colon,
                            })),
                            arguments: vec![
                                expression,
                                Expression::String {
                                    value: spec,
                                    span: colon,
                                },
                            ],
                            span,
                        };
                    } else if !nested.at(TokenKind::Eof) {
                        nested.diagnostics.push(Diagnostic::error(
                            "P0151",
                            nested.current().span,
                            "unexpected token in formatted string interpolation",
                        ));
                    }
                    if !nested.diagnostics.is_empty() {
                        self.diagnostics.extend(nested.diagnostics);
                        return None;
                    }
                    self.documentation.extend(nested.documentation);
                    parts.push(FormattedStringPart::Expression(expression));
                }
            }
        }
        Some(Expression::FormattedString {
            parts,
            span: token.span,
        })
    }

    fn parse_lambda(&mut self, start: Span) -> Option<Expression> {
        self.expect(TokenKind::LeftParen, "P0123", "expected `(` after `lambda`")?;
        let mut parameters = Vec::new();
        if !self.at(TokenKind::RightParen) {
            loop {
                let docs = self.take_docs();
                let begin = self.current().span;
                let ty = self.parse_type()?;
                let name = self.parse_name("P0124", "expected lambda parameter")?;
                self.attach_docs(docs, name.span);
                parameters.push(Parameter {
                    ty,
                    name: name.clone(),
                    required: false,
                    named: false,
                    default_value: None,
                    span: join(begin, name.span),
                });
                if !self.consume(TokenKind::Comma) {
                    break;
                }
            }
        }
        self.expect(
            TokenKind::RightParen,
            "P0125",
            "expected `)` after lambda parameters",
        )?;
        let mode = self.parse_function_mode()?;
        if self.consume(TokenKind::FatArrow) {
            let expression = self.parse_expression()?;
            let end = expression.span();
            let body = Block {
                statements: vec![Statement::Return(ReturnStatement {
                    value: Some(expression),
                    span: end,
                })],
                span: end,
            };
            Some(Expression::Lambda {
                mode,
                parameters,
                body,
                expression_body: true,
                local_name: None,
                local_type: None,
                span: join(start, end),
            })
        } else {
            let body = self.parse_block()?;
            let end = body.span;
            Some(Expression::Lambda {
                mode,
                parameters,
                body,
                expression_body: false,
                local_name: None,
                local_type: None,
                span: join(start, end),
            })
        }
    }

    fn finish_call(&mut self, callee: Expression) -> Option<Expression> {
        self.advance();
        let mut arguments = Vec::new();
        if !self.at(TokenKind::RightParen) {
            loop {
                if self.at(TokenKind::Identifier) && self.peek_kind(1) == TokenKind::Colon {
                    let name = self.parse_name("P0122", "expected named argument")?;
                    self.advance();
                    let value = self.parse_expression()?;
                    arguments.push(Expression::NamedArgument {
                        span: join(name.span, value.span()),
                        name,
                        value: Box::new(value),
                    });
                } else {
                    arguments.push(self.parse_expression()?);
                }
                if !self.consume(TokenKind::Comma) {
                    break;
                }
            }
        }
        let right = self.expect(
            TokenKind::RightParen,
            "P0052",
            "expected `)` after arguments",
        )?;
        let span = join(callee.span(), right.span);
        Some(Expression::Call {
            callee: Box::new(callee),
            arguments,
            span,
        })
    }

    fn integer_literal(&mut self, token: Token) -> Option<Expression> {
        match self.text(token.span).replace('_', "").parse() {
            Ok(value) => Some(Expression::Integer {
                value,
                span: token.span,
            }),
            Err(_) => {
                // Keep the upper half of Uint64 unresolved until the SDK type is
                // known. This internal name cannot be written as an identifier.
                if let Ok(n) = self.text(token.span).replace('_', "").parse::<u64>() {
                    return Some(Expression::Name(candle_ast::Name {
                        text: format!("$uint64:{n}"), span: token.span,
                    }));
                }
                self.diagnostics.push(Diagnostic::error(
                    "P0060",
                    token.span,
                    "integer literal is outside the `int` range",
                ));
                None
            }
        }
    }

    fn float_literal(&mut self, token: Token) -> Option<Expression> {
        let literal = self.text(token.span).replace('_', "");
        match literal.parse::<f64>() {
            Ok(value) if !value.is_finite() => {
                self.diagnostics.push(Diagnostic::error(
                    "P0061",
                    token.span,
                    "floating-point literal exceeds the finite `double` range",
                ));
                None
            }
            Ok(0.0) if literal.bytes().take_while(|&b| !matches!(b, b'e' | b'E'))
                .any(|b| matches!(b, b'1'..=b'9')) =>
            {
                self.diagnostics.push(Diagnostic::error(
                    "P0061",
                    token.span,
                    "nonzero floating-point literal is too small to represent as `double`",
                ));
                None
            }
            Ok(value) => Some(Expression::Float {
                value,
                span: token.span,
            }),
            Err(_) => {
                self.diagnostics.push(Diagnostic::error(
                    "P0061",
                    token.span,
                    "invalid floating-point literal",
                ));
                None
            }
        }
    }

    fn character_literal(&mut self, token: Token) -> Option<Expression> {
        let decoded = decode_string(self.text(token.span));
        let mut chars = decoded.chars();
        let value = chars.next();
        if value.is_none() || chars.next().is_some() {
            self.diagnostics.push(Diagnostic::error(
                "P0062",
                token.span,
                "character literal must contain exactly one Unicode scalar value",
            ));
            return None;
        }
        Some(Expression::Character {
            value: value.unwrap(),
            span: token.span,
        })
    }
}
