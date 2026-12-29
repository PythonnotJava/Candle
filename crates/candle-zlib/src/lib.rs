//! Managed, binary-safe compression shared by both Candle execution backends.
mod checksum;
mod codec;

use candle_typed_data::Buffer;
pub use checksum::*;
use codec::Codec;
pub use codec::gzip_bytes;
use std::sync::{Mutex, OnceLock};
use zlib_rs::DeflateFlush;

/// The managed resource owns all stream history, never a borrowed Candle address.
pub struct Stream(Mutex<Result<Codec, String>>);

impl std::fmt::Debug for Stream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<zlib>")
    }
}

impl PartialEq for Stream {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl Stream {
    /// A safe fallback for invalid handles supplied by external declarations.
    pub fn invalid() -> &'static Self {
        static INVALID: OnceLock<Stream> = OnceLock::new();
        INVALID.get_or_init(|| Self(Mutex::new(Err("Invalid zlib handle".into()))))
    }

    /// Serialize access and immediately release history on finish or failure.
    fn with<T>(
        &self,
        finish: bool,
        f: impl FnOnce(&mut Codec) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut state = self.0.lock().map_err(|_| "Unavailable zlib stream")?;
        let codec = state.as_mut().map_err(|e| e.clone())?;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(codec)))
            .unwrap_or_else(|_| Err("Compression engine failed".into()));
        if finish || result.is_err() {
            *state = Err("Zlib stream is closed".into());
        }
        result
    }
}

/// Open a stream after validating format, level, strategy and total output limit.
pub fn cz_open(encode: bool, format: i64, level: i64, strategy: i64, maximum: i64) -> Stream {
    Stream(Mutex::new(Codec::new(
        encode, format, level, strategy, maximum,
    )))
}

/// Read the constructor diagnostic without global state.
pub fn cz_error(stream: &Stream) -> String {
    match stream.0.lock() {
        Ok(state) => state.as_ref().err().cloned().unwrap_or_default(),
        Err(_) => "Unavailable zlib stream".into(),
    }
}

/// Drop pending input and release the stream even when no trailer was received.
pub fn cz_close(stream: &Stream) -> bool {
    if let Ok(mut state) = stream.0.lock() {
        if state.is_ok() {
            *state = Err("Zlib stream is closed".into());
        }
        return true;
    }
    false
}

/// Snapshot a dictionary before any input can change its contents.
pub fn cz_dict(stream: &Stream, bytes: &Buffer, at: i64, len: i64) -> String {
    stream
        .with(false, |codec| {
            bytes
                .read(at, len, |b| codec.dictionary(b))
                .ok_or("Invalid dictionary view")?
        })
        .err()
        .unwrap_or_default()
}

/// Process a bounded view and transfer ownership of the resulting packed bytes.
pub fn cz_push(stream: &Stream, bytes: &Buffer, at: i64, len: i64, finish: bool) -> Buffer {
    let flush = if finish {
        DeflateFlush::Finish
    } else {
        DeflateFlush::NoFlush
    };
    stream
        .with(finish, |codec| {
            bytes
                .read(at, len, |data| codec.process(data, flush))
                .ok_or("Invalid input view")?
        })
        .map(Buffer::new)
        .unwrap_or_else(Buffer::failed)
}

/// Flush pending encoder output or require a complete, validated stream.
pub fn cz_drain(stream: &Stream, finish: bool) -> Buffer {
    let flush = if finish {
        DeflateFlush::Finish
    } else {
        DeflateFlush::SyncFlush
    };
    stream
        .with(finish, |codec| codec.process(&[], flush))
        .map(Buffer::new)
        .unwrap_or_else(Buffer::failed)
}

/// Use one ABI definition for native code and the interpreter.
#[macro_export]
macro_rules! zlib_abi {
    ($bind:ident) => {
        $bind! {
            candle_zlib;
            cz_open(encode:B,format:I,level:I,strategy:I,maximum:I)->Z;
            cz_error(stream:Z)->S;
            cz_close(stream:Z)->B;
            cz_dict(stream:Z,bytes:O,at:I,len:I)->S;
            cz_push(stream:Z,bytes:O,at:I,len:I,finish:B)->O;
            cz_drain(stream:Z,finish:B)->O;
            cz_checksum(bytes:O,at:I,len:I,initial:I,crc:B)->I;
            cz_combine(left:I,right:I,len:I,crc:B)->I;
        }
    };
}
