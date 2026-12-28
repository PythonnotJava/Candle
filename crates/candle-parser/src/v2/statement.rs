//! Parser V2 statement and block parser.
//!
//! This module owns block recovery, local declarations, control flow, generators,
//! exceptions, parallel sections, and signal statements. Declaration parsing remains
//! on the shared driver until the next migration milestone.

use std::ops::{Deref, DerefMut};

use candle_ast::*;
use candle_diagnostics::Diagnostic;
use candle_lexer::TokenKind;
use candle_source::Span;

use crate::{Parser, join, statement_span};

pub(super) fn parse_block(parser: &mut Parser<'_>) -> Option<Block> {
    StatementParser { parser }.parse_block()
}

struct StatementParser<'parser, 'source> {
    parser: &'parser mut Parser<'source>,
}

impl<'parser, 'source> Deref for StatementParser<'parser, 'source> {
    type Target = Parser<'source>;

    fn deref(&self) -> &Self::Target {
        self.parser
    }
}

impl DerefMut for StatementParser<'_, '_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.parser
    }
}

impl StatementParser<'_, '_> {
    fn parse_block(&mut self) -> Option<Block> {
        let left = self.expect(TokenKind::LeftBrace, "P0010", "expected `{`")?;
        let mut statements = Vec::new();
        while !self.at(TokenKind::RightBrace) && !self.at(TokenKind::Eof) {
            let docs = self.take_docs();
            if self.at(TokenKind::RightBrace) || self.at(TokenKind::Eof) {
                break;
            }
            if let Some(statement) = self.parse_statement() {
                if let Statement::Variable(var) = &statement {
                    self.attach_docs(docs, var.name.span);
                }
                statements.push(statement);
            } else {
                self.synchronize_statement();
            }
        }
        let right = self.expect(TokenKind::RightBrace, "P0011", "expected `}` after block")?;
        Some(Block {
            statements,
            span: join(left.span, right.span),
        })
    }

    fn parse_statement(&mut self) -> Option<Statement> {
        match self.current().kind {
            TokenKind::LeftBrace => self.parse_block().map(Statement::Block),
            TokenKind::Alias => self.parse_variable_statement(BindingKind::Inferred, true),
            TokenKind::Final => self.parse_final_or_const(BindingKind::Final, true),
            TokenKind::Const => self.parse_final_or_const(BindingKind::Const, true),
            TokenKind::If => self.parse_if(),
            TokenKind::When => self.parse_when(),
            TokenKind::For => self.parse_for(),
            TokenKind::Await if self.peek_kind(1) == TokenKind::For => self.parse_await_for(),
            TokenKind::Yield => self.parse_yield(),
            TokenKind::Break => self.parse_break(),
            TokenKind::Continue => self.parse_continue(),
            TokenKind::Return => self.parse_return(),
            TokenKind::Throw => self.parse_throw(),
            TokenKind::Try => self.parse_try(),
            TokenKind::Parallel => self.parse_parallel(),
            TokenKind::Signal => self.parse_signal(),
            TokenKind::Identifier if self.looks_like_local_function() => {
                self.parse_local_function()
            }
            TokenKind::Identifier if self.looks_like_typed_variable() => {
                self.parse_typed_variable(true)
            }
            _ => self.parse_expression_statement(),
        }
    }

    fn parse_local_function(&mut self) -> Option<Statement> {
        let function = self.parse_function()?;
        let span = function.span;
        let function_type = TypeRef {
            name: Name {
                text: "Function".into(),
                span,
            },
            arguments: std::iter::once(function.return_type.clone())
                .chain(
                    function
                        .parameters
                        .iter()
                        .map(|parameter| parameter.ty.clone()),
                )
                .collect(),
            nullable: false,
            span,
        };
        Some(Statement::Variable(VariableDeclaration {
            binding: BindingKind::Final,
            ty: Some(function_type.clone()),
            name: function.name.clone(),
            initializer: Some(Expression::Lambda {
                mode: function.mode,
                parameters: function.parameters,
                body: function.body,
                expression_body: false,
                local_name: Some(function.name.clone()),
                local_type: Some(function_type.clone()),
                span,
            }),
            span,
        }))
    }

    fn looks_like_local_function(&mut self) -> bool {
        let cursor = self.cursor;
        let diagnostics = self.diagnostics.len();
        let parsed = self.parse_type().is_some() && self.at(TokenKind::Identifier) && {
            self.advance();
            self.at(TokenKind::LeftParen)
        };
        self.cursor = cursor;
        self.diagnostics.truncate(diagnostics);
        parsed
    }

