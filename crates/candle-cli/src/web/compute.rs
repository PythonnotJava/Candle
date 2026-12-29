//! Type-directed expansion for direct Web.compute calls. Work at the linked
//! AST boundary so ordinary name resolution, argument checks, generics, async
//! lowering and lambda capture still run on the submitted expressions.
mod codec;
mod walk;
use candle_ast::*;
use candle_modules::ModuleGraph;
use candle_source::{FileId, SourceFile, Span};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

const GENERATED: FileId = FileId(u32::MAX - 2);
const ENTRY: &str = "candleWorkerEntry";
const SUBMIT: &str = "__cwSubmit";

/// Only link adapters that the application actually submits. Never infer
/// exports from the spelling of a user-defined function.
pub(super) fn entries(
    unit: &CompilationUnit,
    module: &candle_cir::Module,
    exports: &[String],
) -> Vec<String> {
    let mut entries: Vec<_> = unit
        .declarations
        .iter()
        .filter_map(|d| match d {
            Declaration::Function(f)
                if f.name.span.file == GENERATED && f.name.text.starts_with(ENTRY) =>
            {
                Some(f.name.text.clone())
            }
            _ => None,
        })
        .collect();
    if !entries.is_empty() {
        let used = candle_codegen_wasm::reachable(module, exports);
        entries.retain(|name| used.contains(&name.replacen(ENTRY, SUBMIT, 1)));
    }
    entries
}

fn ty(t: &TypeRef) -> String {
    let mut text = t.name.text.clone();
    if !t.arguments.is_empty() {
        text.push('<');
        text.push_str(&t.arguments.iter().map(ty).collect::<Vec<_>>().join(", "));
        text.push('>');
    }
    if t.nullable {
        text.push('?');
    }
    text
}

// Keep only signature metadata. Cloning function bodies here used to duplicate
// the entire linked prelude before any worker call had even been found.
#[derive(Clone)]
struct Signature {
    name: String,
    supported: bool,
    parameters: Vec<TypeRef>,
    return_type: TypeRef,
}

#[derive(Clone)]
struct Record {
    file: FileId,
    fields: Option<Vec<(String, TypeRef)>>,
}

struct Builder<'a> {
    graph: &'a ModuleGraph,
    web: String,
    packet: String,
    functions: HashMap<String, Signature>,
    classes: HashMap<String, Record>,
    tasks: HashMap<(String, bool), String>,
    codecs: HashMap<String, usize>,
    active: HashSet<String>,
    source: String,
    locals: Vec<String>,
}

pub(crate) fn prepare(
    graph: &ModuleGraph,
    unit: &mut CompilationUnit,
) -> Result<Option<SourceFile>, String> {
    let Some(web) = graph
        .modules
        .iter()
        .find(|m| m.path.ends_with("lib/web/web.candle"))
    else {
        return Ok(None);
    };
    let class = |file, suffix: &str| {
        unit.declarations.iter().find_map(|d| match d {
            Declaration::Class(c) if c.name.span.file == file && c.name.text.ends_with(suffix) => {
                Some(c.name.text.clone())
            }
            _ => None,
        })
    };
    let Some(web) = class(web.source.id(), "Web") else {
        return Ok(None);
    };
    let Some(packet) = graph
        .modules
        .iter()
        .find(|m| m.path.ends_with("lib/web/compute.candle"))
        .and_then(|m| class(m.source.id(), "WebPacket"))
    else {
        return Ok(None);
    };
    let mut b = Builder {
        graph,
        web,
        packet,
        functions: HashMap::new(),
        classes: HashMap::new(),
        tasks: HashMap::new(),
        codecs: HashMap::new(),
        active: HashSet::new(),
        source: String::new(),
        locals: Vec::new(),
    };
    for d in &unit.declarations {
        match d {
            Declaration::Function(f) if !f.is_external => {
                b.functions.insert(
                    f.name.text.clone(),
                    Signature {
                        name: f.name.text.clone(),
                        supported: f.mode == FunctionMode::Sync
                            && f.type_parameters.is_empty()
                            && f.parameters
                                .iter()
                                .all(|p| !p.named && p.default_value.is_none()),
                        parameters: f.parameters.iter().map(|p| p.ty.clone()).collect(),
                        return_type: f.return_type.clone(),
                    },
                );
            }
            Declaration::Class(c) => {
                b.classes.insert(c.name.text.clone(), Record::describe(c));
            }
            _ => {}
        }
    }
    b.visit(unit)?;
    if b.source.is_empty() {
        return Ok(None);
    }
    let file = SourceFile::new(GENERATED, "<Web.compute>", b.source);
    let tokens = candle_lexer::lex(file.id(), file.text());
    let parsed = candle_parser::parse(file.text(), &tokens.tokens);
    if let Some(e) = tokens.diagnostics.iter().chain(&parsed.diagnostics).next() {
        let (line, column) = file.line_column(e.primary.span.start).unwrap_or_default();
        return Err(format!(
            "Web.compute adapter {line}:{column}: {} ({})",
            e.message,
            file.text()
                .lines()
                .nth(line.saturating_sub(1))
                .unwrap_or("")
        ));
    }
    let adapter = parsed.unit.ok_or("Missing Web.compute adapter")?;
    for d in &adapter.declarations {
        if let Declaration::Function(f) = d {
            if b.functions.contains_key(&f.name.text) || b.classes.contains_key(&f.name.text) {
                return Err(format!(
                    "Web.compute helper name collision: {}",
                    f.name.text
                ));
            }
        }
    }
    unit.declarations.extend(adapter.declarations);
    Ok(Some(file))
}

