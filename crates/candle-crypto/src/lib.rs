//! Binary-safe cryptography for native Candle programs and the interpreter.
//! Only checked views cross the ABI. Cryptographic operations live in ring,
//! RustCrypto and the official BLAKE3 implementation.
use candle_typed_data::{Buffer, LIMIT};
#[cfg(windows)]
pub mod windows;
use ring::{
    aead, digest, hkdf, hmac, pbkdf2,
    rand::{SecureRandom, SystemRandom},
    signature::{self, KeyPair},
};
use spki::{SubjectPublicKeyInfoRef, der::Decode};
use std::num::NonZeroU32;
use zeroize::Zeroizing;

type Output = Result<Vec<u8>, &'static str>;

fn output(f: impl FnOnce() -> Output) -> Buffer {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .unwrap_or(Err("Cryptography provider failed"))
        .map(Buffer::new)
        .unwrap_or_else(Buffer::failed)
}

/// OS randomness only. No deterministic fallback on failure.
pub fn ccr_random(length: i64) -> Buffer {
    output(|| {
        if !(0..=16_777_216).contains(&length) {
            return Err("Invalid random byte count");
        }
        let mut buf = vec![0; length as usize];
        SystemRandom::new()
            .fill(&mut buf)
            .map_err(|_| "OS randomness unavailable")?;
        Ok(buf)
    })
}

fn checked(b: &Buffer, at: i64, len: i64) -> Result<Zeroizing<Vec<u8>>, &'static str> {
    if !candle_typed_data::td_error(b).is_empty() {
        return Err("Invalid byte buffer");
    }
    b.read(at, len, |v| Zeroizing::new(v.to_vec()))
        .ok_or("Invalid byte view")
}

/// Borrow the main input once. No hashing of prefix or suffix bytes outside a view.
pub fn ccr_hash(name: &str, input: &Buffer, start: i64, len: i64) -> Buffer {
    output(|| {
        if !candle_typed_data::td_error(input).is_empty() {
            return Err("Invalid byte buffer");
        }
        input
            .read(start, len, |v| {
                use sha3::Digest;
                Ok(match name {
                    "sha256" => digest::digest(&digest::SHA256, v).as_ref().to_vec(),
                    "sha384" => digest::digest(&digest::SHA384, v).as_ref().to_vec(),
                    "sha512" => digest::digest(&digest::SHA512, v).as_ref().to_vec(),
                    "sha3-256" => sha3::Sha3_256::digest(v).to_vec(),
                    "sha3-512" => sha3::Sha3_512::digest(v).to_vec(),
                    "blake3" => blake3::hash(v).as_bytes().to_vec(),
                    _ => return Err("Unsupported digest"),
                })
            })
            .ok_or("Invalid byte view")?
    })
}

struct Size(usize);
impl hkdf::KeyType for Size {
    fn len(&self) -> usize {
        self.0
    }
}

fn derive(
    op: &str,
    secret: &[u8],
    salt: &[u8],
    info: &[u8],
    length: i64,
    rounds: i64,
    memory: i64,
) -> Output {
    if !(1..=8160).contains(&length) {
        return Err("Invalid derived key length");
    }
    let mut derived = vec![0; length as usize];
    match op {
        "hkdf" => {
            let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, salt).extract(secret);
            prk.expand(&[info], Size(derived.len()))
                .and_then(|okm| okm.fill(&mut derived))
                .map_err(|_| "HKDF failed")?;
        }
        "pbkdf2" => {
            if !(1..=10_000_000).contains(&rounds) || rounds * ((length + 31) / 32) > 20_000_000 {
                return Err("Invalid PBKDF2 work factor");
            }
            let iterations = NonZeroU32::new(rounds as u32).ok_or("Invalid iteration count")?;
            pbkdf2::derive(
                pbkdf2::PBKDF2_HMAC_SHA256,
                iterations,
                salt,
                secret,
                &mut derived,
            );
        }
        "argon2id" => {
            if !(8..=262144).contains(&memory) || !(1..=32).contains(&rounds) || salt.len() < 8 {
                return Err("Invalid Argon2id parameters");
            }
            let params = argon2::Params::new(memory as u32, rounds as u32, 1, Some(derived.len()))
                .map_err(|_| "Invalid Argon2id parameters")?;
            argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params)
                .hash_password_into(secret, salt, &mut derived)
                .map_err(|_| "Argon2id failed")?;
        }
        _ => return Err("Unsupported derivation"),
    }
    Ok(derived)
}

