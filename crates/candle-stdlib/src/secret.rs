//! Environment lookup and a user-scoped credential file. Windows protects
//! newly written values with DPAPI. Reads never rewrite legacy credentials.
use serde_json::{Map, Value};
use std::{
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

static WRITER: Mutex<()> = Mutex::new(());

fn secrets_path() -> PathBuf {
    let base = std::env::var_os("CANDLE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            if let Some(appdata) = std::env::var_os("APPDATA") {
                PathBuf::from(appdata).join("Candle")
            } else if let Some(home) = std::env::var_os("HOME") {
                PathBuf::from(home).join(".config").join("candle")
            } else {
                std::env::temp_dir().join("candle")
            }
        });
    base.join("secrets.json")
}

fn read_file(path: &Path) -> Option<Map<String, Value>> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).ok(),
        Err(e) if e.kind() == ErrorKind::NotFound => Some(Map::new()),
        Err(_) => None,
    }
}

#[cfg(windows)]
fn encode(name: &str, value: &str) -> Option<Value> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let purpose = format!("Candle.secret.v1:{name}");
    let bytes =
        candle_crypto::windows::user_data(value.as_bytes(), purpose.as_bytes(), true).ok()?;
    Some(serde_json::json!({"dpapi-v1":STANDARD.encode(bytes)}))
}

#[cfg(not(windows))]
fn encode(_name: &str, value: &str) -> Option<Value> {
    Some(Value::String(value.to_owned()))
}

fn decode(_name: &str, value: &Value) -> Option<String> {
    if let Some(legacy) = value.as_str() {
        return Some(legacy.to_owned());
    }
    #[cfg(windows)]
    {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let data = STANDARD.decode(value.get("dpapi-v1")?.as_str()?).ok()?;
        let purpose = format!("Candle.secret.v1:{_name}");
        let bytes = candle_crypto::windows::user_data(&data, purpose.as_bytes(), false).ok()?;
        String::from_utf8(bytes).ok()
    }
    #[cfg(not(windows))]
    None
}

fn update(path: &Path, name: &str, value: Option<Value>) -> Option<()> {
    let _guard = WRITER.lock().ok()?;
    // Never replace a malformed or unreadable document with an empty object.
    let mut entries = read_file(path)?;
    if let Some(entry) = value {
        entries.insert(name.to_owned(), entry);
    } else {
        entries.remove(name)?;
    }
    std::fs::create_dir_all(path.parent()?).ok()?;
    let mut nonce = [0u8; 16];
    getrandom::getrandom(&mut nonce).ok()?;
    let tmp = path.with_extension(format!("{:032x}.tmp", u128::from_le_bytes(nonce)));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp).ok()?;
    let written = serde_json::to_writer_pretty(&mut file, &entries).is_ok()
        && file.flush().is_ok()
        && file.sync_all().is_ok();
    drop(file);
    if written && std::fs::rename(&tmp, path).is_ok() {
        return Some(());
    }
    let _ = std::fs::remove_file(&tmp);
    None
}

/// Prefer environment overrides, then read an individual credential.
pub fn get(name: &str) -> String {
    let upper = name.to_uppercase().replace('-', "_");
    for candidate in [format!("CANDLE_SECRET_{upper}"), upper, name.to_string()] {
        if let Ok(value) = std::env::var(&candidate) {
            if !value.is_empty() {
                return value;
            }
        }
    }
    read_file(&secrets_path())
        .and_then(|m| decode(name, m.get(name)?))
        .unwrap_or_default()
}

pub fn set(name: &str, value: &str) -> bool {
    let Some(entry) = encode(name, value) else {
        return false;
    };
    update(&secrets_path(), name, Some(entry)).is_some()
}

pub fn delete(name: &str) -> bool {
    update(&secrets_path(), name, None).is_some()
}

pub fn has(name: &str) -> bool {
    !get(name).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_old_strings_and_keeps_unknown_entries() {
        let dir =
            std::env::temp_dir().join(format!("candle-secret-test-{}", crate::hash::uuid_v4()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("secrets.json");
        std::fs::write(&path, br#"{"old":"original","future":{"v":1}}"#).unwrap();
        let entry = encode("sample", "private test value").unwrap();
        update(&path, "sample", Some(entry)).unwrap();
        let values = read_file(&path).unwrap();
        assert_eq!(decode("old", &values["old"]).unwrap(), "original");
        assert_eq!(
            decode("sample", &values["sample"]).unwrap(),
            "private test value"
        );
        #[cfg(windows)]
        assert!(
            !std::fs::read_to_string(&path)
                .unwrap()
                .contains("private test value")
        );
        assert_eq!(values["future"]["v"], 1);
        update(&path, "sample", None).unwrap();
        assert!(!read_file(&path).unwrap().contains_key("sample"));
        std::fs::write(&path, b"{").unwrap();
        assert!(update(&path, "old", None).is_none());
        assert_eq!(std::fs::read(&path).unwrap(), b"{");
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
