//! Shared WebAssembly execution for both Candle backends.
//! No managed heap pointer or guest address survives the synchronous call boundary.
mod access;
mod execution;
mod host;

pub use access::*;
use anyhow::{Context, Result, anyhow, bail, ensure};
use candle_typed_data::Buffer;
pub use execution::*;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use wasmtime::{
    Config, Engine, ExternType, Instance, Linker, Memory, Module, Store, StoreLimits,
    StoreLimitsBuilder, Val, ValType,
};

const MAX_BINARY: usize = 64 * 1024 * 1024;
const MAX_TRANSFER: usize = 512 * 1024 * 1024;
const EPOCH_MS: u64 = 5;

fn engine() -> Result<&'static Engine> {
    static ENGINE: OnceLock<Result<Engine, String>> = OnceLock::new();
    ENGINE
        .get_or_init(|| {
            let mut config = Config::new();
            config
                .consume_fuel(true)
                .epoch_interruption(true)
                .wasm_multi_memory(false)
                .wasm_memory64(false)
                .memory_reservation(0)
                .memory_guard_size(65536);
            Engine::new(&config).map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(|e| anyhow!("{e}"))
}

/// The clock sleeps when no timed guest call is in progress.
struct Timer;
static TIMED: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());
impl Timer {
    fn start(ms: u64) -> Result<Option<Self>> {
        if ms == 0 {
            return Ok(None);
        }
        static RUN: OnceLock<Result<(), String>> = OnceLock::new();
        let e = engine()?;
        RUN.get_or_init(|| {
            std::thread::Builder::new()
                .name("candle-wasm-clock".into())
                .spawn(move || {
                    loop {
                        let guard = TIMED.0.lock().unwrap();
                        drop(TIMED.1.wait_while(guard, |count| *count == 0).unwrap());
                        std::thread::sleep(std::time::Duration::from_millis(EPOCH_MS));
                        e.increment_epoch();
                    }
                })
                .map(|_| ())
                .map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(|e| anyhow!("{e}"))?;
        *TIMED.0.lock().unwrap() += 1;
        TIMED.1.notify_one();
        Ok(Some(Self))
    }
}
impl Drop for Timer {
    fn drop(&mut self) {
        *TIMED.0.lock().unwrap() -= 1;
    }
}

#[derive(Clone)]
enum Payload {
    Module(Arc<Module>),
    Pool(Arc<Pool>),
    Values(Vec<Scalar>),
    Text(String),
    Closed,
}

#[derive(Clone, Copy)]
struct Scalar {
    kind: i64,
    bits: i64,
}

/// Managed opaque object. Dropping the last reference releases code, stores and memory.
pub struct Resource(Mutex<Result<Payload, String>>);
impl std::fmt::Debug for Resource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<wasm>")
    }
}
impl PartialEq for Resource {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}
impl Resource {
    fn make(f: impl FnOnce() -> Result<Payload>) -> Self {
        let value = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
            .unwrap_or_else(|_| Err(anyhow!("WebAssembly execution aborted")))
            .map_err(|e| match e.downcast_ref::<wasmtime::Trap>() {
                Some(wasmtime::Trap::Interrupt) => format!("WebAssembly timeout: {e:#}"),
                Some(wasmtime::Trap::OutOfFuel) => format!("WebAssembly fuel exhausted: {e:#}"),
                _ => format!("{e:#}"),
            });
        Resource(Mutex::new(value))
    }
    fn get(&self) -> Result<Payload> {
        let item = self
            .0
            .lock()
            .map_err(|_| anyhow!("unavailable WebAssembly resource"))?;
        match item.as_ref() {
            Ok(Payload::Closed) => bail!("WebAssembly resource is closed"),
            Ok(v) => Ok(v.clone()),
            Err(e) => bail!("{e}"),
        }
    }
    fn module(&self) -> Result<Arc<Module>> {
        match self.get()? {
            Payload::Module(m) => Ok(m),
            _ => bail!("expected compiled module"),
        }
    }
    fn pool(&self) -> Result<Arc<Pool>> {
        match self.get()? {
            Payload::Pool(p) => Ok(p),
            _ => bail!("expected an instance or pool"),
        }
    }
    /// A stable diagnostic for invalid objects passed through a raw external declaration.
    pub fn invalid() -> &'static Self {
        static INVALID: OnceLock<Resource> = OnceLock::new();
        INVALID.get_or_init(|| Resource(Mutex::new(Err("invalid WebAssembly handle".into()))))
    }
}

/// Validate the binary without executing or compiling its start function.
pub fn cw_validate(b: &Buffer, at: i64, len: i64) -> bool {
    b.read(at, len, |bytes| {
        bytes.len() <= MAX_BINARY && engine().is_ok_and(|e| Module::validate(e, bytes).is_ok())
    })
    .unwrap_or(false)
}

/// Compile only a bounded binary view. No serialized native code is accepted.
pub fn cw_compile(b: &Buffer, at: i64, len: i64) -> Resource {
    Resource::make(|| {
        ensure!(
            (0..=MAX_BINARY as i64).contains(&len),
            "module exceeds 64 MiB"
        );
        let bytes = b
            .read(at, len, |data| data.to_vec())
            .context("invalid module byte view")?;
        Ok(Payload::Module(Arc::new(Module::from_binary(
            engine()?,
            &bytes,
        )?)))
    })
}

