// Versioned, synchronous C ABI. No Rust-owned allocations cross a library boundary.
// Object handles are borrowed from the caller. Buffers are accessed under the host lock.
use std::ffi::c_void;
pub type Obj = *mut c_void;
pub const TEXT: u32 = 1;
pub const DOUBLES: u32 = 2;
pub const INTS: u32 = 3;
pub const BYTES: u32 = 4;
pub const FAILED_BUFFER: u32 = 5;
pub const RANGE: u32 = 6;
pub const INVALID: u32 = 7;
pub const WRITE: u32 = 8;
#[repr(C)]
pub struct View {
    pub data: *const u8,
    pub len: usize,
}
impl View {
    pub fn none() -> Self {
        Self {
            data: std::ptr::null(),
            len: 0,
        }
    }
    pub fn from_slice<T>(data: &[T]) -> Self {
        Self {
            data: data.as_ptr().cast(),
            len: data.len(),
        }
    }
}
pub type Visit = unsafe extern "C" fn(Obj, *const u8, usize);
pub type Job = unsafe extern "C" fn(Obj);
#[repr(C)]
pub struct Host {
    pub ctx: Obj,
    pub view: unsafe extern "C" fn(Obj, Obj, u32) -> View,
    pub store: unsafe extern "C" fn(Obj, Obj, u32, *const u8, usize) -> Obj,
    pub read: unsafe extern "C" fn(Obj, i64, i64, Visit, Obj) -> bool,
    pub blocking: unsafe extern "C" fn(Job, Obj),
}
pub const OBJECT: u32 = 0;
pub const INT: u32 = 1;
pub const DOUBLE: u32 = 2;
pub const BOOL: u32 = 3;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Slot {
    pub kind: u32,
    pub bits: u64,
}
pub type Invoke =
    unsafe extern "C" fn(*const Host, *const u8, usize, *const Slot, usize, *mut Slot) -> bool;
