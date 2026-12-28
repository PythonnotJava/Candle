//! Parser V2 declaration and compilation-unit parser.
//!
//! Owns module declarations, type aliases, reflect extensions, classes, constructors,
//! functions, parameters, generic declaration parameters, and top-level recovery.

use std::ops::{Deref, DerefMut};

use candle_ast::*;
use candle_diagnostics::Diagnostic;
use candle_lexer::TokenKind;
use candle_source::Span;

use crate::{ParseResult, Parser, join};

pub(super) fn parse_compilation_unit(mut parser: Parser<'_>) -> ParseResult {
    let mut docs = parser.take_docs();
    let start = parser.current().span;
    let mut imports = Vec::new();
    let mut exports = None;
    let mut declarations = Vec::new();

    while !parser.at(TokenKind::Eof) {
        let index = declarations.len();
        let parsed = {
            let mut declarations_parser = DeclarationParser {
                parser: &mut parser,
            };
            declarations_parser.parse_top_level(&mut imports, &mut exports, &mut declarations, &mut docs)
        };
        if !parsed {
            crate::v2::synchronize_top_level(&mut parser);
        } else if let Some(declaration) = declarations.get(index) {
            let span = match declaration {
                Declaration::Function(f) => f.name.span,
                Declaration::Class(c) => c.name.span,
                Declaration::TypeAlias(t) => t.name.span,
                Declaration::Extension(e) => e.target.name.span,
            };
            parser.attach_docs(docs, span);
        }
        docs = parser.take_docs();
    }

    parser.documentation.sort_by_key(|doc| doc.span.start);
    let span = join(start, parser.current().span);
    ParseResult {
        unit: Some(CompilationUnit {
            imports,
            exports,
            declarations,
            documentation: parser.documentation,
            span,
        }),
        diagnostics: parser.diagnostics,
    }
}

pub(super) fn parse_function(parser: &mut Parser<'_>) -> Option<FunctionDeclaration> {
    DeclarationParser { parser }.parse_function()
}

pub(super) fn parse_function_mode(parser: &mut Parser<'_>) -> Option<FunctionMode> {
    DeclarationParser { parser }.parse_function_mode()
}

struct DeclarationParser<'parser, 'source> {
    parser: &'parser mut Parser<'source>,
}

impl<'parser, 'source> Deref for DeclarationParser<'parser, 'source> {
    type Target = Parser<'source>;
    fn deref(&self) -> &Self::Target {
        self.parser
    }
}

impl DerefMut for DeclarationParser<'_, '_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.parser
    }
}

impl DeclarationParser<'_, '_> {
    fn parse_top_level(
        &mut self,
        imports: &mut Vec<ImportDeclaration>,
        exports: &mut Option<ExportDeclaration>,
        declarations: &mut Vec<Declaration>,
        docs: &mut Option<Span>,
    ) -> bool {
        match self.current().kind {
            TokenKind::At => {
                let Some(annotations) = self.parse_annotations(docs) else { return false };
                if let Some(invalid) = annotations.iter().find(|a|
                    !matches!(a.name.text.as_str(), "register" | "registerWrapper")) {
                    self.diagnostics.push(Diagnostic::error("P0170", invalid.span,
                        "unknown top-level function annotation"));
                }
                let Some(mut function) = self.parse_function() else { return false };
                function.annotations = annotations;
                declarations.push(Declaration::Function(function));
                true
            }
            TokenKind::Reflect => self
                .parse_extension()
                .map(|v| declarations.push(Declaration::Extension(v)))
                .is_some(),
            TokenKind::Typedef => self
                .parse_typedef()
                .map(|v| declarations.push(Declaration::TypeAlias(v)))
                .is_some(),
            TokenKind::Import => self.parse_import().map(|v| imports.push(v)).is_some(),
            TokenKind::Export => {
                if exports.is_some() {
                    let span = self.current().span;
                    self.diagnostics.push(Diagnostic::error(
                        "P0070",
                        span,
                        "only one top-level export declaration is allowed",
                    ));
                }
                if let Some(value) = self.parse_export() {
                    *exports = Some(value);
                }
                // A failed export declaration intentionally does not synchronize here,
                // preserving the frozen subsequent diagnostic sequence.
                true
            }
            TokenKind::Ellipsis if self.peek_kind(1) == TokenKind::Class => {
                self.advance();
                self.parse_class(false)
                    .map(|v| declarations.push(Declaration::Class(v)))
                    .is_some()
            }
            TokenKind::Ellipsis => {
                self.advance();
                self.parse_function_signature_only()
                    .map(|v| declarations.push(Declaration::Function(v)))
                    .is_some()
            }
            TokenKind::Class => self
                .parse_class(false)
                .map(|v| declarations.push(Declaration::Class(v)))
                .is_some(),
            TokenKind::Final if self.peek_kind(1) == TokenKind::Class => {
                self.advance();
                self.parse_class(true)
                    .map(|v| declarations.push(Declaration::Class(v)))
                    .is_some()
            }
            _ => self
                .parse_function()
                .map(|v| declarations.push(Declaration::Function(v)))
                .is_some(),
        }
    }