impl Builder<'_> {
    fn error(&self, span: Span, msg: impl AsRef<str>) -> String {
        let Some(file) = self.graph.source(span.file) else {
            return msg.as_ref().into();
        };
        let (line, col) = file.line_column(span.start).unwrap_or_default();
        format!(
            "{}:{line}:{col}: Web.compute: {}",
            file.name(),
            msg.as_ref()
        )
    }

    fn call(
        &mut self,
        callee: &mut Expression,
        args: &mut Vec<Expression>,
        span: Span,
    ) -> Result<(), String> {
        let Expression::Member { object, member, .. } = callee else {
            return Ok(());
        };
        if member.text != "compute"
            || !matches!(object.as_ref(),Expression::Name(n) if n.text==self.web)
        {
            return Ok(());
        }
        let Some(Expression::Name(target)) = args.first() else {
            if matches!(args.first(), Some(Expression::Lambda { .. })) {
                return Err(self.error(span, "use a synchronous top-level function, not a closure"));
            }
            return Ok(());
        };
        if self.locals.contains(&target.text) {
            return Ok(());
        }
        let Some(f) = self.functions.get(&target.text).cloned() else {
            return Ok(());
        };
        if !f.supported {
            return Err(self.error(
                span,
                "expected a synchronous top-level function with fixed positional parameters",
            ));
        }
        let Some(Expression::ListLiteral { elements, .. }) = args.get(1) else {
            return Err(self.error(span, "use an argument tuple written as [arg1, arg2, ...]"));
        };
        if elements.len() != f.parameters.len() {
            return Err(self.error(
                span,
                format!(
                    "{} expects {} arguments, got {}",
                    target.text,
                    f.parameters.len(),
                    elements.len()
                ),
            ));
        }
        let callback = args[2..]
            .iter()
            .any(|a| matches!(a,Expression::NamedArgument{name,..} if name.text=="onProgress"));
        if args[2..]
            .iter()
            .any(|a| !matches!(a, Expression::NamedArgument { .. }))
        {
            return Err(self.error(
                span,
                "expected named timeoutMs, priority or onProgress options",
            ));
        }
        let key = (target.text.clone(), callback);
        let name = if let Some(n) = self.tasks.get(&key) {
            n.clone()
        } else {
            let n = self.task(&f, callback).map_err(|e| self.error(span, e))?;
            self.tasks.insert(key, n.clone());
            n
        };
        let mut flat = elements.clone();
        flat.extend(args.drain(2..));
        *args = flat;
        *callee = Expression::Name(Name { text: name, span });
        Ok(())
    }

    fn task(&mut self, f: &Signature, progress: bool) -> Result<String, String> {
        let i = self.tasks.len();
        let call = format!("{SUBMIT}{i}");
        let entry = format!("{ENTRY}{i}");
        let mut result = ty(&f.return_type);
        let mut params = Vec::new();
        let (mut write, mut read) = (String::new(), String::new());
        let mut args = Vec::new();
        for (j, arg) in f.parameters.iter().enumerate() {
            let t = ty(arg);
            params.push(format!("{t} a{j}"));
            if f.parameters.len() == 1 && self.direct_view(&t) {
                writeln!(write, "p.borrowView(a{j});").unwrap();
                writeln!(read, "alias raw=p.takeView(); {t} a{j}={t}.view(raw);").unwrap();
            } else {
                let k = self.codec(arg)?;
                writeln!(write, "__cwPut{k}(p,a{j});").unwrap();
                writeln!(read, "{t} a{j}=__cwGet{k}(p);").unwrap();
            }
            args.push(format!("a{j}"));
        }
        let handler = if progress {
            "onProgress"
        } else {
            "lambda (double ignored) {}"
        };
        let option = if progress {
            ", required void Function(double) onProgress"
        } else {
            ""
        };
        params.push(format!(
            "{{int timeoutMs = 30000, int priority = 0{option}}}"
        ));
        let invoke = format!("{}({})", f.name, args.join(", "));
        let (produce, consume) = if result == "void" {
            // Candle's async ABI requires a value. A completed side effect
            // returns the same boolean acknowledgement as web file writes.
            result = "bool".into();
            (format!("{invoke};"), "p.finish(); return true;".to_owned())
        } else if self.direct_view(&result) {
            (
                format!("{result} view = {invoke}; out.borrowView(view);"),
                format!("alias raw=p.takeView(); return {result}.view(raw);"),
            )
        } else {
            let k = self.codec(&f.return_type)?;
            (
                format!("__cwPut{k}(out, {invoke});"),
                format!("{result} value=__cwGet{k}(p); p.finish(); return value;"),
            )
        };
        let packet = &self.packet;
        writeln!(
            self.source,
            r#"
int {entry}() {{
    {packet} p = {packet}.read(cweb_worker_input());
    {read}
    p.finish();
    {packet} out = {packet}();
    {produce}
    out.publish();
    return 0;
}}
Future<{result}> __cwDecode{i}(Future<Object> transfer) async {{
    Object bytes = await transfer;
    {packet} p = {packet}.read(bytes);
    {consume}
}}
Future<{result}> {call}({parameters}) {{
    {packet} p = {packet}();
    {write}
    Future<Object> transfer = p.submit("{entry}",timeoutMs,priority,{handler});
    Future<{result}> decoded = __cwDecode{i}(transfer);
    cweb_link_job(decoded,transfer);
    return decoded;
}}
"#,
            parameters = params.join(", ")
        )
        .unwrap();
        Ok(call)
    }
}