fn cipher(op: &str, data: &[u8], key: &[u8], iv: &[u8], aad: &[u8]) -> Output {
    let algorithm = match (op, key.len()) {
        ("aes-enc" | "aes-dec", 16) => &aead::AES_128_GCM,
        ("aes-enc" | "aes-dec", 32) => &aead::AES_256_GCM,
        ("chacha-enc" | "chacha-dec", 32) => &aead::CHACHA20_POLY1305,
        _ => return Err("Invalid AEAD key length"),
    };
    let unbound = aead::UnboundKey::new(algorithm, key).map_err(|_| "Invalid AEAD key")?;
    let aes = aead::LessSafeKey::new(unbound);
    let nonce =
        aead::Nonce::try_assume_unique_for_key(iv).map_err(|_| "Nonce must have 12 bytes")?;
    let mut buf = Zeroizing::new(data.to_vec());
    if op.ends_with("-enc") {
        if data.len() > LIMIT - algorithm.tag_len() {
            return Err("Message too long");
        }
        aes.seal_in_place_append_tag(nonce, aead::Aad::from(aad), &mut *buf)
            .map_err(|_| "Encryption failed")?;
    } else {
        let size = aes
            .open_in_place(nonce, aead::Aad::from(aad), &mut buf)
            .map_err(|_| "Authentication failed")?
            .len();
        buf.truncate(size);
    }
    Ok(std::mem::take(&mut *buf))
}

fn signature_op(op: &str, data: &[u8], key: &[u8], sig: &[u8]) -> Output {
    match op {
        "ed-public" | "ed-sign" => {
            let pair = signature::Ed25519KeyPair::from_seed_unchecked(key)
                .map_err(|_| "Invalid Ed25519 seed")?;
            if op == "ed-public" {
                Ok(pair.public_key().as_ref().to_vec())
            } else {
                Ok(pair.sign(data).as_ref().to_vec())
            }
        }
        "ed-verify" => {
            let verifier = signature::UnparsedPublicKey::new(&signature::ED25519, key);
            Ok(vec![verifier.verify(data, sig).is_ok() as u8])
        }
        "rsa-sign" => {
            let pair = signature::RsaKeyPair::from_pkcs8(key)
                .map_err(|_| "Invalid RSA private key (PKCS#8 DER)")?;
            let mut output = vec![0; pair.public().modulus_len()];
            pair.sign(
                &signature::RSA_PSS_SHA256,
                &SystemRandom::new(),
                data,
                &mut output,
            )
            .map_err(|_| "RSA-PSS signing failed")?;
            Ok(output)
        }
        "rsa-verify" => {
            let info = SubjectPublicKeyInfoRef::from_der(key)
                .map_err(|_| "Invalid RSA public key (SPKI DER)")?;
            if info.algorithm.oid != spki::ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.1") {
                return Err("Expected an RSA public key");
            }
            let der = info
                .subject_public_key
                .as_bytes()
                .ok_or("Invalid public key bit string")?;
            let verifier =
                signature::UnparsedPublicKey::new(&signature::RSA_PSS_2048_8192_SHA256, der);
            Ok(vec![verifier.verify(data, sig).is_ok() as u8])
        }
        _ => Err("Unsupported signature algorithm"),
    }
}

// Snapshot all secondary inputs before borrowing the primary view. Aliases may
// refer to the same allocation. Holding recursive read locks could deadlock.
#[allow(clippy::too_many_arguments)]
pub fn ccr_apply(
    op: &str,
    data: &Buffer,
    start: i64,
    len: i64,
    key: &Buffer,
    ka: i64,
    kl: i64,
    param: &Buffer,
    pa: i64,
    pl: i64,
    extra: &Buffer,
    ea: i64,
    el: i64,
    length: i64,
    rounds: i64,
    memory: i64,
) -> Buffer {
    output(|| {
        let key = checked(key, ka, kl)?;
        let param = checked(param, pa, pl)?;
        let extra = checked(extra, ea, el)?;
        if !candle_typed_data::td_error(data).is_empty() {
            return Err("Invalid byte buffer");
        }
        data.read(start, len, |data| match op {
            "hmac256" | "hmac512" | "check256" | "check512" => {
                let alg = if op.ends_with("256") {
                    hmac::HMAC_SHA256
                } else {
                    hmac::HMAC_SHA512
                };
                let hkey = hmac::Key::new(alg, &key);
                if op.starts_with("check") {
                    Ok(vec![hmac::verify(&hkey, data, &param).is_ok() as u8])
                } else {
                    Ok(hmac::sign(&hkey, data).as_ref().to_vec())
                }
            }
            "hkdf" | "pbkdf2" | "argon2id" => {
                derive(op, data, &param, &extra, length, rounds, memory)
            }
            "aes-enc" | "aes-dec" | "chacha-enc" | "chacha-dec" => {
                cipher(op, data, &key, &param, &extra)
            }
            #[cfg(windows)]
            "protect" | "unprotect" => windows::user_data(data, b"Candle.key.v1", op == "protect"),
            #[cfg(not(windows))]
            "protect" | "unprotect" => Err("User key protection requires Windows"),
            _ => signature_op(op, data, &key, &param),
        })
        .ok_or("Invalid byte view")?
    })
}

#[macro_export]
macro_rules! crypto_abi {
    ($bind:ident) => {
        $bind! {
            candle_crypto;
            ccr_random(length:I)->O;
            ccr_hash(name:S,input:O,start:I,len:I)->O;
            ccr_apply(op:S,data:O,start:I,len:I,key:O,ka:I,kl:I,param:O,pa:I,pl:I,extra:O,ea:I,el:I,length:I,rounds:I,memory:I)->O;
        }
    };
}