    fn looks_like_typed_variable(&mut self) -> bool {
        let cursor = self.cursor;
        let diagnostics = self.diagnostics.len();
        let parsed = self.parse_type().is_some() && self.at(TokenKind::Identifier);
        self.cursor = cursor;
        self.diagnostics.truncate(diagnostics);
        parsed
    }

    fn parse_variable_statement(
        &mut self,
        binding: BindingKind,
        semicolon: bool,
    ) -> Option<Statement> {
        let start = self.advance().span;
        let name = self.parse_name("P0020", "expected variable name")?;
        let initializer = if self.consume(TokenKind::Equal) {
            Some(self.parse_expression()?)
        } else {
            None
        };
        let end = if semicolon {
            self.expect(
                TokenKind::Semicolon,
                "P0021",
                "expected `;` after variable declaration",
            )?
            .span
        } else {
            initializer
                .as_ref()
                .map(Expression::span)
                .unwrap_or(name.span)
        };
        Some(Statement::Variable(VariableDeclaration {
            binding,
            ty: None,
            name,
            initializer,
            span: join(start, end),
        }))
    }

    fn parse_final_or_const(&mut self, binding: BindingKind, semicolon: bool) -> Option<Statement> {
        let start = self.advance().span;
        let (ty, name) = if self.peek_kind(1) == TokenKind::Identifier {
            let ty = self.parse_type()?;
            let name = self.parse_name("P0020", "expected variable name")?;
            (Some(ty), name)
        } else {
            (None, self.parse_name("P0020", "expected variable name")?)
        };
        let initializer = if self.consume(TokenKind::Equal) {
            Some(self.parse_expression()?)
        } else {
            None
        };
        let end = if semicolon {
            self.expect(
                TokenKind::Semicolon,
                "P0021",
                "expected `;` after variable declaration",
            )?
            .span
        } else {
            initializer
                .as_ref()
                .map(Expression::span)
                .unwrap_or(name.span)
        };
        Some(Statement::Variable(VariableDeclaration {
            binding,
            ty,
            name,
            initializer,
            span: join(start, end),
        }))
    }

    fn parse_typed_variable(&mut self, semicolon: bool) -> Option<Statement> {
        let start = self.current().span;
        let ty = self.parse_type()?;
        let name = self.parse_name("P0020", "expected variable name")?;
        let initializer = if self.consume(TokenKind::Equal) {
            Some(self.parse_expression()?)
        } else {
            None
        };
        let end = if semicolon {
            self.expect(
                TokenKind::Semicolon,
                "P0021",
                "expected `;` after variable declaration",
            )?
            .span
        } else {
            initializer
                .as_ref()
                .map(Expression::span)
                .unwrap_or(name.span)
        };
        Some(Statement::Variable(VariableDeclaration {
            binding: BindingKind::Mutable,
            ty: Some(ty),
            name,
            initializer,
            span: join(start, end),
        }))
    }

    fn parse_if(&mut self) -> Option<Statement> {
        let start = self.advance().span;
        self.expect(TokenKind::LeftParen, "P0030", "expected `(` after `if`")?;
        let condition = self.parse_expression()?;
        self.expect(
            TokenKind::RightParen,
            "P0031",
            "expected `)` after condition",
        )?;
        let then_branch = self.parse_block()?;
        let else_branch = if self.consume(TokenKind::Else) {
            if self.at(TokenKind::If) {
                Some(Box::new(self.parse_if()?))
            } else {
                Some(Box::new(Statement::Block(self.parse_block()?)))
            }
        } else {
            None
        };
        let end = else_branch
            .as_deref()
            .map(statement_span)
            .unwrap_or(then_branch.span);
        Some(Statement::If(IfStatement {
            condition,
            then_branch,
            else_branch,
            span: join(start, end),
        }))
    }

    fn parse_when(&mut self) -> Option<Statement> {
        let start = self.advance().span;
        self.expect(TokenKind::LeftParen, "P0032", "expected `(` after `when`")?;
        let condition = self.parse_expression()?;
        self.expect(
            TokenKind::RightParen,
            "P0033",
            "expected `)` after condition",
        )?;
        let body = self.parse_block()?;
        Some(Statement::When(WhenStatement {
            condition,
            span: join(start, body.span),
            body,
        }))
    }

