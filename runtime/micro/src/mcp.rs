//! Compile the desktop annotation and schema contract into a bounded UART dispatcher.
include!(concat!(env!("OUT_DIR"), "/schema.rs"));

const FFI: &str = r#"
ellipsis int cm_rpc_next(int fingerprint, int waitMs);
ellipsis bool cm_rpc_ready();
ellipsis void cm_rpc_finish(int status);
ellipsis int cm_rpc_get_int();
ellipsis double cm_rpc_get_double();
ellipsis bool cm_rpc_get_bool();
ellipsis String cm_rpc_get_String();
ellipsis int cm_rpc_get_count();
ellipsis void cm_rpc_put_int(int value);
ellipsis void cm_rpc_put_double(double value);
ellipsis void cm_rpc_put_bool(bool value);
ellipsis void cm_rpc_put_String(String value);
ellipsis void cm_rpc_put_count(int value);
"#;

struct Wire<'a> {
    classes: HashMap<&'a str, &'a ClassDeclaration>,
    names: HashMap<(String, bool), String>,
    source: String,
}

impl Wire<'_> {
    // Codec construction follows the exact public field order of the schema.
    fn codec(&mut self, t: &TypeRef, read: bool) -> Result<String, String> {
        let kind = ty(t);
        if t.nullable {
            return Err(format!("Micro MCP: nullable {kind} is not supported"));
        }
        let op = if read { "get" } else { "put" };
        if matches!(kind.as_str(), "String" | "bool" | "double" | "int") {
            return Ok(format!("cm_rpc_{op}_{kind}"));
        }
        let key = (kind.clone(), read);
        if let Some(name) = self.names.get(&key) {
            return Ok(name.clone());
        }
        let name = format!("__microCodec{}", self.names.len());
        self.names.insert(key, name.clone());
        let mut body = String::new();
        if t.name.text == "List" {
            let child = self.codec(&t.arguments[0], read)?;
            body = if read {
                format!("{kind} items = []; int n = cm_rpc_get_count(); for(int i=0; i<n; i++) {{ items.add({child}()); }} return items;")
            } else {
                format!("int n = v.length; cm_rpc_put_count(n); if (n <= 32) {{ for(int i=0; i<n; i++) {{ {child}(v[i]); }} }}")
            };
        } else {
            let c = *self
                .classes
                .get(t.name.text.as_str())
                .ok_or_else(|| format!("Micro MCP: unsupported {kind}"))?;
            let mut args = vec![];
            for (i, f) in c
                .fields
                .iter()
                .filter(|x| !x.is_static && !x.is_getter && x.visibility == Visibility::Public)
                .enumerate()
            {
                let child = self.codec(&f.ty, read)?;
                if read {
                    writeln!(body, "{} val{i} = {child}();", ty(&f.ty)).unwrap();
                    args.push(format!("val{i}"));
                } else {
                    writeln!(body, "{child}(v.{});", f.name.text).unwrap();
                }
            }
            if read {
                writeln!(body, "return {kind}({});", args.join(", ")).unwrap();
            }
        }
        let sig = if read {
            format!("{kind} {name}()")
        } else {
            format!("void {name}({kind} v)")
        };
        writeln!(self.source, "{sig} {{ {body} }}").unwrap();
        Ok(name)
    }
}

