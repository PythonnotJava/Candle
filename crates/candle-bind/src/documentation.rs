//! Resolve docOf before generic erasure, closure conversion and call binding.
//! Only the requested strings enter executable expressions.
use super::{BindError, Signatures, collect_signatures, rewrite_declaration};
use candle_ast::*;
use candle_source::{FileId, Span};
use std::{collections::HashMap, sync::Arc};

/// Written names visible at a query site, mapped to linked declarations.
pub struct DocScope {
    pub visible: HashMap<String, String>,
    pub aliases: HashMap<String, HashMap<String, String>>,
}

pub fn resolve_documentation(
    unit: &mut CompilationUnit,
    scopes: HashMap<FileId, DocScope>,
) -> Result<(), BindError> {
    if scopes.is_empty() {
        return Ok(());
    }
    let index = DocIndex::build(unit, scopes);
    let mut signatures = collect_signatures(unit, Some(Box::new(index)));
    for declaration in &mut unit.declarations {
        let span = match declaration {
            Declaration::Function(f) => f.span,
            Declaration::Class(c) => c.span,
            Declaration::TypeAlias(t) => t.span,
            Declaration::Extension(e) => e.span,
        };
        if signatures
            .docs
            .as_ref()
            .is_some_and(|index| index.scopes.contains_key(&span.file))
        {
            rewrite_declaration(declaration, &mut signatures)?;
        }
    }
    Ok(())
}

#[derive(Clone)]
struct Symbol {
    span: Span,
    // Only types, fields and typed locals can qualify another declaration.
    receiver: Option<String>,
    private: bool,
}

impl Symbol {
    fn new(span: Span, receiver: Option<String>, visibility: Visibility) -> Self {
        Self {
            span,
            receiver,
            private: visibility == Visibility::Private,
        }
    }
}

pub(super) struct DocIndex {
    scopes: HashMap<FileId, DocScope>,
    text: HashMap<Span, Arc<str>>,
    globals: HashMap<String, Symbol>,
    members: HashMap<String, HashMap<String, Symbol>>,
    extensions: HashMap<String, HashMap<String, Symbol>>,
    parents: HashMap<String, String>,
    parameters: HashMap<(Span, String), Span>,
}

impl DocIndex {
    fn build(unit: &CompilationUnit, scopes: HashMap<FileId, DocScope>) -> Self {
        let mut index = Self {
            scopes,
            text: unit
                .documentation
                .iter()
                .map(|d| (d.declaration, d.text.clone()))
                .collect(),
            globals: HashMap::new(),
            members: HashMap::new(),
            extensions: HashMap::new(),
            parents: HashMap::new(),
            parameters: HashMap::new(),
        };
        for declaration in &unit.declarations {
            let (name, ty) = match declaration {
                Declaration::Function(f) => {
                    index.record_parameters(f.name.span, f.parameters.iter().map(|p| &p.name));
                    (&f.name, None)
                }
                Declaration::Class(c) => {
                    let owner = &c.name.text;
                    if let Some(base) = &c.superclass {
                        index.parents.insert(owner.clone(), base.name.text.clone());
                    }
                    for ctor in &c.constructors {
                        let (key, span) = ctor
                            .name
                            .as_ref()
                            .map_or(("new", ctor.span), |n| (n.text.as_str(), n.span));
                        index
                            .members
                            .entry(owner.clone())
                            .or_default()
                            .insert(key.to_owned(), Symbol::new(span, None, ctor.visibility));
                        index.record_parameters(
                            span,
                            ctor.parameters.iter().map(|p| match p {
                                ConstructorParameter::Field { name, .. } => name,
                                ConstructorParameter::Value(value) => &value.name,
                            }),
                        );
                    }
                    index.record_members(owner, &c.fields, &c.methods, false);
                    (&c.name, Some(owner.clone()))
                }
                Declaration::TypeAlias(t) => {
                    index
                        .parents
                        .insert(t.name.text.clone(), t.target.name.text.clone());
                    (&t.name, Some(t.name.text.clone()))
                }
                Declaration::Extension(e) => {
                    index.record_members(&e.target.name.text, &e.fields, &e.methods, true);
                    continue;
                }
            };
            index.globals.insert(
                name.text.clone(),
                Symbol::new(name.span, ty, Visibility::Public),
            );
        }
        index
    }

