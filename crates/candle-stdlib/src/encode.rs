//! Text encodings an agent needs: base64, hex, percent-encoding and hashing.

use base64::Engine as _;

pub fn base64_encode(input: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(input)
}

pub fn base64_decode(text: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(text.trim().as_bytes())
        .unwrap_or_default()
}

pub fn base64url_encode(input: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(input)
}

pub fn base64url_decode(text: &str) -> Vec<u8> {
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(text.trim().as_bytes())
        .unwrap_or_default()
}

pub fn hex_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for byte in input {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

pub fn hex_decode(text: &str) -> Vec<u8> {
    let bytes: Vec<u8> = text.bytes().filter(|byte| !byte.is_ascii_whitespace()).collect();
    if bytes.len() % 2 != 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let value = |ch: u8| -> Option<u8> {
        match ch {
            b'0'..=b'9' => Some(ch - b'0'),
            b'a'..=b'f' => Some(ch - b'a' + 10),
            b'A'..=b'F' => Some(ch - b'A' + 10),
            _ => None,
        }
    };
    for pair in bytes.chunks(2) {
        let (Some(high), Some(low)) = (value(pair[0]), value(pair[1])) else {
            return Vec::new();
        };
        out.push(high << 4 | low);
    }
    out
}

/// RFC 3986 percent-encoding. `slot` is `"component"` (everything except
/// `A-Za-z0-9-_.~`) or `"path"` (also keeps `/`).
pub fn url_encode(text: &str, keep_path: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.as_bytes() {
        let ch = *byte as char;
        let unreserved =
            ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '~');
        if unreserved || (keep_path && ch == '/') {
            out.push(ch);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub fn url_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' if index + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).ok();
                if let Some(byte) = hex.and_then(|value| u8::from_str_radix(value, 16).ok()) {
                    out.push(byte);
                    index += 3;
                } else {
                    out.push(b'%');
                    index += 1;
                }
            }
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            other => {
                out.push(other);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Builds `a=1&b=2` style query strings from alternating name/value pairs.
pub fn query_string(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(name, value)| format!("{}={}", url_encode(name, false), url_encode(value, false)))
        .collect::<Vec<_>>()
        .join("&")
}

pub fn gzip(input: &[u8]) -> Vec<u8> {
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::io::Write as _;
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    if encoder.write_all(input).is_err() {
        return Vec::new();
    }
    encoder.finish().unwrap_or_default()
}

pub fn gunzip(input: &[u8]) -> Vec<u8> {
    use flate2::read::GzDecoder;
    use std::io::Read as _;
    let mut decoder = GzDecoder::new(input);
    let mut out = Vec::new();
    if decoder.read_to_end(&mut out).is_err() {
        return Vec::new();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trips() {
        assert_eq!(base64_encode(b"hi"), "aGk=");
        assert_eq!(base64_decode("aGk="), b"hi".to_vec());
    }

    #[test]
    fn hex_round_trips() {
        assert_eq!(hex_encode(b"\x00\xff"), "00ff");
        assert_eq!(hex_decode("00ff"), b"\x00\xff".to_vec());
    }

    #[test]
    fn url_encoding_escapes_spaces_and_slashes() {
        assert_eq!(url_encode("a b/c", false), "a%20b%2Fc");
        assert_eq!(url_encode("a b/c", true), "a%20b/c");
        assert_eq!(url_decode("a%20b%2Fc"), "a b/c");
    }
}