pub fn attach(
    graph: &ModuleGraph,
    unit: &mut CompilationUnit,
    explicit: bool,
) -> Result<Value, String> {
    let entry = unit.span.file;
    let mut functions = HashMap::new();
    let mut classes = HashMap::new();
    let mut registered = vec![];
    for decl in &unit.declarations {
        match decl {
            Declaration::Function(f) => {
                functions.insert(f.name.text.as_str(), f);
                if f.name.span.file == entry && f.annotations.iter().any(registration) {
                    registered.push(f);
                }
            }
            Declaration::Class(c) => {
                classes.insert(c.name.text.as_str(), c);
            }
            _ => {}
        }
    }
    let has_main = functions.contains_key("main");
    if registered.is_empty() {
        if explicit {
            return Err("MCP: no @register or @registerWrapper in entry module".into());
        }
        return Ok(Value::Null);
    }
    let mut wire = Wire {
        classes: classes.clone(),
        names: HashMap::new(),
        source: String::new(),
    };
    let mut b = Builder {
        functions,
        classes,
        handle: None,
        docs: unit
            .documentation
            .iter()
            .map(|d| (d.declaration, d.text.as_ref()))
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
        let (name, mut info) = b
            .tool(f, id)
            .map_err(|e| diagnostic(graph, f.name.span, e))?;
        info["order"] = json!(f
            .parameters
            .iter()
            .map(|p| &p.name.text)
            .collect::<Vec<_>>());
        if catalog.insert(name.clone(), info).is_some() {
            return Err(format!("duplicate MCP tool '{name}'"));
        }
        if !explicit && has_main {
            continue;
        }
        let mut args = vec![];
        writeln!(dispatch, "if (tool == {id}) {{").unwrap();
        for (i, p) in f.parameters.iter().enumerate() {
            let read = wire.codec(&p.ty, true)?;
            writeln!(dispatch, "{} arg{i} = {read}();", ty(&p.ty)).unwrap();
            let key = if p.named || p.required {
                format!("{}: ", p.name.text)
            } else {
                String::new()
            };
            args.push(format!("{key}arg{i}"));
        }
        dispatch.push_str("if (!cm_rpc_ready()) { cm_rpc_finish(2); return; }\n");
        let call = format!("{}({})", f.name.text, args.join(", "));
        if ty(&f.return_type) == "void" {
            writeln!(dispatch, "{call};").unwrap();
        } else {
            let write = wire.codec(&f.return_type, false)?;
            writeln!(dispatch, "{write}({call});").unwrap();
        }
        dispatch.push_str("cm_rpc_finish(0); return; }\n");
    }
    if !explicit && has_main {
        return Ok(Value::Null);
    }
    // This is a build identity, not an authentication mechanism.
    let mut tag = 14695981039346656037u64;
    for v in graph
        .modules
        .iter()
        .flat_map(|m| m.source.text().bytes())
        .chain(serde_json::to_vec(&catalog).unwrap())
    {
        tag = (tag ^ u64::from(v)).wrapping_mul(1099511628211);
    }
    tag &= i64::MAX as u64;
    let start = if b.functions.contains_key("onStart") {
        "onStart();"
    } else {
        ""
    };
    let tick = if b.functions.contains_key("onTick") {
        "onTick()"
    } else {
        "1000"
    };
    let serial = if b.functions.contains_key("onSerial") {
        "if (key <= -2) { onSerial(-key - 2); }"
    } else {
        ""
    };
    let source = format!(
        r#"
        {FFI}
        {}
        void __microCall(int tool) {{
            {dispatch}
            cm_rpc_finish(3);
        }}
        int main() {{
            {start}
            when (true) {{
                int key = cm_rpc_next({tag}, {tick});
                {serial}
                if (key >= 0) {{
                    try {{ __microCall(key); }}
                    catch (String err) {{ cm_rpc_put_String(err); cm_rpc_finish(4); }}
                    catch (other) {{ cm_rpc_finish(5); }}
                }}
            }}
            return 0;
        }}
    "#,
        wire.source
    );
    let file = SourceFile::new(FileId(u32::MAX - 1), "<Micro MCP>", source);
    let tokens = candle_lexer::lex(file.id(), file.text());
    let parsed = candle_parser::parse(file.text(), &tokens.tokens);
    if let Some(error) = tokens.diagnostics.iter().chain(&parsed.diagnostics).next() {
        let (line, col) = file
            .line_column(error.primary.span.start)
            .unwrap_or_default();
        return Err(format!(
            "Micro MCP {line}:{col}: {} ({})",
            error.message,
            file.text()
                .lines()
                .nth(line.saturating_sub(1))
                .unwrap_or("")
        ));
    }
    let adapter = parsed.unit.ok_or("missing Micro MCP adapter")?;
    for decl in &mut unit.declarations {
        if let Declaration::Function(f) = decl {
            if f.name.text == "main" {
                f.name.text = "__microLocalMain".into();
            }
        }
    }
    unit.declarations.extend(adapter.declarations);
    Ok(json!({"tag":tag,"tools":catalog}))
}