    fn record_members(
        &mut self,
        owner: &str,
        fields: &[FieldDeclaration],
        methods: &[MethodDeclaration],
        extension: bool,
    ) {
        let table = if extension {
            &mut self.extensions
        } else {
            &mut self.members
        };
        let members = table.entry(owner.to_owned()).or_default();
        for field in fields {
            members.insert(
                field.name.text.clone(),
                Symbol::new(
                    field.name.span,
                    Some(field.ty.name.text.clone()),
                    field.visibility,
                ),
            );
        }
        for method in methods {
            let f = &method.function;
            members.insert(
                f.name.text.clone(),
                Symbol::new(f.name.span, None, method.visibility),
            );
        }
        for method in methods {
            let f = &method.function;
            self.record_parameters(f.name.span, f.parameters.iter().map(|p| &p.name));
        }
    }

    pub(super) fn record_parameters<'a>(
        &mut self,
        owner: Span,
        params: impl Iterator<Item = &'a Name>,
    ) {
        for param in params {
            if !self.text.contains_key(&param.span) {
                if let Some(raw) = self.text.get(&owner).filter(|s| s.contains("@param")) {
                    let tag = section(raw, Part::Param(&param.text));
                    if !tag.is_empty() {
                        self.text.insert(param.span, tag.into());
                    }
                }
            }
            if self.text.contains_key(&param.span) {
                self.parameters
                    .insert((owner, param.text.clone()), param.span);
            }
        }
    }

    fn member<'a>(
        &'a self,
        mut owner: &'a str,
        name: &str,
        current: Option<&str>,
    ) -> Result<Option<Symbol>, BindError> {
        // Cycles are diagnosed later by the type checker.
        let extension = self.extensions.get(owner).and_then(|m| m.get(name));
        for _ in 0..=self.parents.len() {
            if let Some(sym) = self.members.get(owner).and_then(|m| m.get(name)) {
                if sym.private && current != Some(owner) {
                    return Err(BindError::new(format!(
                        "docOf: private member '{name}' is not accessible here"
                    )));
                }
                return Ok(Some(sym.clone()));
            }
            let Some(base) = self.parents.get(owner) else {
                break;
            };
            owner = base;
        }
        Ok(extension.cloned())
    }

    fn resolve(
        &self,
        target: &Expression,
        sig: &Signatures,
        scope: &DocScope,
    ) -> Result<Symbol, BindError> {
        let current = sig.owner.as_deref();
        match ungroup(target) {
            Expression::Name(n) => {
                let name = &n.text;
                if let Some((local, ty)) = sig.locals.iter().rev().find(|(v, _)| v.text == *name) {
                    return Ok(Symbol::new(local.span, ty.clone(), Visibility::Public));
                }
                if let Some(owner) = current {
                    if name == "this" || name == "super" {
                        let key = if name == "this" {
                            Some(owner)
                        } else {
                            self.parents.get(owner).map(String::as_str)
                        };
                        if let Some(class) = key.and_then(|k| self.globals.get(k)) {
                            return Ok(class.clone());
                        }
                    } else if let Some(symbol) = self.member(owner, name, current)? {
                        return Ok(symbol);
                    }
                }
                scope
                    .visible
                    .get(name)
                    .and_then(|key| self.globals.get(key))
                    .cloned()
                    .ok_or_else(|| BindError::new(format!("docOf: unknown declaration '{name}'")))
            }
            Expression::Member { object, member, .. } => {
                let name = &member.text;
                if let Expression::Name(n) = ungroup(object) {
                    if !sig.locals.iter().any(|(local, _)| local.text == n.text) {
                        if let Some(module) = scope.aliases.get(&n.text) {
                            return module
                                .get(name)
                                .and_then(|key| self.globals.get(key))
                                .cloned()
                                .ok_or_else(|| {
                                    BindError::new(format!(
                                        "docOf: module '{}' does not export '{name}'",
                                        n.text
                                    ))
                                });
                        }
                        // Primitive types can have reflect members without a class declaration.
                        if !scope.visible.contains_key(&n.text) {
                            if let Some(symbol) =
                                self.extensions.get(&n.text).and_then(|m| m.get(name))
                            {
                                return Ok(symbol.clone());
                            }
                        }
                    }
                }
                let owner = self.resolve(object, sig, scope)?.receiver.ok_or_else(|| {
                    BindError::new(format!(
                        "docOf: cannot determine the type for member '{name}'"
                    ))
                })?;
                self.member(&owner, name, current)?
                    .ok_or_else(|| BindError::new(format!("docOf: unknown member '{name}'")))
            }
            Expression::TypeApply { callee, .. } => self.resolve(callee, sig, scope),
            _ => Err(BindError::new(
                "docOf expects a declaration name or member path, not a value or call",
            )),
        }
    }

    pub(super) fn query(
        &self,
        expr: &Expression,
        sig: &Signatures,
    ) -> Result<Option<String>, BindError> {
        let (call, part) = match expr {
            Expression::Member { object, member, .. } => {
                let part = match member.text.as_str() {
                    "description" => Part::Description,
                    "returns" => Part::Tag("return"),
                    "example" => Part::Tag("example"),
                    "throws" => Part::Tag("throws"),
                    _ => return Ok(None),
                };
                (object.as_ref(), part)
            }
            Expression::Call {
                callee, arguments, ..
            } => {
                if let Expression::Member { object, member, .. } = callee.as_ref() {
                    if member.text != "param" || doc_args(object).is_none() {
                        return Ok(None);
                    }
                    let [Expression::String { value, .. }] = arguments.as_slice() else {
                        return Err(BindError::new(
                            "docOf(...).param expects one string literal",
                        ));
                    };
                    (object.as_ref(), Part::Param(value))
                } else {
                    (expr, Part::Raw)
                }
            }
            _ => return Ok(None),
        };
        let Some(args) = doc_args(call) else {
            return Ok(None);
        };
        if sig.locals.iter().any(|(local, _)| local.text == "docOf")
            || sig.owner.as_ref().is_some_and(|owner| {
                self.members
                    .get(owner)
                    .is_some_and(|m| m.contains_key("docOf"))
            })
        {
            return Ok(None);
        }
        let [target] = args else {
            return Err(BindError::new("docOf expects exactly one declaration"));
        };
        let scope = &self.scopes[&call.span().file];
        let symbol = self.resolve(target, sig, scope)?;
        if let Part::Param(name) = part {
            if let Some(span) = self.parameters.get(&(symbol.span, name.to_owned())) {
                return Ok(Some(self.text[span].to_string()));
            }
        }
        let raw = self.text.get(&symbol.span).map_or("", AsRef::as_ref);
        Ok(Some(section(raw, part)))
    }
}

