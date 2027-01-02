//! Web Worker compiler. No filesystem, WASI or network imports.
#![allow(dead_code)]
#[path = "../../../src/mcp.rs"]
mod mcp;
mod fixed {
    include!(concat!(env!("OUT_DIR"), "/fixed.rs"));
}
use candle_diagnostics::Severity;
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
};
thread_local! {
    static BUFFER:RefCell<Vec<u8>>=const{RefCell::new(Vec::new())};
}

fn compile(bytes: &[u8]) -> Result<Value, String> {
    let input: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let files: HashMap<PathBuf, String> =
        serde_json::from_value(input["files"].clone()).map_err(|e| e.to_string())?;
    let entry = input["entry"].as_str().unwrap_or("project/main.candle");
    let graph = candle_modules::load_web_sources(Path::new(entry), &files)?;
    let diag = |d: &candle_diagnostics::Diagnostic| {
        if let Some(src) = graph.source(d.primary.span.file) {
            let (l, c) = src.line_column(d.primary.span.start).unwrap_or_default();
            format!(
                "{}:{l}:{c}: {:?}[{}] {}",
                src.name(),
                d.severity,
                d.code.unwrap_or(""),
                d.message
            )
        } else {
            format!("MCP: {}", d.message)
        }
    };
    if !graph.diagnostics.is_empty() {
        return Err(graph
            .diagnostics
            .iter()
            .map(diag)
            .collect::<Vec<_>>()
            .join("\n"));
    }
    let unit = graph.linked_unit()?;
    let mut unit = candle_types::expand_aliases(&unit).map_err(|e| e.message)?;
    let catalog = mcp::attach(&graph, &mut unit, input["mcp"] == true)?;
    let plan = fixed::Plan::new(&graph, &unit, true);
    let unit = plan.specialize(&unit)?;
    let unit = plan.lift(&unit)?;
    let mut unit = plan.specialize(&unit)?;
    plan.lower(&graph, &mut unit)?;
    let mut unit = candle_bind::bind_calls(&unit).map_err(|e| e.message)?;
    let sem = candle_semantic::check_module_and_lower(&mut unit, true);
    if sem
        .diagnostics
        .iter()
        .any(|d| d.severity == Severity::Error)
    {
        return Err(sem
            .diagnostics
            .iter()
            .map(diag)
            .collect::<Vec<_>>()
            .join("\n"));
    }
    let mut module = candle_cir::lower(&unit).map_err(|e| e.message)?;
    candle_cir::prune_native(&mut module);
    let triple = match input["arch"].as_str() {
        Some("arm") => "thumbv7m-none-unknown-eabi",
        Some("riscv32") => "riscv32-unknown-unknown-elf",
        _ => return Err("Unsupported target".into()),
    };
    let ir = candle_codegen_llvm::emit_native_llvm(&module, "micro", true, None, Some(triple))
        .map_err(|e| e.message)?;
    // Serialize 63-bit fingerprints as strings to preserve all bits in JS.
    let mut catalog = catalog;
    if let Some(t) = catalog["tag"].as_u64() {
        catalog["tag"] = json!(t.to_string());
    }
    Ok(
        json!({"ir":ir,"catalog":catalog,"modules":graph.modules.iter().map(|m|m.path.display().to_string()).collect::<Vec<_>>()}),
    )
}
#[no_mangle]
pub extern "C" fn reserve(n: usize) -> *mut u8 {
    BUFFER.with_borrow_mut(|b| {
        b.resize(n, 0);
        b.as_mut_ptr()
    })
}
#[no_mangle]
pub extern "C" fn build() -> usize {
    BUFFER.with_borrow_mut(|b| {
        let result = compile(b).unwrap_or_else(|error| json!({"error":error}));
        *b = serde_json::to_vec(&result).unwrap();
        b.len()
    })
}
#[no_mangle]
pub extern "C" fn result_ptr() -> *const u8 {
    BUFFER.with_borrow(|b| b.as_ptr())
}
