//! Credentials: environment first, then a `.secrets.json` file in the config dir.
//!
//! A real keyring would need per-platform APIs; the agent contract is simpler:
//! never hard-code a key in source, read it from the environment, and only fall
//! back to a user-scoped file when the environment is empty.

use std::path::PathBuf;

fn secrets_path() -> PathBuf {
    let base = std::env::var_os("CANDLE_CONFIG_DIR").map(PathBuf::from).unwrap_or_else(|| {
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

fn read_file() -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    if let Ok(text) = std::fs::read_to_string(secrets_path()) {
        if let Ok(serde_json::Value::Object(entries)) =
            serde_json::from_str::<serde_json::Value>(&text)
        {
            for (key, value) in entries {
                if let Some(text) = value.as_str() {
                    out.insert(key, text.to_string());
                }
            }
        }
    }
    out
}

fn write_file(values: &std::collections::HashMap<String, String>) -> bool {
    let path = secrets_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut object = serde_json::Map::new();
    for (key, value) in values {
        object.insert(key.clone(), serde_json::Value::String(value.clone()));
    }
    match serde_json::to_string_pretty(&serde_json::Value::Object(object)) {
        Ok(text) => std::fs::write(path, text).is_ok(),
        Err(_) => false,
    }
}

/// Env var first (`CANDLE_SECRET_<NAME>` then `<NAME>`), then the file.
pub fn get(name: &str) -> String {
    let upper = name.to_uppercase().replace('-', "_");
    for candidate in [format!("CANDLE_SECRET_{upper}"), upper.clone(), name.to_string()] {
        if let Ok(value) = std::env::var(&candidate) {
            if !value.is_empty() {
                return value;
            }
        }
    }
    read_file().get(name).cloned().unwrap_or_default()
}

pub fn set(name: &str, value: &str) -> bool {
    let mut values = read_file();
    values.insert(name.to_string(), value.to_string());
    write_file(&values)
}

pub fn delete(name: &str) -> bool {
    let mut values = read_file();
    let removed = values.remove(name).is_some();
    write_file(&values) && removed
}

/// 1 when the credential is known, 0 otherwise (never returns the value).
pub fn has(name: &str) -> bool {
    !get(name).is_empty()
}
