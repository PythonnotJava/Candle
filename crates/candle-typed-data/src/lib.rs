//! Compact, fixed-size byte storage shared by Candle's native and interpreted backends.
use std::io::Read;
use std::sync::RwLock;
pub mod panum;
pub use panum::pt_tensor;
mod fixed;
pub use fixed::*;

/// Bound a single allocation before converting a signed Candle length to usize.
pub const LIMIT: usize = 512 * 1024 * 1024;

/// A GC-owned allocation. Views keep the owner alive and never cache raw addresses.
#[derive(Debug)]
pub struct Buffer {
    bytes: RwLock<Vec<u8>>,
    size: usize,
    error: String,
}

impl PartialEq for Buffer {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl Buffer {
    /// Move a codec or file result into the heap without copying its payload.
    pub fn new(data: Vec<u8>) -> Self {
        if data.len() > LIMIT {
            return Self::failed("Buffer exceeds 512 MiB");
        }
        Self {
            size: data.len(),
            bytes: RwLock::new(data),
            error: String::new(),
        }
    }

    /// Carry a diagnostic across the ABI without process-global last-error state.
    pub fn failed(message: impl ToString) -> Self {
        Self {
            bytes: RwLock::new(Vec::new()),
            size: 0,
            error: message.to_string(),
        }
    }

    /// Number of bytes in the allocation.
    pub fn size(&self) -> usize {
        self.size
    }

    /// Borrow a checked subrange only for the duration of the callback.
    pub fn read<T>(&self, start: i64, len: i64, f: impl FnOnce(&[u8]) -> T) -> Option<T> {
        let r = self.range(start, len)?;
        let lock = self.bytes.read().ok()?;
        Some(f(&lock[r]))
    }

    /// Mutate a bounded subrange without changing the allocation's length.
    pub fn write<T>(&self, start: i64, len: i64, f: impl FnOnce(&mut [u8]) -> T) -> Option<T> {
        let r = self.range(start, len)?;
        let mut lock = self.bytes.write().ok()?;
        Some(f(&mut lock[r]))
    }

