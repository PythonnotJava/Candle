//! Incremental checksums and ordered combination of separately processed chunks.
use candle_typed_data::Buffer;
use zlib_rs::{
    adler32::{adler32, adler32_combine},
    crc32::{crc32, crc32_combine},
};

/// Return a nonnegative 32-bit checksum, or -1 for invalid input.
pub fn cz_checksum(bytes: &Buffer, at: i64, len: i64, initial: i64, crc: bool) -> i64 {
    let Ok(initial) = u32::try_from(initial) else {
        return -1;
    };
    bytes
        .read(at, len, |data| {
            i64::from(if crc {
                crc32(initial, data)
            } else {
                adler32(initial, data)
            })
        })
        .unwrap_or(-1)
}

/// Combine in byte order using the length of the right-hand segment.
pub fn cz_combine(left: i64, right: i64, len: i64, crc: bool) -> i64 {
    let (Ok(a), Ok(b), Ok(len)) = (
        u32::try_from(left),
        u32::try_from(right),
        u64::try_from(len),
    ) else {
        return -1;
    };
    i64::from(if crc {
        crc32_combine(a, b, len)
    } else {
        adler32_combine(a, b, len)
    })
}