    fn parse_for(&mut self) -> Option<Statement> {
        let start = self.advance().span;
        self.expect(TokenKind::LeftParen, "P0034", "expected `(` after `for`")?;
        let docs = self.take_docs();
        if let Some(statement) = self.try_parse_for_each(start, false, docs) {
            return Some(statement);
        }
        let initializer = if self.consume(TokenKind::Semicolon) {
            None
        } else {
            let statement = match self.current().kind {
                TokenKind::Alias => self.parse_variable_statement(BindingKind::Inferred, false)?,
                TokenKind::Final => self.parse_final_or_const(BindingKind::Final, false)?,
                TokenKind::Const => self.parse_final_or_const(BindingKind::Const, false)?,
                TokenKind::Identifier if self.peek_kind(1) == TokenKind::Identifier => {
                    self.parse_typed_variable(false)?
                }
                _ => Statement::Expression(ExpressionStatement {
                    expression: self.parse_expression()?,
                    span: Span::empty(start.file, start.end),
                }),
            };
            self.expect(
                TokenKind::Semicolon,
                "P0035",
                "expected `;` after for initializer",
            )?;
            if let Statement::Variable(var) = &statement {
                self.attach_docs(docs, var.name.span);
            }
            Some(Box::new(statement))
        };
        let condition = if self.at(TokenKind::Semicolon) {
            None
        } else {
            Some(self.parse_expression()?)
        };
        self.expect(
            TokenKind::Semicolon,
            "P0036",
            "expected `;` after for condition",
        )?;
        let increment = if self.at(TokenKind::RightParen) {
            None
        } else {
            Some(self.parse_expression()?)
        };
        self.expect(
            TokenKind::RightParen,
            "P0037",
            "expected `)` after for clauses",
        )?;
        let body = self.parse_block()?;
        Some(Statement::For(ForStatement {
            initializer,
            condition,
            increment,
            span: join(start, body.span),
            body,
        }))
    }

    fn parse_await_for(&mut self) -> Option<Statement> {
        let start = self.advance().span;
        self.expect(TokenKind::For, "P0161", "expected `for` after `await`")?;
        self.expect(
            TokenKind::LeftParen,
            "P0162",
            "expected `(` after `await for`",
        )?;
        let docs = self.take_docs();
        match self.try_parse_for_each(start, true, docs) {
            Some(statement) => Some(statement),
            None => {
                let span = self.current().span;
                self.diagnostics.push(Diagnostic::error(
                    "P0163",
                    span,
                    "expected `Type name in stream` in `await for`",
                ));
                None
            }
        }
    }

    fn try_parse_for_each(&mut self, start: Span, is_async: bool, docs: Option<Span>) -> Option<Statement> {
        let cursor = self.cursor;
        let diagnostics = self.diagnostics.len();
        let variable_type = match self.parse_type() {
            Some(value) => value,
            None => {
                self.cursor = cursor;
                self.diagnostics.truncate(diagnostics);
                return None;
            }
        };
        let variable = match self.parse_name("P0164", "expected loop variable name") {
            Some(value) => value,
            None => {
                self.cursor = cursor;
                self.diagnostics.truncate(diagnostics);
                return None;
            }
        };
        if !self.consume(TokenKind::In) {
            self.cursor = cursor;
            self.diagnostics.truncate(diagnostics);
            return None;
        }
        self.attach_docs(docs, variable.span);
        let iterable = self.parse_expression()?;
        self.expect(
            TokenKind::RightParen,
            "P0165",
            "expected `)` after for-in source",
        )?;
        let body = self.parse_block()?;
        Some(Statement::ForEach(ForEachStatement {
            is_async,
            variable_type,
            variable,
            iterable,
            span: join(start, body.span),
            body,
        }))
    }

    fn parse_yield(&mut self) -> Option<Statement> {
        let start = self.advance().span;
        let value = self.parse_expression()?;
        let end = self
            .expect(
                TokenKind::Semicolon,
                "P0166",
                "expected `;` after yield value",
            )?
            .span;
        Some(Statement::Yield(YieldStatement {
            value,
            span: join(start, end),
        }))
    }

