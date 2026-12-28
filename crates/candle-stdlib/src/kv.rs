//! A tiny persistent key/value store plus JSON file helpers.
//!
//! Session transcripts and app settings are just "a file with JSON in it" for
//! most agents, so this is a flat JSON document on disk with a path-addressable
//! API. Writes are atomic (temp file + rename) so a crash cannot truncate an
//! existing store.

use std::path::Path;

/// Reads a JSON file into a document handle (0 when missing or invalid).
pub fn load(path: &str) -> i64 {
    match std::fs::read_to_string(path) {
        Ok(text) => crate::json::parse(&text),
        Err(_) => 0,
    }
}

/// Writes `text` to `path` through a temp file so a partial write never
/// replaces a good file.
pub fn save(path: &str, text: &str) -> bool {
    let target = Path::new(path);
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    let temp = target.with_extension(format!(
        "{}.tmp{}",
        target
            .extension()
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_else(|| "json".into()),
        std::process::id()
    ));
    if std::fs::write(&temp, text).is_err() {
        return false;
    }
    std::fs::rename(&temp, target).is_ok() || {
        let _ = std::fs::remove_file(&temp);
        false
    }
}

/// Appends one line to a JSONL file (transcripts, event logs).
pub fn append_line(path: &str, line: &str) -> bool {
    use std::io::Write as _;
    if let Some(parent) = Path::new(path).parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    match std::fs::OpenOptions::new().create(true).append(true).open(path) {
        Ok(mut file) => writeln!(file, "{line}").is_ok(),
        Err(_) => false,
    }
}

/// Reads a JSONL file; returns the raw lines (caller parses each with
/// `json::parse`).
pub fn read_lines(path: &str) -> Vec<String> {
    crate::fsx::read_lines(path)
        .into_iter()
        .filter(|line| !line.trim().is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_loads_json_atomically() {
        let path = std::env::temp_dir().join("candle-kv-test.json");
        let path = path.to_string_lossy().into_owned();
        assert!(save(&path, "{\"a\":1}"));
        let handle = load(&path);
        assert!(handle > 0);
        assert_eq!(crate::json::as_int(handle, crate::json::child(handle, crate::json::root(handle), "a")), 1);
        crate::json::release(handle);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn appends_jsonl_lines() {
        let path = std::env::temp_dir().join("candle-kv-test.jsonl");
        let path = path.to_string_lossy().into_owned();
        let _ = std::fs::remove_file(&path);
        assert!(append_line(&path, "{\"n\":1}"));
        assert!(append_line(&path, "{\"n\":2}"));
        assert_eq!(read_lines(&path).len(), 2);
        let _ = std::fs::remove_file(&path);
    }
}
