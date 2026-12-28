//! Production Parser V2 module boundary.
//!
//! V2 owns compilation units, declarations, annotations, types, expressions,
//! statements, blocks, and recovery. It is the sole production parser implementation.

mod annotation;
mod declaration;
mod expression;
mod recovery;
mod statement;
mod type_reference;

use candle_ast::{Annotation, Block, Expression, FunctionDeclaration, FunctionMode, TypeRef};
use candle_lexer::Token;

use crate::{ParseResult, Parser};

/// Parses one compilation unit through the current V2 implementation.
pub(crate) fn parse(source: &str, tokens: &[Token]) -> ParseResult {
    declaration::parse_compilation_unit(Parser::new(source, tokens))
}

pub(crate) fn parse_annotations(
    parser: &mut Parser<'_>,
    docs: &mut Option<candle_source::Span>,
) -> Option<Vec<Annotation>> {
    annotation::parse(parser, docs)
}

pub(crate) fn parse_expression(parser: &mut Parser<'_>) -> Option<Expression> {
    expression::parse(parser)
}

pub(crate) fn parse_block(parser: &mut Parser<'_>) -> Option<Block> {
    statement::parse_block(parser)
}

pub(crate) fn parse_type_reference(parser: &mut Parser<'_>) -> Option<TypeRef> {
    type_reference::parse(parser)
}

pub(crate) fn parse_type_arguments(parser: &mut Parser<'_>) -> Option<Vec<TypeRef>> {
    type_reference::parse_arguments(parser)
}

pub(crate) fn parse_function(parser: &mut Parser<'_>) -> Option<FunctionDeclaration> {
    declaration::parse_function(parser)
}

pub(crate) fn parse_function_mode(parser: &mut Parser<'_>) -> Option<FunctionMode> {
    declaration::parse_function_mode(parser)
}

pub(crate) fn synchronize_top_level(parser: &mut Parser<'_>) {
    recovery::synchronize_top_level(parser)
}

pub(crate) fn synchronize_statement(parser: &mut Parser<'_>) {
    recovery::synchronize_statement(parser)
}
