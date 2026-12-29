//! In-memory Candle compiler for the manual. Build with
//! cargo build -p candle-cli --lib --target wasm32-unknown-unknown --release
//! Each compilation owns a new instance. Only the compiled WebAssembly.Module
//! is cached by the host, so an aborted run cannot leak state to the next run.
#![cfg(all(target_arch = "wasm32", target_os = "unknown"))]

mod mcp;

use candle_diagnostics::{Diagnostic, Severity};
use candle_modules::ModuleGraph;
use candle_source::SourceFile;
use serde_json::Value;
use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
};

fn diagnostics(
    graph: &ModuleGraph,
    errors: &[Diagnostic],
    adapter: Option<&SourceFile>,
) -> Result<(), String> {
    let messages: Vec<_> = errors
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .take(12)
        .map(|d| {
            let span = d.primary.span;
            let Some(file) = graph
                .source(span.file)
                .or_else(|| adapter.filter(|a| a.id() == span.file))
            else {
                return d.message.clone();
            };
            let (line, col) = file.line_column(span.start).unwrap_or_default();
            let name = file.name().strip_prefix("project/").unwrap_or(file.name());
            format!(
                "{name}:{line}:{col}: {} {}",
                d.code.unwrap_or(""),
                d.message
            )
        })
        .collect();
    if messages.is_empty() {
        Ok(())
    } else {
        Err(messages.join("\n"))
    }
}

fn compile(input: &[u8]) -> Result<Vec<u8>, String> {
    let mut request: Value = serde_json::from_slice(input).map_err(|e| e.to_string())?;
    let files: HashMap<PathBuf, String> =
        serde_json::from_value(request["files"].take()).map_err(|e| e.to_string())?;
    let entry = Path::new(request["entry"].as_str().ok_or("missing entry")?);
    let graph = candle_modules::load_web_sources(entry, &files)?;
    diagnostics(&graph, &graph.diagnostics, None)?;
    let mut unit = candle_types::expand_aliases(&graph.linked_unit()?).map_err(|e| e.message)?;
    let adapter = if let Some(call) = request.get("call") {
        mcp::prepare_with_call(&graph, &mut unit, true, Some(call))?
    } else {
        mcp::prepare(&graph, &mut unit, false)?
    };
    let unit = candle_generics::monomorphize(&unit).map_err(|e| e.message)?;
    let unit = candle_lambda::lift_lambdas(&unit).map_err(|e| e.message)?;
    let unit = candle_generics::monomorphize(&unit).map_err(|e| e.message)?;
    let mut unit = candle_bind::bind_calls(&unit).map_err(|e| e.message)?;
    let semantic = candle_semantic::check_module_and_lower(&mut unit, true);
    diagnostics(&graph, &semantic.diagnostics, adapter.as_ref())?;
    let module = candle_cir::lower(&unit).map_err(|e| e.message)?;
    let live = candle_codegen_wasm::reachable(&module, &[]);
    let host: Vec<_> = module
        .functions
        .iter()
        .filter(|f| f.is_external && live.contains(&f.name) && f.name.starts_with("grandeur_"))
        .collect();
    let bytes = candle_codegen_wasm::compile_with_host(
        &module,
        &[],
        candle_codegen_wasm::Target::Browser,
        true,
        &host,
    )
    .map_err(|e| format!("WebAssembly: {e}"))?;
    if host.is_empty() {
        Ok(bytes)
    } else {
        candle_codegen_wasm::preview(&bytes)
    }
}

// The host writes UTF-8 JSON into a bounded, initialized buffer, then reads
// either the resulting Wasm bytes or a UTF-8 diagnostic. No raw pointer reads.
thread_local! {
    static BUFFER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[unsafe(no_mangle)]
pub extern "C" fn reserve(len: usize) -> *mut u8 {
    if len > 8 * 1024 * 1024 {
        return std::ptr::null_mut();
    }
    BUFFER.with_borrow_mut(|v| {
        v.resize(len, 0);
        v.as_mut_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn build() -> i32 {
    BUFFER.with_borrow_mut(|v| match compile(v) {
        Ok(bytes) => {
            *v = bytes;
            v.len() as i32
        }
        Err(msg) => {
            *v = msg.into_bytes();
            -(v.len() as i32)
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn result() -> *const u8 {
    BUFFER.with_borrow(|v| v.as_ptr())
}