/// Compile a WebAssembly text module.
pub fn cw_wat(text: &str) -> Resource {
    Resource::make(|| {
        ensure!(text.len() <= MAX_BINARY, "module exceeds 64 MiB");
        Ok(Payload::Module(Arc::new(Module::new(engine()?, text)?)))
    })
}

/// Errors belong to each operation, so parallel callers cannot overwrite them.
pub fn cw_error(r: &Resource) -> String {
    match r.0.lock() {
        Ok(v) => v.as_ref().err().cloned().unwrap_or_default(),
        Err(_) => "unavailable WebAssembly resource".into(),
    }
}

/// Explicit close is idempotent. Running calls retain their own lease.
pub fn cw_close(r: &Resource) -> bool {
    if let Ok(mut v) = r.0.lock() {
        if v.is_ok() {
            *v = Ok(Payload::Closed);
        }
        return true;
    }
    false
}

/// Test whether the resource has been released.
pub fn cw_closed(r: &Resource) -> bool {
    r.get().is_err()
}

fn kind(t: &ValType) -> i64 {
    match t {
        ValType::I32 => 1,
        ValType::I64 => 2,
        ValType::F32 => 3,
        ValType::F64 => 4,
        _ => 0,
    }
}
fn scalar(v: &Val) -> Result<Scalar> {
    let (kind, bits) = match v {
        Val::I32(x) => (1, *x as i64),
        Val::I64(x) => (2, *x),
        Val::F32(x) => (3, *x as i64),
        Val::F64(x) => (4, *x as i64),
        _ => bail!("only i32, i64, f32 and f64 values are supported"),
    };
    Ok(Scalar { kind, bits })
}
fn from_raw(t: &ValType, raw: i64) -> Result<Val> {
    match t {
        ValType::I32 => Ok(Val::I32(
            i32::try_from(raw).context("i32 argument out of range")?,
        )),
        ValType::I64 => Ok(Val::I64(raw)),
        ValType::F32 => Ok(Val::F32(raw as u32)),
        ValType::F64 => Ok(Val::F64(raw as u64)),
        _ => bail!("unsupported WebAssembly type {t}"),
    }
}
fn number(x: i64) -> Payload {
    Payload::Values(vec![Scalar { kind: 2, bits: x }])
}
/// Get the number of returned values, including multi-value results.
pub fn cw_count(r: &Resource) -> i64 {
    let Ok(g) = r.0.lock() else { return 0 };
    if let Ok(Payload::Values(v)) = &*g {
        v.len() as i64
    } else {
        0
    }
}
/// Extract an exact numeric bit pattern or its kind.
pub fn cw_value(r: &Resource, i: i64, tag: bool) -> i64 {
    let Ok(g) = r.0.lock() else { return 0 };
    if let Ok(Payload::Values(values)) = &*g {
        if let Some(v) = values.get(i as usize) {
            return if tag { v.kind } else { v.bits };
        }
    }
    0
}
/// Read an operation's string result.
pub fn cw_text(r: &Resource) -> String {
    if let Ok(Payload::Text(text)) = r.get() {
        text
    } else {
        String::new()
    }
}
/// Preserve IEEE payloads crossing the Candle ABI.
pub fn cw_bits(value: f64, single: bool) -> i64 {
    if single {
        (value as f32).to_bits() as i64
    } else {
        value.to_bits() as i64
    }
}
/// Interpret an IEEE numeric result without lossy decimal conversion.
pub fn cw_float(raw: i64, single: bool) -> f64 {
    if single {
        f32::from_bits(raw as u32) as f64
    } else {
        f64::from_bits(raw as u64)
    }
}

/// Generate both backends from one signature table.
/// W denotes a GC-owned resource, K a synchronous integer host dispatcher.
#[macro_export]
macro_rules! wasm_abi {
    ($bind:ident) => {
        $bind! {
            candle_wasm;
            cw_validate(b:O,at:I,len:I)->B;
            cw_compile(b:O,at:I,len:I)->W;
            cw_wat(text:S)->W;
            cw_error(r:W)->S;
            cw_close(r:W)->B;
            cw_closed(r:W)->B;
            cw_count(r:W)->I;
            cw_value(r:W,i:I,tag:B)->I;
            cw_text(r:W)->S;
            cw_bits(value:D,single:B)->I;
            cw_float(raw:I,single:B)->D;
            cw_info(r:W,imports:B,index:I,field:I)->W;
            cw_transfer(r:W,name:S,offset:I,b:O,at:I,len:I,write:B)->W;
            cw_access(r:W,name:S,op:I,tag:I,bits:I)->W;
            cw_instantiate(m:W,settings:L,bindings:S,argv:S,callback:K)->W;
            cw_call(r:W,name:S,mode:I,slots:L,callback:K)->W;
        }
    };
}

macro_rules! primitive_names {
    ($pkg:ident; $($f:ident($($arg:ident:$kind:ident),*) -> $ret:ident;)*) => {
        /// Select the extended native runtime only for actual WebAssembly imports.
        pub fn is_wasm_primitive(name: &str) -> bool {
            matches!(name, $(stringify!($f))|*)
        }
    };
}
wasm_abi!(primitive_names);
