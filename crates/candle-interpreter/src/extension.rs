//! Interpreter adapters use the same versioned host callbacks as static packages.
//! Each CLI execution owns its plug-ins. A check or an unused import never loads code.
use super::{RuntimeError, Value};
use libloading::Library;
use std::{cell::RefCell, collections::BTreeMap, path::PathBuf, rc::Rc};
#[allow(dead_code)]
mod abi {
    include!("../../../include/candle/abi.rs");
}
use abi::*;
#[derive(Default)]
struct Plugins {
    symbols: BTreeMap<String, PathBuf>,
    libraries: BTreeMap<PathBuf, Library>,
}
thread_local! {static PLUGINS:RefCell<Plugins>=RefCell::new(Plugins::default());}
pub(super) struct Scope;
impl Drop for Scope {
    fn drop(&mut self) {
        PLUGINS.set(Plugins::default());
    }
}
pub(super) fn install(paths: &BTreeMap<String, PathBuf>) -> Scope {
    PLUGINS.with_borrow_mut(|p| p.symbols = paths.clone());
    Scope
}
#[derive(Default)]
struct State {
    output: Option<Value>,
    error: Option<RuntimeError>,
    // The pointed-to elements must remain valid across subsequent argument views.
    arrays: Vec<Vec<f64>>,
}
unsafe extern "C" fn view(ctx: Obj, obj: Obj, kind: u32) -> View {
    match (kind, unsafe { obj.cast::<Value>().as_ref() }) {
        (TEXT, Some(Value::String(s))) => View::from_slice(s.as_bytes()),
        (DOUBLES, Some(Value::List(list))) => {
            let mut data = Vec::new();
            for item in list.borrow().iter() {
                match item {
                    Value::Int(i) => data.push(*i as f64),
                    Value::Double(d) => data.push(*d),
                    _ => return View::none(),
                }
            }
            let v = View::from_slice(&data);
            unsafe { &mut *ctx.cast::<State>() }.arrays.push(data);
            v
        }
        _ => View::none(),
    }
}
unsafe extern "C" fn store(ctx: Obj, target: Obj, kind: u32, data: *const u8, n: usize) -> Obj {
    let state = unsafe { &mut *ctx.cast::<State>() };
    let bytes = || unsafe { std::slice::from_raw_parts(data, n) };
    let text = || String::from_utf8_lossy(bytes()).into_owned();
    let v = match kind {
        TEXT => Value::String(text()),
        DOUBLES | INTS => {
            let items = unsafe { std::slice::from_raw_parts(data.cast::<u64>(), n) };
            Value::list(
                items
                    .iter()
                    .map(|&v| {
                        if kind == INTS {
                            Value::Int(v as i64)
                        } else {
                            Value::Double(f64::from_bits(v))
                        }
                    })
                    .collect(),
            )
        }
        BYTES | FAILED_BUFFER => Value::NativeBytes(Rc::new(if kind == BYTES {
            candle_typed_data::Buffer::new(bytes().to_vec())
        } else {
            candle_typed_data::Buffer::failed(text())
        })),
        WRITE => {
            if let Some(Value::NativeBytes(buf)) = unsafe { target.cast::<Value>().as_ref() } {
                if buf
                    .write(0, n as i64, |s| s.copy_from_slice(bytes()))
                    .is_some()
                {
                    return target;
                }
            }
            return std::ptr::null_mut();
        }
        _ => {
            state.error = Some(RuntimeError::typed(
                if kind == RANGE {
                    "RangeError"
                } else {
                    "TypeAssertionError"
                },
                text(),
            ));
            return std::ptr::null_mut();
        }
    };
    state.output = Some(v);
    ctx
}
unsafe extern "C" fn read(obj: Obj, start: i64, len: i64, visit: Visit, ctx: Obj) -> bool {
    if let Some(Value::NativeBytes(buf)) = unsafe { obj.cast::<Value>().as_ref() } {
        return buf
            .read(start, len, |s| unsafe { visit(ctx, s.as_ptr(), s.len()) })
            .is_some();
    }
    false
}
unsafe extern "C" fn blocking(job: Job, data: Obj) {
    unsafe { job(data) }
}
fn invoke(
    plugins: &mut Plugins,
    path: PathBuf,
    name: &str,
    args: &[Value],
) -> Result<Value, RuntimeError> {
    let fail = |msg: String| RuntimeError::new(format!("{} ({name}): {msg}", path.display()));
    // SAFETY: the resolver limits this to package-owned, trusted native libraries.
    // Slot pointers borrow the live argument slice for this synchronous call only.
    if !plugins.libraries.contains_key(&path) {
        let library = unsafe { Library::new(&path) }
            .map_err(|e| fail(format!("{e}. Build the package's interpreter plug-in.")))?;
        plugins.libraries.insert(path.clone(), library);
    }
    let dispatch = unsafe { plugins.libraries[&path].get::<Invoke>(b"candle_extension_v1\0") }
        .map_err(|e| fail(e.to_string()))?;
    let slots: Vec<_> = args
        .iter()
        .map(|v| match v {
            Value::Int(i) => Slot {
                kind: INT,
                bits: *i as u64,
            },
            Value::Double(d) => Slot {
                kind: DOUBLE,
                bits: d.to_bits(),
            },
            Value::Bool(b) => Slot {
                kind: BOOL,
                bits: *b as u64,
            },
            _ => Slot {
                kind: OBJECT,
                bits: std::ptr::from_ref(v) as u64,
            },
        })
        .collect();
    let mut state = State::default();
    let host = Host {
        ctx: (&raw mut state).cast(),
        view,
        store,
        read,
        blocking,
    };
    let mut out = Slot {
        kind: OBJECT,
        bits: 0,
    };
    if !unsafe {
        dispatch(
            &host,
            name.as_ptr(),
            name.len(),
            slots.as_ptr(),
            slots.len(),
            &mut out,
        )
    } {
        return Err(fail(
            "unsupported native signature or plug-in failure".into(),
        ));
    }
    if let Some(err) = state.error {
        return Err(err);
    }
    match out.kind {
        INT => Ok(Value::Int(out.bits as i64)),
        DOUBLE => Ok(Value::Double(f64::from_bits(out.bits))),
        BOOL => Ok(Value::Bool(out.bits != 0)),
        OBJECT => state
            .output
            .ok_or_else(|| fail("missing object result".into())),
        _ => Err(fail("invalid result kind".into())),
    }
}
pub(super) fn call(name: &str, args: &[Value]) -> Option<Result<Value, RuntimeError>> {
    PLUGINS.with_borrow_mut(|p| {
        let path = p.symbols.get(name)?.clone();
        if path.as_os_str().is_empty() {
            return Some(Err(RuntimeError::new(format!("missing native package provider for {name}"))));
        }
        Some(invoke(p, path, name, args))
    })
}
