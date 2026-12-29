//! XML reader handles shared by the interpreter and native runtime.
//! No document or object pointer crosses the Candle GC boundary.
/// Detect byte encodings and convert file or in-memory sources into UTF-8 streams.
mod input;
/// Translate XML tokens into positioned events for the Candle reader.
mod parser;
/// Verify input decoding, batching and handle lifetime across independent readers.
#[cfg(test)]
mod tests;

use parser::Parser;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

/// Diagnostic with the original XML source location, including failures deferred until reading.
#[derive(Debug)]
pub(crate) struct Fault {
    /// Explanation sent to the Candle parser exception.
    pub(crate) message: String,
    /// One-based line where the error was detected.
    pub(crate) line: usize,
    /// One-based column on the reported line.
    pub(crate) column: usize,
}

/// Construct diagnostics for native input and parser failures.
impl Fault {
    /// Associate a message with its line and column before crossing the runtime boundary.
    pub(crate) fn new(message: impl Into<String>, line: usize, column: usize) -> Self {
        Self {
            message: message.into(),
            line,
            column,
        }
    }
}

/// Shared state for one parser or a deferred error from opening its source.
type Reader = Arc<Mutex<Result<Parser, Fault>>>;
/// Maps opaque numeric handles to independently synchronized readers.
#[derive(Default)]
struct Registry {
    /// Most recently allocated handle, incremented before insertion.
    next: i64,
    /// Readers awaiting further requests, indexed by handle.
    readers: HashMap<i64, Reader>,
}
/// Process-wide handle table. Individual parsers use their own locks.
static REGISTRY: LazyLock<Mutex<Registry>> = LazyLock::new(Mutex::default);

/// Lock the reader table and recover its contents if a previous holder panicked.
fn registry() -> MutexGuard<'static, Registry> {
    REGISTRY.lock().unwrap_or_else(|p| p.into_inner())
}

/// Mode 0 is already decoded text, 1 a filesystem path, 2 a Candle raw-byte
/// string. Input errors are delivered by read(), like syntax errors.
pub fn open(source: String, mode: i64, depth: i64, nodes: i64, bytes: i64) -> i64 {
    let parser = if !(1..=4096).contains(&depth)
        || !(1..=100_000_000).contains(&nodes)
        || !(1..=1_073_741_824).contains(&bytes)
    {
        Err(Fault::new("invalid XML depth, node or byte limit", 1, 1))
    } else {
        input::open(source, mode, bytes as usize)
            .map(|r| Parser::new(r, depth as usize, nodes as usize, bytes as usize))
    };
    let reader = Arc::new(Mutex::new(parser));
    let mut table = registry();
    table.next = table.next.checked_add(1).expect("exhausted XML handles");
    let id = table.next;
    table.readers.insert(id, reader);
    id
}

/// Encode one batch with its completion flag and optional positioned diagnostic.
fn response(events: Vec<Value>, fault: Option<Fault>, done: bool) -> String {
    let mut result = json!({"done": done});
    result["events"] = Value::Array(events);
    if let Some(e) = fault {
        result["error"] = Value::String(e.message);
        result["line"] = e.line.into();
        result["column"] = e.column.into();
    }
    result.to_string()
}

/// Batch a small number of flat events per crossing. The shared registry is
/// never locked around a file read. Release a terminal reader automatically.
pub fn read(id: i64, batch: i64) -> String {
    let reader = registry().readers.get(&id).cloned();
    let Some(reader) = reader else {
        return response(vec![], Some(Fault::new("XML reader is closed", 1, 1)), true);
    };
    let mut state = reader.lock().unwrap_or_else(|p| p.into_inner());
    let mut events = Vec::new();
    let mut done = false;
    let mut fault = None;
    for _ in 0..batch.clamp(1, 256) {
        match state.as_mut() {
            Ok(parser) => match parser.next() {
                Ok(Some(v)) => events.push(v),
                Ok(None) => {
                    done = true;
                    break;
                }
                Err(err) => {
                    fault = Some(err);
                    done = true;
                    break;
                }
            },
            Err(err) => {
                fault = Some(Fault::new(
                    std::mem::take(&mut err.message),
                    err.line,
                    err.column,
                ));
                done = true;
                break;
            }
        }
    }
    if done {
        close(id);
    }
    drop(state);
    response(events, fault, done)
}

/// Remove a reader from the table and drop the registry's reference outside the lock.
pub fn close(id: i64) {
    let removed = registry().readers.remove(&id);
    drop(removed);
}