    fn parse_extension(&mut self) -> Option<ExtensionDeclaration> {
        let start = self.advance().span;
        let target = self.parse_type()?;
        self.expect(
            TokenKind::LeftBrace,
            "P0135",
            "expected `{` after reflect target",
        )?;
        let mut fields = Vec::new();
        let mut methods = Vec::new();
        while !self.at(TokenKind::RightBrace) && !self.at(TokenKind::Eof) {
            let mut docs = self.take_docs();
            if self.at(TokenKind::RightBrace) {
                break;
            }
            let annotations = self.parse_annotations(&mut docs)?;
            let member_start = self.current().span;
            let ty = self.parse_type()?;
            let name = self.parse_name("P0136", "expected extension member name")?;
            self.attach_docs(docs, name.span);
            if self.at(TokenKind::LeftParen) {
                let function = self.parse_function_after_head(member_start, ty, name)?;
                methods.push(MethodDeclaration {
                    annotations,
                    visibility: Visibility::Public,
                    is_static: false,
                    function,
                });
            } else {
                let is_getter = self.consume(TokenKind::FatArrow);
                let initializer = if is_getter {
                    Some(self.parse_expression()?)
                } else if self.consume(TokenKind::Equal) {
                    Some(self.parse_expression()?)
                } else {
                    None
                };
                let end = self
                    .expect(
                        TokenKind::Semicolon,
                        "P0137",
                        "expected `;` after extension property",
                    )?
                    .span;
                fields.push(FieldDeclaration {
                    annotations,
                    visibility: Visibility::Public,
                    is_getter,
                    is_static: false,
                    binding: BindingKind::Mutable,
                    ty,
                    name,
                    initializer,
                    span: join(member_start, end),
                });
            }
        }
        let end = self
            .expect(
                TokenKind::RightBrace,
                "P0138",
                "expected `}` after reflect declaration",
            )?
            .span;
        Some(ExtensionDeclaration {
            target,
            fields,
            methods,
            span: join(start, end),
        })
    }

    fn parse_class(&mut self, is_final: bool) -> Option<ClassDeclaration> {
        let start = self
            .expect(TokenKind::Class, "P0090", "expected `class`")?
            .span;
        let name = self.parse_name("P0091", "expected class name")?;
        let type_parameters = self.parse_type_parameters()?;
        let superclass = if self.consume(TokenKind::Inherit) {
            Some(self.parse_type()?)
        } else {
            None
        };
        let mut interfaces = Vec::new();
        if self.consume(TokenKind::Implement) {
            loop {
                interfaces.push(self.parse_type()?);
                if !self.consume(TokenKind::Comma) {
                    break;
                }
            }
        }
        self.expect(
            TokenKind::LeftBrace,
            "P0092",
            "expected `{` after class declaration",
        )?;
        let mut fields = Vec::new();
        let mut constructors = Vec::new();
        let mut methods = Vec::new();
        while !self.at(TokenKind::RightBrace) && !self.at(TokenKind::Eof) {
            let mut docs = self.take_docs();
            if self.at(TokenKind::RightBrace) {
                break;
            }
            let annotations = self.parse_annotations(&mut docs)?;
            let visibility = if self.consume(TokenKind::Private) {
                Visibility::Private
            } else {
                self.consume(TokenKind::Public);
                Visibility::Public
            };
            let is_static = self.consume(TokenKind::Static);
            let binding = if self.consume(TokenKind::Final) {
                BindingKind::Final
            } else if self.consume(TokenKind::Const) {
                BindingKind::Const
            } else {
                BindingKind::Mutable
            };

            if self.at(TokenKind::Identifier)
                && self.text(self.current().span) == name.text
                && matches!(self.peek_kind(1), TokenKind::LeftParen | TokenKind::Dot)
            {
                let ctor = self.parse_constructor(&name, visibility)?;
                self.attach_docs(docs, ctor.name.as_ref().map_or(ctor.span, |n| n.span));
                constructors.push(ctor);
                continue;
            }
            let member_start = self.current().span;
            let ty = self.parse_type()?;
            let member_name = self.parse_name("P0093", "expected member name")?;
            self.attach_docs(docs, member_name.span);
            if self.at(TokenKind::LeftParen) {
                let function = self.parse_function_after_head(member_start, ty, member_name)?;
                methods.push(MethodDeclaration {
                    annotations: annotations.clone(),
                    visibility,
                    is_static,
                    function,
                });
            } else {
                let is_getter = self.consume(TokenKind::FatArrow);
                let initializer = if is_getter {
                    Some(self.parse_expression()?)
                } else if self.consume(TokenKind::Equal) {
                    Some(self.parse_expression()?)
                } else {
                    None
                };
                let end = self
                    .expect(TokenKind::Semicolon, "P0094", "expected `;` after field")?
                    .span;
                fields.push(FieldDeclaration {
                    annotations,
                    visibility,
                    is_getter,
                    is_static,
                    binding,
                    ty,
                    name: member_name,
                    initializer,
                    span: join(member_start, end),
                });
            }
        }
        let end = self
            .expect(TokenKind::RightBrace, "P0095", "expected `}` after class")?
            .span;
        Some(ClassDeclaration {
            name,
            type_parameters,
            is_final,
            superclass,
            interfaces,
            fields,
            constructors,
            methods,
            span: join(start, end),
        })
    }

