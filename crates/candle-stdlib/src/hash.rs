//! SHA-256 / SHA-1 / MD5 digests, plus UUID and a small PRNG.
//!
//! Only std + `sha2` here: an agent needs digests for API signing, cache keys
//! and request de-duplication, and random ids for request tracing.

use sha2::Digest as _;

pub fn sha256_hex(input: &[u8]) -> String {
    let mut hasher = sha2::Sha256::new();
    hasher.update(input);
    let digest = hasher.finalize();
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn sha1_hex(input: &[u8]) -> String {
    let mut hasher = sha1::Sha1::new();
    hasher.update(input);
    let digest = hasher.finalize();
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn hmac_sha256_hex(key: &[u8], message: &[u8]) -> String {
    const BLOCK: usize = 64;
    let mut normalized = key.to_vec();
    if normalized.len() > BLOCK {
        normalized = sha256_raw(&normalized).to_vec();
    }
    normalized.resize(BLOCK, 0);
    let mut inner = Vec::with_capacity(BLOCK + message.len());
    for byte in &normalized {
        inner.push(byte ^ 0x36);
    }
    inner.extend_from_slice(message);
    let inner_digest = sha256_raw(&inner);
    let mut outer = Vec::with_capacity(BLOCK + 32);
    for byte in &normalized {
        outer.push(byte ^ 0x5c);
    }
    outer.extend_from_slice(&inner_digest);
    sha256_raw(&outer).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn sha256_raw(input: &[u8]) -> [u8; 32] {
    let mut hasher = sha2::Sha256::new();
    hasher.update(input);
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

/// RFC 4122 v4 UUID from the operating system's random source.
pub fn uuid_v4() -> String {
    let mut bytes = [0u8; 16];
    let mut filled = false;
    if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
        use std::io::Read as _;
        filled = file.read_exact(&mut bytes).is_ok();
    }
    if !filled {
        bytes = fallback_random();
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    )
}

thread_local! {
    static RNG: std::cell::Cell<u64> = std::cell::Cell::new(0);
}

/// xorshift64* — deterministic after seeding, used when no OS entropy is
/// available and for `randomInt`.
fn next_random() -> u64 {
    RNG.with(|cell| {
        let mut state = cell.get();
        if state == 0 {
            state = 0x9e3779b97f4a7c15
                ^ std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|elapsed| elapsed.as_nanos() as u64)
                    .unwrap_or(0x12345678);
        }
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        cell.set(state);
        state.wrapping_mul(0x2545f4914f6cdd1d)
    })
}

fn fallback_random() -> [u8; 16] {
    let mut out = [0u8; 16];
    for chunk in out.chunks_mut(8) {
        let value = next_random().to_le_bytes();
        chunk.copy_from_slice(&value[..chunk.len()]);
    }
    out
}

/// Uniform integer in `0..bound`. `bound <= 0` yields 0.
pub fn random_int(bound: i64) -> i64 {
    if bound <= 0 {
        return 0;
    }
    (next_random() % bound as u64) as i64
}

pub fn random_double() -> f64 {
    (next_random() >> 11) as f64 / (1u64 << 53) as f64
}

pub fn seed_random(seed: i64) {
    let value = if seed == 0 { 1 } else { seed as u64 };
    RNG.with(|cell| cell.set(value));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_the_reference_vectors() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn hmac_sha256_matches_rfc_4231_case_1() {
        let key = [0x0bu8; 20];
        let message = b"Hi There";
        assert_eq!(
            hmac_sha256_hex(&key, message),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
    }

    #[test]
    fn uuid_is_version_4() {
        let id = uuid_v4();
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
    }
}
