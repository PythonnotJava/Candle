//! Build a closed tool catalog and typed entry point before monomorphization.
//! The generated adapter passes through the normal checker, interpreter and CIR.
mod codec;

use candle_ast::*;
use candle_bind::{DocPart, doc_section};
use candle_modules::ModuleGraph;
use candle_source::{FileId, SourceFile, Span};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write;

fn diagnostic(graph: &ModuleGraph, span: Span, message: impl AsRef<str>) -> String {
    let Some(file) = graph.source(span.file) else {
        return message.as_ref().into();
    };
    let (line, column) = file.line_column(span.start).unwrap_or_default();
    format!("{}:{line}:{column}: MCP: {}", file.name(), message.as_ref())
}

fn registration(a: &Annotation) -> bool {
    matches!(a.name.text.as_str(), "register" | "registerWrapper")
}

pub fn prepare(
    graph: &ModuleGraph,
    unit: &mut CompilationUnit,
    serve: bool,
) -> Result<Option<SourceFile>, String> {
    prepare_with_call(graph, unit, serve, None)
}

/// A local invocation uses the same declaration checks, generated argument
/// codecs and result serialization as the native MCP dispatch loop.
pub(crate) fn prepare_with_call(
    graph: &ModuleGraph,
    unit: &mut CompilationUnit,
    serve: bool,
    call: Option<&Value>,
) -> Result<Option<SourceFile>, String> {
    let entry = unit.span.file;
    let mut functions = HashMap::new();
    let mut classes = HashMap::new();
    let mut registered = Vec::new();
    for decl in &unit.declarations {
        let (fields, methods) = match decl {
            Declaration::Function(f) => {
                functions.insert(f.name.text.as_str(), f);
                if f.name.span.file == entry && !f.annotations.is_empty() {
                    registered.push(f);
                }
                continue;
            }
            Declaration::Class(c) => {
                classes.insert(c.name.text.as_str(), c);
                (&c.fields, &c.methods)
            }
            Declaration::Extension(e) => (&e.fields, &e.methods),
            _ => continue,
        };
        if let Some(a) = fields
            .iter()
            .flat_map(|f| &f.annotations)
            .chain(methods.iter().flat_map(|m| &m.annotations))
            .find(|a| registration(a))
        {
            return Err(diagnostic(
                graph,
                a.span,
                "only top-level functions can be tools",
            ));
        }
    }
    if registered.is_empty() {
        return if serve {
            Err("MCP: entry module contains no @register or @registerWrapper functions".into())
        } else {
            Ok(None)
        };
    }
    let handle = graph
        .modules
        .iter()
        .find(|m| m.path.ends_with("mcp/mcp.candle"))
        .and_then(|m| {
            classes
                .iter()
                .find(|(_, c)| {
                    c.name.span.file == m.source.id()
                        && m.source.slice(c.name.span) == Some("Handle")
                })
                .map(|(key, _)| *key)
        });
    let mut builder = Builder {
        functions,
        classes,
        handle,
        docs: unit
            .documentation
            .iter()
            .map(|doc| (doc.declaration, doc.text.as_ref()))
            .collect(),
        helpers: String::new(),
        cleanup: String::new(),
        codecs: HashMap::new(),
        pools: HashMap::new(),
        active: HashSet::new(),
        handle_uses: 0,
    };
    let mut catalog = BTreeMap::new();
    let mut dispatch = String::new();
    for (id, f) in registered.into_iter().enumerate() {
        let annotation = &f.annotations[0];
        let (name, tool) = builder
            .tool(f, id)
            .map_err(|m| diagnostic(graph, annotation.span, m))?;
        if catalog.insert(name.clone(), tool).is_some() {
            return Err(diagnostic(
                graph,
                annotation.span,
                format!("duplicate tool name '{name}'"),
            ));
        }
        writeln!(
            dispatch,
            "if (__cmIndex == {id}) {{ return __cmTool{id}(__cmArgs); }}"
        )
        .unwrap();
    }
    if !serve {
        return Ok(None);
    }
    if let Some(call) = call {
        let tool = call["name"].as_str().ok_or("missing tool name")?;
        let info = catalog.get(tool).ok_or_else(|| format!("unknown MCP tool: {tool}"))?;
        let schema = &info["tool"]["inputSchema"];
        let mut args = call["arguments"].clone();
        if let Some(obj) = args.as_object_mut() {
            for (key, val) in info["defaults"].as_object().into_iter().flatten() {
                obj.entry(key).or_insert_with(|| val.clone());
            }
        }
        candle_stdlib::mcp_schema::validate(&args, schema, "arguments")?;
        let doc = json!({"args": args}).to_string();
        let input = json!(doc);
        let index = &info["index"];
        let source = format!(r#"
            {}
            int main() {{
                JsonDoc doc = Json.parse({input});
                try {{
                    print(__cmTool{index}(doc.get("args")));
                }} final {{
                    doc.release();
                }}
                return 0;
            }}
        "#, builder.helpers);
        return install_adapter(unit, source);
    }
    let name = graph
        .source(entry)
        .and_then(|source| std::path::Path::new(source.name()).file_stem())
        .and_then(|s| s.to_str())
        .unwrap_or("candle");
    let manifest = json!({"name":name,"tools":catalog}).to_string();
    // Double-encode JSON as a Candle string literal. No doc text is ever parsed as code.
    let manifest = json!(manifest).to_string();
    let source = format!(
        r#"
        {}
        String __cmDispatch(int __cmIndex, JsonValue __cmArgs) {{
            {}
            {}
            throw MathRangeError("Unknown tool");
        }}
        int main() {{
            int __cmCode = stdMcpStart({manifest}, argv());
            if (__cmCode >= 0) {{ return __cmCode; }}
            when (true) {{
                String __cmInput = stdMcpNext();
                if (__cmInput.isEmpty) {{ break; }}
                JsonDoc __cmDoc = Json.parse(__cmInput);
                try {{
                    String __cmResult = __cmDispatch(__cmDoc.number("index"), __cmDoc.get("args"));
                    stdMcpReply(__cmResult, false);
                }} catch (MathRangeError __cmError) {{
                    stdMcpReply(__cmError.message, true);
                }} catch (String __cmText) {{
                    stdMcpReply(__cmText, true);
                }} catch (__cmOther) {{
                    stdMcpReply("Unhandled Candle exception", true);
                }} final {{
                    __cmDoc.release();
                }}
            }}
            return 0;
        }}
    "#,
        builder.helpers, builder.cleanup, dispatch
    );
    install_adapter(unit, source)
}

fn install_adapter(unit: &mut CompilationUnit, source: String) -> Result<Option<SourceFile>, String> {
    let file = SourceFile::new(FileId(u32::MAX - 1), "<MCP adapter>", source);
    let tokens = candle_lexer::lex(file.id(), file.text());
    let parsed = candle_parser::parse(file.text(), &tokens.tokens);
    if let Some(error) = tokens.diagnostics.iter().chain(&parsed.diagnostics).next() {
        let (line, column) = file
            .line_column(error.primary.span.start)
            .unwrap_or_default();
        return Err(format!(
            "MCP adapter {line}:{column}: {} ({})",
            error.message,
            file.text()
                .lines()
                .nth(line.saturating_sub(1))
                .unwrap_or("")
        ));
    }
    let adapter = parsed.unit.ok_or("missing MCP adapter")?;
    for decl in &mut unit.declarations {
        if let Declaration::Function(f) = decl {
            if f.name.text == "main" {
                f.name.text = "__cmLocalMain".into();
            }
        }
    }
    unit.declarations.extend(adapter.declarations);
    Ok(Some(file))
}

struct Builder<'a> {
    functions: HashMap<&'a str, &'a FunctionDeclaration>,
    classes: HashMap<&'a str, &'a ClassDeclaration>,
    docs: HashMap<Span, &'a str>,
    handle: Option<&'a str>,
    helpers: String,
    cleanup: String,
    codecs: HashMap<(String, bool), (Value, String, bool)>,
    handle_uses: usize,
    pools: HashMap<String, usize>,
    active: HashSet<String>,
}