    fn parse_constructor(
        &mut self,
        class_name: &Name,
        visibility: Visibility,
    ) -> Option<ConstructorDeclaration> {
        let start = self.advance().span;
        let name = if self.consume(TokenKind::Dot) {
            Some(self.parse_name("P0096", "expected named constructor")?)
        } else {
            None
        };
        self.expect(
            TokenKind::LeftParen,
            "P0097",
            "expected `(` after constructor",
        )?;
        let mut parameters = Vec::new();
        let mut named_group = false;
        if !self.at(TokenKind::RightParen) {
            loop {
                // `{` opens the named-parameter group, allowing
                //     C(this.a, {int b = 0})
                let mut docs = self.take_docs();
                if !named_group && self.at(TokenKind::LeftBrace) {
                    self.advance();
                    named_group = true;
                    docs = self.take_docs().or(docs);
                    if self.at(TokenKind::RightBrace) {
                        break;
                    }
                }
                let parameter_start = self.current().span;
                if self.consume(TokenKind::This) {
                    self.expect(TokenKind::Dot, "P0098", "expected `.` after `this`")?;
                    let field = self.parse_name("P0099", "expected field name")?;
                    self.attach_docs(docs, field.span);
                    parameters.push(ConstructorParameter::Field {
                        span: join(parameter_start, field.span),
                        name: field,
                    });
                } else {
                    let required = self.consume(TokenKind::Required);
                    let ty = self.parse_type()?;
                    let name = self.parse_name("P0100", "expected parameter name")?;
                    self.attach_docs(docs, name.span);
                    let default_value = if self.consume(TokenKind::Equal) {
                        Some(self.parse_expression()?)
                    } else {
                        None
                    };
                    let end = default_value
                        .as_ref()
                        .map(Expression::span)
                        .unwrap_or(name.span);
                    parameters.push(ConstructorParameter::Value(Parameter {
                        span: join(parameter_start, end),
                        ty,
                        name,
                        required,
                        named: named_group,
                        default_value,
                    }));
                }
                if !self.consume(TokenKind::Comma) {
                    break;
                }
                if named_group && self.at(TokenKind::RightBrace) {
                    break;
                }
            }
        }
        if named_group {
            self.expect(
                TokenKind::RightBrace,
                "P0131",
                "expected `}` after named parameters",
            )?;
        }
        self.expect(
            TokenKind::RightParen,
            "P0101",
            "expected `)` after constructor parameters",
        )?;
        let super_arguments = if self.consume(TokenKind::Colon) {
            self.expect(TokenKind::Super, "P0140", "expected `super` after `:`")?;
            self.expect(TokenKind::LeftParen, "P0141", "expected `(` after `super`")?;
            let mut arguments = Vec::new();
            if !self.at(TokenKind::RightParen) {
                loop {
                    arguments.push(self.parse_expression()?);
                    if !self.consume(TokenKind::Comma) {
                        break;
                    }
                }
            }
            self.expect(
                TokenKind::RightParen,
                "P0142",
                "expected `)` after super arguments",
            )?;
            Some(arguments)
        } else {
            None
        };
        let body = if self.consume(TokenKind::Semicolon) {
            Block {
                statements: Vec::new(),
                span: Span::empty(class_name.span.file, self.previous().span.end),
            }
        } else {
            self.parse_block()?
        };
        Some(ConstructorDeclaration {
            visibility,
            name,
            parameters,
            super_arguments,
            span: join(start, body.span),
            body,
        })
    }

