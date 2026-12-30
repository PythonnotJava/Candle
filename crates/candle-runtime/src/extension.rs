//! Package-independent host services for linked extensions.
use super::{
    CandleObject, ObjectPayload, TYPE_RANGE_ERROR, TYPE_TYPE_ASSERTION_ERROR, heap_string,
    package_ffi, set_typed_exception, string_bytes,
};
#[allow(dead_code)]
mod abi {
    include!("../../../include/candle/abi.rs");
}
use abi::*;

unsafe extern "C" fn view(_: Obj, obj: Obj, kind: u32) -> View {
    let p = obj.cast::<CandleObject>();
    match kind {
        TEXT => string_bytes(p)
            .map(View::from_slice)
            .unwrap_or_else(View::none),
        DOUBLES => match unsafe { p.as_ref() }.map(|v| &v.payload) {
            Some(ObjectPayload::List {
                elements,
                elements_are_references: false,
            }) => View::from_slice(elements),
            _ => View::none(),
        },
        _ => View::none(),
    }
}

unsafe extern "C" fn store(_: Obj, target: Obj, kind: u32, data: *const u8, n: usize) -> Obj {
    let bytes = || unsafe { std::slice::from_raw_parts(data, n) };
    let text = || String::from_utf8_lossy(bytes()).into_owned();
    match kind {
        TEXT => heap_string(text()).cast(),
        DOUBLES | INTS => {
            // The facade supplies a new, correctly typed empty list. Never mutate inputs.
            if let Some(ObjectPayload::List {
                elements,
                elements_are_references: false,
            }) = unsafe { target.cast::<CandleObject>().as_mut() }.map(|v| &mut v.payload)
            {
                if elements.is_empty() {
                    elements.extend_from_slice(unsafe {
                        std::slice::from_raw_parts(data.cast::<u64>(), n)
                    });
                    return target;
                }
            }
            set_typed_exception(TYPE_TYPE_ASSERTION_ERROR, "Expected a fresh numeric list");
            std::ptr::null_mut()
        }
        BYTES | FAILED_BUFFER => {
            let buf = if kind == BYTES {
                candle_typed_data::Buffer::new(bytes().to_vec())
            } else {
                candle_typed_data::Buffer::failed(text())
            };
            super::heap()
                .lock()
                .unwrap()
                .allocate(ObjectPayload::NativeBytes(Box::new(buf)), 3)
                .cast()
        }
        WRITE => {
            if unsafe { package_ffi::storage(target.cast()) }
                .write(0, n as i64, |dst| dst.copy_from_slice(bytes()))
                .is_some()
            {
                target
            } else {
                std::ptr::null_mut()
            }
        }
        _ => {
            set_typed_exception(
                if kind == RANGE {
                    TYPE_RANGE_ERROR
                } else {
                    TYPE_TYPE_ASSERTION_ERROR
                },
                &text(),
            );
            std::ptr::null_mut()
        }
    }
}
unsafe extern "C" fn read(obj: Obj, start: i64, len: i64, visit: Visit, ctx: Obj) -> bool {
    unsafe { package_ffi::storage(obj.cast()) }
        .read(start, len, |s| unsafe { visit(ctx, s.as_ptr(), s.len()) })
        .is_some()
}
unsafe extern "C" fn parked(job: Job, data: Obj) {
    super::blocking_io(|| unsafe { job(data) });
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_extension_v1() -> *const Host {
    // The table has no per-call state. Each caller supplies its own rooted objects.
    static TABLE: NativeTable = NativeTable(Host {
        ctx: std::ptr::null_mut(),
        view,
        store,
        read,
        blocking: parked,
    });
    &TABLE.0
}
struct NativeTable(Host);
// SAFETY: ctx is always null and the function pointers are immutable.
unsafe impl Sync for NativeTable {}