fn ungroup(mut expr: &Expression) -> &Expression {
    while let Expression::Group { expression, .. } = expr {
        expr = expression;
    }
    expr
}

fn doc_args(expr: &Expression) -> Option<&[Expression]> {
    let Expression::Call {
        callee, arguments, ..
    } = ungroup(expr)
    else {
        return None;
    };
    matches!(callee.as_ref(), Expression::Name(n) if n.text == "docOf").then_some(arguments)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Part<'a> {
    Raw,
    Description,
    Param(&'a str),
    Tag(&'a str),
}

pub fn section(raw: &str, part: Part<'_>) -> String {
    if part == Part::Raw {
        return raw.to_owned();
    }
    let mut output = Vec::new();
    let mut active = part == Part::Description;
    let mut fenced = false;
    for line in raw.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        if let Some(tag) = line.strip_prefix('@').filter(|_| !fenced) {
            let (name, rest) = split_word(tag);
            let (kind, content) = match name {
                "param" => {
                    let (param, rest) = split_word(rest);
                    (Part::Param(param), rest)
                }
                "return" | "returns" => (Part::Tag("return"), rest),
                _ => (Part::Tag(name), rest),
            };
            active = kind == part;
            if active && !content.is_empty() {
                output.push(content);
            }
        } else if active {
            output.push(line);
        }
    }
    output.join("\n").trim_matches('\n').to_owned()
}

fn split_word(text: &str) -> (&str, &str) {
    text.split_once(char::is_whitespace)
        .map_or((text, ""), |(a, b)| (a, b.trim_start()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_preserve_paragraphs_fenced_examples_and_utf8() {
        let raw = concat!(
            "第一段。\n\n第二段。\n\n@param a 输入值\n  下一行\n@param ab 第二个值\n",
            "@returns 结果\n@throws A\n@throws B\n@example\n",
            "```candle\n@param fake 文本\n```\n@other ignored"
        );
        assert_eq!(section(raw, Part::Raw), raw);
        assert_eq!(section(raw, Part::Description), "第一段。\n\n第二段。");
        assert_eq!(section(raw, Part::Param("a")), "输入值\n  下一行");
        assert_eq!(section(raw, Part::Param("fake")), "");
        assert_eq!(section(raw, Part::Tag("return")), "结果");
        assert_eq!(section(raw, Part::Tag("throws")), "A\nB");
        assert_eq!(
            section(raw, Part::Tag("example")),
            "```candle\n@param fake 文本\n```"
        );
    }
}