    fn parse_function_after_head(
        &mut self,
        start: Span,
        return_type: TypeRef,
        name: Name,
    ) -> Option<FunctionDeclaration> {
        let type_parameters = self.parse_type_parameters()?;
        self.expect(
            TokenKind::LeftParen,
            "P0003",
            "expected `(` after function name",
        )?;
        let mut parameters = Vec::new();
        let mut named_group = false;
        if !self.at(TokenKind::RightParen) {
            loop {
                // A `{` opens the named-parameter group at *any* position, so a
                // signature may mix positional and named parameters:
                //     int f(int a, {int b = 0})
                let mut docs = self.take_docs();
                if !named_group && self.at(TokenKind::LeftBrace) {
                    self.advance();
                    named_group = true;
                    docs = self.take_docs().or(docs);
                    if self.at(TokenKind::RightBrace) {
                        break;
                    }
                }
                let parameter_start = self.current().span;
                let required = self.consume(TokenKind::Required);
                let ty = self.parse_type()?;
                let parameter_name = self.parse_name("P0004", "expected parameter name")?;
                self.attach_docs(docs, parameter_name.span);
                let default_value = if self.consume(TokenKind::Equal) {
                    Some(self.parse_expression()?)
                } else {
                    None
                };
                let end = default_value
                    .as_ref()
                    .map(Expression::span)
                    .unwrap_or(parameter_name.span);
                parameters.push(Parameter {
                    span: join(parameter_start, end),
                    ty,
                    name: parameter_name,
                    required,
                    named: named_group,
                    default_value,
                });
                if !self.consume(TokenKind::Comma) {
                    break;
                }
                if named_group && self.at(TokenKind::RightBrace) {
                    break;
                }
            }
        }
        if named_group {
            self.expect(
                TokenKind::RightBrace,
                "P0131",
                "expected `}` after named parameters",
            )?;
        }
        self.expect(
            TokenKind::RightParen,
            "P0005",
            "expected `)` after parameters",
        )?;
        let mode = self.parse_function_mode()?;
        let body = if self.consume(TokenKind::FatArrow) {
            let value = self.parse_expression()?;
            let expression_span = value.span();
            let end = self
                .expect(
                    TokenKind::Semicolon,
                    "P0132",
                    "expected `;` after expression body",
                )?
                .span;
            Block {
                statements: vec![Statement::Return(ReturnStatement {
                    value: Some(value),
                    span: join(expression_span, end),
                })],
                span: join(expression_span, end),
            }
        } else if self.consume(TokenKind::Semicolon) {
            Block {
                statements: Vec::new(),
                span: Span::empty(start.file, self.previous().span.end),
            }
        } else {
            self.parse_block()?
        };
        Some(FunctionDeclaration {
            annotations: Vec::new(),
            is_closure: false,
            is_external: false,
            closure_capture_types: vec![],
            mode,
            return_type,
            type_parameters,
            name,
            parameters,
            span: join(start, body.span),
            body,
        })
    }

    fn parse_function_mode(&mut self) -> Option<FunctionMode> {
        if self.consume(TokenKind::Async) {
            return Some(if self.consume(TokenKind::Star) {
                FunctionMode::AsyncGenerator
            } else {
                FunctionMode::Async
            });
        }
        if self.consume(TokenKind::Sync) {
            self.expect(
                TokenKind::Star,
                "P0160",
                "expected `*` after `sync`; ordinary synchronous functions omit `sync`",
            )?;
            return Some(FunctionMode::SyncGenerator);
        }
        Some(FunctionMode::Sync)
    }

    fn parse_typedef(&mut self) -> Option<TypeAliasDeclaration> {
        let start = self.advance().span;
        let name = self.parse_name("P0126", "expected typedef name")?;
        self.expect(TokenKind::Equal, "P0127", "expected `=` in typedef")?;
        let target = self.parse_type()?;
        let end = self
            .expect(TokenKind::Semicolon, "P0128", "expected `;` after typedef")?
            .span;
        Some(TypeAliasDeclaration {
            name,
            target,
            span: join(start, end),
        })
    }