    /// Prevent negative indices, overflow and slicing past the allocation.
    fn range(&self, start: i64, len: i64) -> Option<std::ops::Range<usize>> {
        let start = usize::try_from(start).ok()?;
        let end = start.checked_add(usize::try_from(len).ok()?)?;
        (end <= self.size).then_some(start..end)
    }
}

/// Create a zero-initialized region.
pub fn td_alloc(n: i64) -> Buffer {
    if !(0..=LIMIT as i64).contains(&n) {
        return Buffer::failed("Invalid byte length");
    }
    let mut bytes = Vec::new();
    if bytes.try_reserve_exact(n as usize).is_err() {
        return Buffer::failed("Byte allocation failed");
    }
    bytes.resize(n as usize, 0);
    Buffer::new(bytes)
}

/// Report the allocation's full length.
pub fn td_length(b: &Buffer) -> i64 {
    b.size as i64
}

/// Explain a failed read or allocation.
pub fn td_error(b: &Buffer) -> String {
    b.error.clone()
}

/// Read directly into compact storage, including embedded NUL and invalid UTF-8.
pub fn td_read_file(path: &str) -> Buffer {
    let read = || -> std::io::Result<Vec<u8>> {
        let f = std::fs::File::open(path)?;
        if f.metadata()?.len() > LIMIT as u64 {
            return Err(std::io::Error::other("File exceeds 512 MiB"));
        }
        let mut data = Vec::new();
        f.take(LIMIT as u64 + 1).read_to_end(&mut data)?;
        Ok(data)
    };
    read().map(Buffer::new).unwrap_or_else(Buffer::failed)
}

/// Write only the selected bytes. Success is represented by the empty string.
pub fn td_write_file(b: &Buffer, start: i64, len: i64, path: &str) -> String {
    b.read(start, len, |data| {
        std::fs::write(path, data)
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default()
    })
    .unwrap_or_else(|| "Invalid output range".into())
}

/// Copy between buffers in deterministic lock order, using memmove for aliases.
pub fn td_copy(dst: &Buffer, to: i64, src: &Buffer, from: i64, n: i64) -> bool {
    let (Some(d), Some(s)) = (dst.range(to, n), src.range(from, n)) else {
        return false;
    };
    if std::ptr::eq(dst, src) {
        return dst
            .bytes
            .write()
            .map(|mut bytes| bytes.copy_within(s, d.start))
            .is_ok();
    }
    if std::ptr::from_ref(dst) < std::ptr::from_ref(src) {
        dst.write(to, n, |out| {
            src.read(from, n, |input| out.copy_from_slice(input))
        })
        .flatten()
        .is_some()
    } else {
        src.read(from, n, |input| {
            dst.write(to, n, |out| out.copy_from_slice(input))
        })
        .flatten()
        .is_some()
    }
}

/// The sign of the width selects sign extension. Endian 0 is big, 1 little.
#[inline]
fn unpack(s: &[u8], kind: i64, order: i64) -> i64 {
    let mut raw = [0u8; 8];
    if order == 1 {
        raw[..s.len()].copy_from_slice(s);
    } else {
        for (o, i) in raw.iter_mut().zip(s.iter().rev()) {
            *o = *i;
        }
    }
    let value = i64::from_le_bytes(raw);
    if kind >= 0 {
        return value;
    }
    let shift = 64 - s.len() * 8;
    (value << shift) >> shift
}

/// Validate a scalar format even when called directly through FFI.
fn width(kind: i64) -> Option<i64> {
    match kind.unsigned_abs() {
        1 | 2 | 4 | 8 => Some(kind.abs()),
        _ => None,
    }
}

/// Read an unaligned integer with explicit byte order.
pub fn td_get_i(b: &Buffer, at: i64, kind: i64, order: i64) -> i64 {
    width(kind)
        .and_then(|w| b.read(at, w, |s| unpack(s, kind, order)))
        .unwrap_or_default()
}

/// Store only the low bits of the integer.
pub fn td_put_i(b: &Buffer, at: i64, kind: i64, order: i64, value: i64) -> bool {
    let Some(n) = width(kind) else { return false };
    b.write(at, n, |out| {
        if order == 1 {
            out.copy_from_slice(&value.to_le_bytes()[..n as usize]);
        } else {
            out.copy_from_slice(&value.to_be_bytes()[8 - n as usize..]);
        }
    })
    .is_some()
}

/// Round a component to exactly IEEE binary32 before exposing it as a Candle double.
pub fn td_f32(v: f64) -> f64 {
    v as f32 as f64
}

/// Truncate an arithmetic lane to a signed 32-bit result.
pub fn td_i32(v: i64) -> i64 {
    v as i32 as i64
}

/// Convert a floating-point value to its IEEE storage bits.
fn bits(v: f64, n: i64) -> i64 {
    if n == 4 {
        (v as f32).to_bits() as i64
    } else {
        v.to_bits() as i64
    }
}

/// Decode IEEE storage bits without numeric conversion of the integer payload.
fn float(raw: i64, n: i64) -> f64 {
    if n == 4 {
        f32::from_bits(raw as u32) as f64
    } else {
        f64::from_bits(raw as u64)
    }
}

/// Load a possibly unaligned IEEE float.
pub fn td_get_f(b: &Buffer, at: i64, n: i64, order: i64) -> f64 {
    float(td_get_i(b, at, n, order), n)
}

/// Store a possibly unaligned IEEE float.
pub fn td_put_f(b: &Buffer, at: i64, n: i64, order: i64, value: f64) -> bool {
    td_put_i(b, at, n, order, bits(value, n))
}

/// Fill a typed region under one exclusive guard.
pub fn td_fill_i(b: &Buffer, at: i64, count: i64, kind: i64, value: i64) -> bool {
    let Some(n) = width(kind) else { return false };
    let Some(len) = n.checked_mul(count) else {
        return false;
    };
    let bytes = value.to_le_bytes();
    b.write(at, len, |out| {
        if n == 1 {
            out.fill(bytes[0]);
        } else {
            for item in out.chunks_exact_mut(n as usize) {
                item.copy_from_slice(&bytes[..n as usize]);
            }
        }
    })
    .is_some()
}

/// Repeat an IEEE scalar with one buffer acquisition.
pub fn td_fill_f(b: &Buffer, at: i64, count: i64, n: i64, value: f64) -> bool {
    td_fill_i(b, at, count, n, bits(value, n))
}

/// Reduce packed integers with signed interpretation and wrapping 64-bit arithmetic.
pub fn td_sum_i(b: &Buffer, at: i64, count: i64, kind: i64) -> i64 {
    let Some(n) = width(kind) else { return 0 };
    b.read(at, n.saturating_mul(count), |s| {
        if kind == 1 {
            return s.iter().map(|x| *x as i64).sum();
        }
        s.chunks_exact(n as usize)
            .fold(0i64, |sum, x| sum.wrapping_add(unpack(x, kind, 1)))
    })
    .unwrap_or_default()
}

/// Sum packed floating-point data in eight independent lanes.
pub fn td_sum_f(b: &Buffer, at: i64, count: i64, n: i64) -> f64 {
    if n != 4 && n != 8 {
        return 0.0;
    }
    b.read(at, n.saturating_mul(count), |s| {
        let mut sum = [0.0; 8];
        for (i, x) in s.chunks_exact(n as usize).enumerate() {
            sum[i % 8] += float(unpack(x, n, 1), n);
        }
        sum.iter().sum()
    })
    .unwrap_or_default()
}

/// Pack plain list slots in one pass. Numeric Candle lists store 64-bit slots.
pub fn td_pack_i(src: &[u64], n: i64, clamped: bool) -> Buffer {
    if width(n) != Some(n) || src.len() > LIMIT / n as usize {
        return Buffer::failed("Invalid integer list size");
    }
    if n == 1 {
        return Buffer::new(if clamped {
            src.iter()
                .map(|x| (*x as i64).clamp(0, 255) as u8)
                .collect()
        } else {
            src.iter().map(|x| *x as u8).collect()
        });
    }
    let mut bytes = Vec::with_capacity(src.len() * n as usize);
    for value in src {
        bytes.extend_from_slice(&value.to_le_bytes()[..n as usize]);
    }
    Buffer::new(bytes)
}

/// Convert double slots to the target IEEE precision while writing the output.
pub fn td_pack_f(src: &[u64], n: i64) -> Buffer {
    if n == 8 {
        return td_pack_i(src, 8, false);
    }
    if n != 4 || src.len() > LIMIT / 4 {
        return Buffer::failed("Invalid float list size");
    }
    let mut bytes = Vec::with_capacity(src.len() * 4);
    for &raw in src {
        bytes.extend_from_slice(&(f64::from_bits(raw) as f32).to_le_bytes());
    }
    Buffer::new(bytes)
}

/// Scale contiguous scalars or vector lanes without boxing each vector.
pub fn td_scale_f(b: &Buffer, at: i64, len: i64, n: i64, factor: f64) -> bool {
    if (n != 4 && n != 8) || len % n != 0 {
        return false;
    }
    b.write(at, len, |data| {
        if n == 8 {
            for chunk in data.chunks_exact_mut(8) {
                let v = f64::from_le_bytes(chunk.try_into().unwrap());
                chunk.copy_from_slice(&(v * factor).to_le_bytes());
            }
        } else {
            for chunk in data.chunks_exact_mut(4) {
                let v = f32::from_le_bytes(chunk.try_into().unwrap());
                chunk.copy_from_slice(&((v as f64 * factor) as f32).to_le_bytes());
            }
        }
    })
    .is_some()
}

/// Format high-bit values without losing precision to a floating-point conversion.
pub fn td_unsigned(v: i64) -> String {
    (v as u64).to_string()
}

/// Encode UTF-8 without first widening bytes into a list of Candle integers.
pub fn td_utf8(text: &str) -> Buffer {
    if text.len() > LIMIT { return Buffer::failed("Text exceeds 512 MiB"); }
    Buffer::new(text.as_bytes().to_vec())
}

/// Empty output for a nonempty view signals invalid UTF-8 to the checked wrapper.
pub fn td_text(bytes: &Buffer, at: i64, len: i64, strict: bool) -> String {
    bytes.read(at, len, |data| {
        if strict {
            std::str::from_utf8(data).unwrap_or_default().to_owned()
        } else {
            String::from_utf8_lossy(data).into_owned()
        }
    }).unwrap_or_default()
}

/// Declare the package ABI once for the runtime and the interpreter.
#[macro_export]
macro_rules! typed_data_abi {
    ($bind:ident) => {
        $bind! {
            candle_typed_data;
            td_fx_calc(a:I,b:I,kind:I,op:I,mode:I)->I;
            td_fx_cast(value:I,src:I,dst:I,mode:I)->I;
            td_fx_from_f(value:D,dst:I,mode:I)->I;
            td_fx_to_f(value:I,src:I)->D;
            td_fx_compare(a:I,b:I,kind:I)->I;
            td_fx_round(value:D,kind:I)->D;
            td_fx_bits(value:D,kind:I)->I;
            td_fx_float(value:I,kind:I)->D;
            td_alloc(n:I)->O;
            td_utf8(text:S)->O;
            td_text(bytes:O,at:I,len:I,strict:B)->S;
            td_pack_i(src:L,n:I,clamped:B)->O;
            td_pack_f(src:F,n:I)->O;
            td_scale_f(b:O,at:I,len:I,n:I,factor:D)->B;
            td_unsigned(v:I)->S;
            td_length(b:O)->I;
            td_error(b:O)->S;
            td_read_file(path:S)->O;
            td_write_file(b:O,start:I,len:I,path:S)->S;
            td_copy(dst:O,to:I,src:O,from:I,n:I)->B;
            td_get_i(b:O,at:I,kind:I,order:I)->I;
            td_put_i(b:O,at:I,kind:I,order:I,value:I)->B;
            td_f32(v:D)->D;
            td_i32(v:I)->I;
            td_get_f(b:O,at:I,n:I,order:I)->D;
            td_put_f(b:O,at:I,n:I,order:I,value:D)->B;
            td_fill_i(b:O,at:I,count:I,kind:I,value:I)->B;
            td_fill_f(b:O,at:I,count:I,n:I,value:D)->B;
            td_sum_i(b:O,at:I,count:I,kind:I)->I;
            td_sum_f(b:O,at:I,count:I,n:I)->D;
        }
    };
}
