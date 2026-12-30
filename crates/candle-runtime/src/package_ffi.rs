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
candle_zlib::zlib_abi!(bind);
candle_image::image_abi!(bind);
candle_media::audio_abi!(bind);

/// In-process waveform bridge for GUI consumers. Only a caller-owned slice
/// of peaks crosses the C ABI. The selected runtime owns the decoder.
///
/// # Safety
/// `path` must point to `len` readable UTF-8 bytes and `out` to `count`
/// writable f32 values. Buffers must be disjoint and valid for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn candle_rt_audio_peaks(
    path: *const u8,
    len: usize,
    out: *mut f32,
    count: usize,
) -> usize {
    if path.is_null() || out.is_null() || len == 0 || len > isize::MAX as usize
        || !(1..=1_048_576).contains(&count)
    {
        return 0;
    }
    let Ok(path) = std::str::from_utf8(unsafe { std::slice::from_raw_parts(path, len) }) else {
        return 0;
    };
    match candle_media::waveform(path, count) {
        Ok(wave) if wave.peaks.len() == count => {
            unsafe { std::ptr::copy_nonoverlapping(wave.peaks.as_ptr(), out, count) };
            count
        }
        _ => 0,
    }
}