fn ty(t: &TypeRef) -> String {
    let mut out = t.name.text.clone();
    if !t.arguments.is_empty() {
        out.push('<');
        out.push_str(&t.arguments.iter().map(ty).collect::<Vec<_>>().join(", "));
        out.push_str(" >");
    }
    if t.nullable {
        out.push('?');
    }
    out
}

fn literal(e: &Expression) -> Result<Value, String> {
    match e {
        Expression::Integer { value, .. } => Ok(json!(value)),
        Expression::Float { value, .. } if value.is_finite() => Ok(json!(value)),
        Expression::String { value, .. } => Ok(json!(value)),
        Expression::Bool { value, .. } => Ok(json!(value)),
        Expression::Null { .. } => Ok(Value::Null),
        Expression::Unary {
            operator: UnaryOperator::Negate,
            operand,
            ..
        } => match operand.as_ref() {
            Expression::Integer { value, .. } => Ok(json!(-value)),
            Expression::Float { value, .. } if value.is_finite() => Ok(json!(-value)),
            _ => Err("expected a numeric literal".into()),
        },
        _ => Err("tool defaults and registration options must be literals".into()),
    }
}

impl<'a> Builder<'a> {
    fn forwarded(&self, f: &FunctionDeclaration) -> Result<&'a FunctionDeclaration, String> {
        let error = "@registerWrapper must directly forward every parameter unchanged to a documented function";
        let expression = match f.body.statements.as_slice() {
            [Statement::Return(r)] => r.value.as_ref().ok_or(error)?,
            [Statement::Expression(s)] if f.return_type.name.text == "void" => &s.expression,
            _ => return Err(error.into()),
        };
        let Expression::Call {
            callee, arguments, ..
        } = expression
        else {
            return Err(error.into());
        };
        let Expression::Name(n) = callee.as_ref() else {
            return Err(error.into());
        };
        let source = *self.functions.get(n.text.as_str()).ok_or(error)?;
        if source.name.span == f.name.span
            || ty(&source.return_type) != ty(&f.return_type)
            || source.parameters.len() != f.parameters.len()
            || arguments.len() != f.parameters.len()
        {
            return Err(error.into());
        }
        for ((p, q), arg) in f.parameters.iter().zip(&source.parameters).zip(arguments) {
            let value = match arg {
                Expression::NamedArgument { name, value, .. } if name.text == q.name.text => {
                    value.as_ref()
                }
                _ => arg,
            };
            if p.name.text != q.name.text
                || ty(&p.ty) != ty(&q.ty)
                || !matches!(value,Expression::Name(n) if n.text==p.name.text)
            {
                return Err(error.into());
            }
        }
        Ok(source)
    }

    fn tool(&mut self, f: &'a FunctionDeclaration, id: usize) -> Result<(String, Value), String> {
        if f.annotations.len() != 1
            || f.name.text == "main"
            || !f.type_parameters.is_empty()
            || f.mode != FunctionMode::Sync
        {
            return Err(
                "register one synchronous, non-generic top-level function other than main".into(),
            );
        }
        let a = &f.annotations[0];
        let mut name = f.name.text.clone();
        let mut timeout = None;
        let mut seen = HashSet::new();
        for opt in &a.arguments {
            let Expression::NamedArgument {
                name: key, value, ..
            } = opt
            else {
                return Err("expected named options: name, timeout".into());
            };
            if !seen.insert(&key.text) {
                return Err(format!("duplicate option '{}'", key.text));
            }
            match (key.text.as_str(), literal(value)?) {
                ("name", Value::String(s)) => name = s,
                ("timeout", Value::Number(n))
                    if n.as_u64().is_some_and(|n| (1..=86400000).contains(&n)) =>
                {
                    timeout = n.as_u64()
                }
                _ => {
                    return Err(format!(
                        "invalid option '{}': use name (string) or timeout (1..86400000 ms); set transport at startup",
                        key.text
                    ));
                }
            }
        }
        if name.is_empty()
            || name.len() > 128
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return Err(
                "tool name must contain 1..128 ASCII letters, digits, dots, underscores or hyphens"
                    .into(),
            );
        }
        let src = if a.name.text == "registerWrapper" {
            self.forwarded(f)?
        } else {
            f
        };
        let raw = self.docs.get(&src.name.span).copied().unwrap_or("");
        let desc = doc_section(raw, DocPart::Description);
        if desc.trim().is_empty() {
            return Err(format!("tool '{name}' requires a leading /// description"));
        }
        let mut input =
            json!({"type":"object","properties":{},"required":[],"additionalProperties":false});
        let mut args = Vec::new();
        let mut defaults = json!({});
        let before = self.handle_uses;
        for (p, q) in f.parameters.iter().zip(&src.parameters) {
            let key = &p.name.text;
            let (mut schema, read) = self.codec(&p.ty, true)?;
            let doc = self
                .docs
                .get(&q.name.span)
                .map(|v| v.to_string())
                .unwrap_or_else(|| doc_section(raw, DocPart::Param(key)));
            if !doc.is_empty() {
                schema["description"] = json!(doc);
            }
            if let Some(value) = &p.default_value {
                let v = literal(value)?;
                schema["default"] = v.clone();
                defaults[key] = v;
            } else {
                input["required"].as_array_mut().unwrap().push(json!(key));
            }
            input["properties"][key] = schema;
            let prefix = if p.named || p.required {
                format!("{key}: ")
            } else {
                String::new()
            };
            args.push(format!("{prefix}{read}(__cmArgs.get(\"{key}\"))"));
        }
        let call = format!("{}({})", f.name.text, args.join(", "));
        let mut tool = json!({"name":name,"description":desc,"inputSchema":input});
        let body = if f.return_type.name.text == "void" {
            format!(r#"{call}; return "null";"#)
        } else {
            let (mut schema, write) = self.codec(&f.return_type, false)?;
            let returns = doc_section(raw, DocPart::Tag("return"));
            if !returns.is_empty() {
                schema["description"] = json!(returns);
            }
            tool["outputSchema"] = schema;
            format!("return {write}({call});")
        };
        writeln!(
            self.helpers,
            "String __cmTool{id}(JsonValue __cmArgs) {{ {body} }}"
        )
        .unwrap();
        Ok((
            name,
            json!({"index":id,"tool":tool,"defaults":defaults,"timeout":timeout,
            "stateful": self.handle_uses!=before}),
        ))
    }
}