    fn parse_import(&mut self) -> Option<ImportDeclaration> {
        let start = self.advance().span;
        let path = self.parse_name_path("P0071", "expected module path after `import`")?;
        let alias = if self.consume(TokenKind::Alias) {
            Some(self.parse_name("P0072", "expected module alias")?)
        } else {
            None
        };
        let selection = if self.consume(TokenKind::Export) {
            ImportSelection::Only(self.parse_name_list_until_semicolon()?)
        } else if self.consume(TokenKind::Except) {
            ImportSelection::Except(self.parse_name_list_until_semicolon()?)
        } else {
            ImportSelection::All
        };
        let end = self
            .expect(TokenKind::Semicolon, "P0073", "expected `;` after import")?
            .span;
        Some(ImportDeclaration {
            path,
            alias,
            selection,
            span: join(start, end),
        })
    }

    fn parse_export(&mut self) -> Option<ExportDeclaration> {
        let start = self.advance().span;
        self.expect(TokenKind::LeftBrace, "P0074", "expected `{` after `export`")?;
        let mut names = Vec::new();
        if !self.at(TokenKind::RightBrace) {
            loop {
                names.push(self.parse_name("P0075", "expected exported name")?);
                if !self.consume(TokenKind::Comma) {
                    break;
                }
            }
        }
        self.expect(TokenKind::RightBrace, "P0076", "expected `}` after exports")?;
        let selection = if self.consume(TokenKind::Except) {
            ExportSelection::Except(self.parse_name_list_until_semicolon()?)
        } else if names.is_empty() {
            ExportSelection::All
        } else {
            ExportSelection::Only(names)
        };
        let end = self
            .expect(TokenKind::Semicolon, "P0077", "expected `;` after export")?
            .span;
        Some(ExportDeclaration {
            selection,
            span: join(start, end),
        })
    }

    fn parse_name_path(&mut self, code: &'static str, message: &'static str) -> Option<Vec<Name>> {
        let mut path = vec![self.parse_name(code, message)?];
        while self.consume(TokenKind::Dot) {
            path.push(self.parse_name("P0078", "expected name after `.`")?);
        }
        Some(path)
    }

    fn parse_name_list_until_semicolon(&mut self) -> Option<Vec<Name>> {
        let mut names = Vec::new();
        if self.at(TokenKind::Semicolon) {
            return Some(names);
        }
        loop {
            names.push(self.parse_name("P0079", "expected imported name")?);
            if !self.consume(TokenKind::Comma) {
                break;
            }
        }
        Some(names)
    }

    fn parse_function_signature_only(&mut self) -> Option<FunctionDeclaration> {
        let start = self.current().span;
        let return_type = self.parse_type()?;
        let name = self.parse_name("P0117", "expected external function name")?;
        let type_parameters = self.parse_type_parameters()?;
        self.expect(
            TokenKind::LeftParen,
            "P0118",
            "expected `(` after function name",
        )?;
        let mut parameters = Vec::new();
        if !self.at(TokenKind::RightParen) {
            loop {
                let docs = self.take_docs();
                let begin = self.current().span;
                let ty = self.parse_type()?;
                let parameter_name = self.parse_name("P0119", "expected parameter name")?;
                self.attach_docs(docs, parameter_name.span);
                parameters.push(Parameter {
                    ty,
                    name: parameter_name.clone(),
                    required: false,
                    named: false,
                    default_value: None,
                    span: join(begin, parameter_name.span),
                });
                if !self.consume(TokenKind::Comma) {
                    break;
                }
            }
        }
        self.expect(
            TokenKind::RightParen,
            "P0120",
            "expected `)` after parameters",
        )?;
        let end = self
            .expect(
                TokenKind::Semicolon,
                "P0121",
                "expected `;` after external function",
            )?
            .span;
        Some(FunctionDeclaration {
            annotations: Vec::new(),
            is_closure: false,
            is_external: true,
            closure_capture_types: vec![],
            mode: FunctionMode::Sync,
            return_type,
            type_parameters,
            name,
            parameters,
            body: Block {
                statements: vec![],
                span: Span::empty(start.file, end.end),
            },
            span: join(start, end),
        })
    }

    fn parse_function(&mut self) -> Option<FunctionDeclaration> {
        let start = self.current().span;
        let return_type = self.parse_type()?;
        let name = self.parse_name("P0002", "expected function name")?;
        self.parse_function_after_head(start, return_type, name)
    }

    fn parse_type_parameters(&mut self) -> Option<Vec<Name>> {
        if !self.consume(TokenKind::Less) {
            return Some(Vec::new());
        }
        let mut parameters = Vec::new();
        loop {
            parameters.push(self.parse_name("P0102", "expected type parameter")?);
            if !self.consume(TokenKind::Comma) {
                break;
            }
        }
        self.expect(
            TokenKind::Greater,
            "P0103",
            "expected `>` after type parameters",
        )?;
        Some(parameters)
    }
}