    fn parse_parallel(&mut self) -> Option<Statement> {
        let start = self.advance().span;
        if self.at(TokenKind::For) {
            let Statement::For(mut statement) = self.parse_for()? else {
                unreachable!("parse_for always returns a for statement");
            };
            statement.span = join(start, statement.span);
            return Some(Statement::ParallelFor(statement));
        }
        self.expect(
            TokenKind::LeftBrace,
            "P0140",
            "expected `{` or `for` after `parallel`",
        )?;
        let mut sections = Vec::new();
        while !self.at(TokenKind::RightBrace) && !self.at(TokenKind::Eof) {
            self.skip_doc_comments();
            if self.at(TokenKind::RightBrace) {
                break;
            }
            let section_start = self.current().span;
            let mut delays = Vec::new();
            if self.consume(TokenKind::Delay) {
                self.expect(TokenKind::LeftParen, "P0141", "expected `(` after delay")?;
                loop {
                    delays.push(self.parse_name("P0142", "expected signal name")?);
                    if !self.consume(TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(
                    TokenKind::RightParen,
                    "P0143",
                    "expected `)` after delayed signals",
                )?;
            }
            let implicit = !self.consume(TokenKind::Section);
            if implicit && !self.at(TokenKind::LeftBrace) {
                let span = self.current().span;
                self.diagnostics.push(Diagnostic::error(
                    "P0144",
                    span,
                    "expected `section` or block in parallel",
                ));
                return None;
            }
            let body = self.parse_block()?;
            sections.push(ParallelSection {
                delays,
                implicit,
                span: join(section_start, body.span),
                body,
            });
        }
        let end = self
            .expect(
                TokenKind::RightBrace,
                "P0145",
                "expected `}` after parallel",
            )?
            .span;
        Some(Statement::Parallel(ParallelStatement {
            sections,
            span: join(start, end),
        }))
    }

    fn parse_signal(&mut self) -> Option<Statement> {
        let start = self.advance().span;
        self.expect(TokenKind::LeftParen, "P0146", "expected `(` after signal")?;
        let name = self.parse_name("P0147", "expected signal name")?;
        self.expect(
            TokenKind::RightParen,
            "P0148",
            "expected `)` after signal name",
        )?;
        let body = self.parse_block()?;
        Some(Statement::Signal(SignalStatement {
            name,
            span: join(start, body.span),
            body,
        }))
    }

    fn parse_throw(&mut self) -> Option<Statement> {
        let start = self.advance().span;
        let value = self.parse_expression()?;
        let end = self
            .expect(
                TokenKind::Semicolon,
                "P0111",
                "expected `;` after thrown value",
            )?
            .span;
        Some(Statement::Throw(ThrowStatement {
            value,
            span: join(start, end),
        }))
    }

    fn parse_try(&mut self) -> Option<Statement> {
        let start = self.advance().span;
        let body = self.parse_block()?;
        let mut catches = Vec::new();
        while self.consume(TokenKind::Catch) {
            let catch_start = self.previous().span;
            self.expect(TokenKind::LeftParen, "P0112", "expected `(` after `catch`")?;
            let docs = self.take_docs();
            let first = self.parse_name("P0113", "expected exception variable or type")?;
            let (exception_type, name) = if self.at(TokenKind::Identifier) {
                let name = self.parse_name("P0114", "expected exception variable")?;
                (
                    Some(TypeRef {
                        name: first.clone(),
                        arguments: vec![],
                        nullable: false,
                        span: first.span,
                    }),
                    name,
                )
            } else {
                (None, first)
            };
            self.expect(
                TokenKind::RightParen,
                "P0115",
                "expected `)` after catch parameter",
            )?;
            self.attach_docs(docs, name.span);
            let body = self.parse_block()?;
            catches.push(CatchClause {
                exception_type,
                name,
                span: join(catch_start, body.span),
                body,
            });
        }
        let finalizer = if self.consume(TokenKind::Final) {
            Some(self.parse_block()?)
        } else {
            None
        };
        if catches.is_empty() && finalizer.is_none() {
            self.diagnostics.push(Diagnostic::error(
                "P0116",
                start,
                "`try` requires `catch` or `final`",
            ));
        }
        let end = finalizer
            .as_ref()
            .map(|v| v.span)
            .or_else(|| catches.last().map(|v| v.span))
            .unwrap_or(body.span);
        Some(Statement::Try(TryStatement {
            body,
            catches,
            finalizer,
            span: join(start, end),
        }))
    }

    fn parse_break(&mut self) -> Option<Statement> {
        let start = self.advance().span;
        let end = self
            .expect(TokenKind::Semicolon, "P0040", "expected `;` after `break`")?
            .span;
        Some(Statement::Break(join(start, end)))
    }

    fn parse_continue(&mut self) -> Option<Statement> {
        let start = self.advance().span;
        let end = self
            .expect(
                TokenKind::Semicolon,
                "P0043",
                "expected `;` after `continue`",
            )?
            .span;
        Some(Statement::Continue(join(start, end)))
    }

    fn parse_return(&mut self) -> Option<Statement> {
        let start = self.advance().span;
        let value = if self.at(TokenKind::Semicolon) {
            None
        } else {
            Some(self.parse_expression()?)
        };
        let end = self
            .expect(
                TokenKind::Semicolon,
                "P0041",
                "expected `;` after return value",
            )?
            .span;
        Some(Statement::Return(ReturnStatement {
            value,
            span: join(start, end),
        }))
    }

    fn parse_expression_statement(&mut self) -> Option<Statement> {
        let expression = self.parse_expression()?;
        let start = expression.span();
        let end = self
            .expect(
                TokenKind::Semicolon,
                "P0042",
                "expected `;` after expression",
            )?
            .span;
        Some(Statement::Expression(ExpressionStatement {
            expression,
            span: join(start, end),
        }))
    }
}
