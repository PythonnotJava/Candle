//! Parser V2 recovery policies.
//!
//! Synchronization preserves the frozen compatibility behavior until a separately
//! reviewed diagnostic protocol revision changes it.

use candle_lexer::TokenKind;

use crate::Parser;

pub(super) fn synchronize_top_level(parser: &mut Parser<'_>) {
    while !parser.at(TokenKind::Eof) {
        if parser.at(TokenKind::RightBrace) {
            parser.advance();
            return;
        }
        if parser.current().kind == TokenKind::Identifier
            && parser.peek_kind(1) == TokenKind::Identifier
        {
            return;
        }
        parser.advance();
    }
}

pub(super) fn synchronize_statement(parser: &mut Parser<'_>) {
    while !parser.at(TokenKind::Eof) && !parser.at(TokenKind::RightBrace) {
        if parser.consume(TokenKind::Semicolon) {
            return;
        }
        parser.advance();
    }
}
