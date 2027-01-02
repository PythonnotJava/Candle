//! Native adapters for external functions declared in package modules.
//! No symbols are added to Candle's prelude or standard primitive table.
use super::{CandleObject, ObjectPayload, heap, heap_string, std_string};
use candle_typed_data::Buffer;

/// The generated caller roots argument objects until the native call returns.
pub unsafe fn storage<'a>(p: *mut CandleObject) -> &'a Buffer {
    if let Some(CandleObject {
        payload: ObjectPayload::NativeBytes(data),
        ..
    }) = unsafe { p.as_ref() }
    {
        return data;
    }
    static INVALID: std::sync::LazyLock<Buffer> =
        std::sync::LazyLock::new(|| Buffer::failed("Expected a byte buffer"));
    &INVALID
}

/// Borrow numeric slots while the call's list argument remains rooted.
pub unsafe fn slots<'a>(p: *mut CandleObject) -> &'a [u64] {
    match unsafe { p.as_ref() }.map(|o| &o.payload) {
        Some(ObjectPayload::List {
            elements,
            elements_are_references: false,
        }) => elements,
        _ => &[],
    }
}

/// Borrow a downcast managed resource. The caller must keep the object rooted.
pub unsafe fn resource<'a, T: 'static>(p: *mut CandleObject) -> Option<&'a T> {
    if let Some(CandleObject {
        payload: ObjectPayload::NativeResource(v),
        ..
    }) = unsafe { p.as_ref() }
    {
        return v.downcast_ref();
    }
    None
}

/// Store non-Candle state with no managed children and release it on collection.
pub fn managed<T: Send + Sync + 'static>(value: T) -> *mut CandleObject {
    heap()
        .lock()
        .unwrap()
        .allocate(ObjectPayload::NativeResource(Box::new(value)), 3)
}

/// Read a rooted Candle string for the duration of a native call.
pub unsafe fn string(p: *mut CandleObject) -> String {
    std_string(p)
}

/// Transfer owned text into a managed string.
pub fn text(s: String) -> *mut CandleObject {
    heap_string(s)
}

/// The callback signature is fixed by the standard module declaration. No guest
/// address can select a function pointer or outlive this synchronous call.
pub unsafe fn dispatch(p: *mut CandleObject, slot: i64, a: i64, b: i64) -> Result<i64, String> {
    let address = unsafe { super::parallel_closure(p) }.map_err(str::to_owned)?;
    let call: extern "C" fn(usize, i64, i64, i64) -> i64 = unsafe { std::mem::transmute(address) };
    let result = call(p as usize, slot, a, b);
    if super::candle_rt_exception_has() {
        return Err("host function threw".into());
    }
    Ok(result)
}

macro_rules! abi {
    (Z)=>{*mut CandleObject};
    (L)=>{*mut CandleObject}; (F)=>{*mut CandleObject};
    (I)=>{i64}; (D)=>{f64}; (B)=>{bool}; (S)=>{*mut CandleObject}; (O)=>{*mut CandleObject};
}
macro_rules! arg {
    (Z,$x:ident) => {
        unsafe {
            resource::<candle_zlib::Stream>($x)
                .unwrap_or_else(|| candle_zlib::Stream::invalid())
        }
    };
    (L,$x:ident) => {
        unsafe { slots($x) }
    };
    (F,$x:ident) => {
        unsafe { slots($x) }
    };
    (O,$x:ident) => {
        unsafe { storage($x) }
    };
    (S,$x:ident) => {
        &std_string($x)
    };
    ($k:ident,$x:ident) => {
        $x
    };
}
macro_rules! result {
    (Z,$x:ident) => {
        managed($x)
    };
    (O,$x:ident) => {
        heap()
            .lock()
            .unwrap()
            .allocate(ObjectPayload::NativeBytes(Box::new($x)), 3)
    };
    (S,$x:ident) => {
        heap_string($x)
    };
    ($k:ident,$x:ident) => {
        $x
    };
}
macro_rules! bind {
    ($pkg:ident; $($name:ident($($a:ident:$t:ident),*) -> $r:ident;)*)=>{
        $(
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name($($a:abi!($t)),*)->abi!($r) {
            let value=$pkg::$name($(arg!($t,$a)),*);
            result!($r,value)
        }
        )*
    };
}
candle_typed_data::typed_data_abi!(bind);

// Dense packed operations share Panum's worker limit and pool. A worker
// executing an outer parallel section stays serial here to avoid nesting.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pt_tensor(
    left: *mut CandleObject, la: i64, right: *mut CandleObject, ra: i64,
    kind: i64, op: i64, m: i64, k: i64, n: i64,
) -> *mut CandleObject {
    let a = unsafe { storage(left) };
    let b = unsafe { storage(right) };
    let run = |parallel| candle_typed_data::panum::compute(a, la, b, ra, kind, op, m, k, n, parallel);
    let work = m.saturating_mul(k).saturating_mul(n).max(0) as usize;
    let threshold = match (op, kind) {
        // Splitting these products duplicates SGEMM packing work. On small
        // inputs one contiguous product is cheaper than several tiny ones.
        (7, 9..=12) => 24 * 1024 * 1024,
        (6 | 7, _) => 524_288,
        _ => 131_072,
    };
    // Preserve the order of checked reductions without dispatching a serial
    // operation to the pool. Elementwise and matrix kernels split by rows.
    let value = if op == 4 || op == 5 {
        run(false)
    } else {
        super::panum_install(work, threshold, || run(true), || run(false))
    };
    result!(O, value)
}
candle_zlib::zlib_abi!(bind);
candle_crypto::crypto_abi!(bind);
use candle_stdlib::{system, system_process};
candle_stdlib::system_abi!(bind);
