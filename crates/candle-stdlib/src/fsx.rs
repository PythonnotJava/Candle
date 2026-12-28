//! Filesystem helpers beyond one-level `listDir`: stat, glob, recursive walk.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Stat {
    pub exists: bool,
    pub is_dir: bool,
    pub size: i64,
    /// Milliseconds since the Unix epoch, 0 when unknown.
    pub modified: i64,
}

pub fn stat(path: &str) -> Stat {
    match std::fs::metadata(path) {
        Ok(meta) => Stat {
            exists: true,
            is_dir: meta.is_dir(),
            size: meta.len() as i64,
            modified: meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|elapsed| elapsed.as_millis() as i64)
                .unwrap_or(0),
        },
        Err(_) => Stat {
            exists: false,
            is_dir: false,
            size: 0,
            modified: 0,
        },
    }
}

pub fn read_text(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

pub fn write_text(path: &str, text: &str) -> bool {
    if let Some(parent) = Path::new(path).parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    std::fs::write(path, text).is_ok()
}

/// Writes raw bytes. `text` is a latin-1 style string: each character's low
/// byte is one byte of the file (what `base64Decode` returns).
pub fn write_bytes(path: &str, text: &str) -> bool {
    let bytes: Vec<u8> = text.chars().map(|c| (c as u32 & 0xFF) as u8).collect();
    std::fs::write(path, bytes).is_ok()
}

/// Reads raw bytes back as a latin-1 style string (inverse of `write_bytes`).
pub fn read_bytes(path: &str) -> String {
    match std::fs::read(path) {
        Ok(bytes) => bytes.iter().map(|b| *b as char).collect(),
        Err(_) => String::new(),
    }
}

pub fn append_text(path: &str, text: &str) -> bool {
    use std::io::Write as _;
    if let Some(parent) = Path::new(path).parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    match std::fs::OpenOptions::new().create(true).append(true).open(path) {
        Ok(mut file) => file.write_all(text.as_bytes()).is_ok(),
        Err(_) => false,
    }
}

pub fn exists(path: &str) -> bool {
    Path::new(path).exists()
}

pub fn is_dir(path: &str) -> bool {
    Path::new(path).is_dir()
}

pub fn rename(from: &str, to: &str) -> bool {
    std::fs::rename(from, to).is_ok()
}

pub fn copy(from: &str, to: &str) -> bool {
    if let Some(parent) = Path::new(to).parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    std::fs::copy(from, to).is_ok()
}

pub fn delete(path: &str) -> bool {
    let target = Path::new(path);
    if target.is_dir() {
        std::fs::remove_dir_all(target).is_ok()
    } else {
        std::fs::remove_file(target).is_ok()
    }
}

/// Recursive listing of files under `root` (skips directories whose name starts
/// with `.` unless `include_hidden`). Paths are returned relative to `root` with
/// `/` separators so they compare equal across platforms.
pub fn walk(root: &str, include_hidden: bool, max_depth: i64, into_dirs: bool) -> Vec<String> {
    let mut out = Vec::new();
    let base = PathBuf::from(root);
    walk_into(&base, "", include_hidden, max_depth, 0, into_dirs, &mut out);
    out.sort();
    out
}

fn walk_into(
    path: &Path,
    relative: &str,
    include_hidden: bool,
    max_depth: i64,
    depth: i64,
    into_dirs: bool,
    out: &mut Vec<String>,
) {
    if max_depth >= 0 && depth > max_depth {
        return;
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !include_hidden && name.starts_with('.') {
            continue;
        }
        let child_relative = if relative.is_empty() {
            name.clone()
        } else {
            format!("{relative}/{name}")
        };
        let is_directory = entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false);
        if is_directory {
            if into_dirs {
                out.push(format!("{child_relative}/"));
            }
            walk_into(&entry.path(), &child_relative, include_hidden, max_depth, depth + 1, into_dirs, out);
        } else {
            out.push(child_relative);
        }
    }
}

/// Globs relative paths under `root`: `*` matches within a segment, `**`
/// crosses directories, `?` matches one character.
pub fn glob(root: &str, pattern: &str) -> Vec<String> {
    let mut out = Vec::new();
    for candidate in walk(root, true, -1, false) {
        if glob_match(pattern, &candidate) {
            out.push(candidate);
        }
    }
    out
}

pub fn glob_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let p = pattern.len();
    let t = text.len();
    // Recursive matcher with memoised failure table: patterns are short.
    let mut memo = vec![vec![0u8; t + 1]; p + 1];
    fn go(
        pattern: &[char],
        text: &[char],
        pi: usize,
        ti: usize,
        memo: &mut Vec<Vec<u8>>,
    ) -> bool {
        if memo[pi][ti] != 0 {
            return memo[pi][ti] == 2;
        }
        let result = if pi == pattern.len() {
            ti == text.len()
        } else if pattern[pi] == '*' {
            let doubled = pi + 1 < pattern.len() && pattern[pi + 1] == '*';
            if doubled {
                go(pattern, text, pi + 2, ti, memo)
                    || (ti < text.len() && go(pattern, text, pi, ti + 1, memo))
            } else {
                go(pattern, text, pi + 1, ti, memo)
                    || (ti < text.len()
                        && text[ti] != '/'
                        && go(pattern, text, pi, ti + 1, memo))
            }
        } else if pattern[pi] == '?' {
            ti < text.len() && text[ti] != '/' && go(pattern, text, pi + 1, ti + 1, memo)
        } else {
            ti < text.len() && pattern[pi] == text[ti] && go(pattern, text, pi + 1, ti + 1, memo)
        };
        memo[pi][ti] = if result { 2 } else { 1 };
        result
    }
    go(&pattern, &text, 0, 0, &mut memo)
}

/// `Path.join` with `/` separators: parent's trailing slash is collapsed.
pub fn join(parent: &str, child: &str) -> String {
    if child.starts_with('/') || child.starts_with('\\') || (child.len() > 1 && child.chars().nth(1) == Some(':')) {
        return child.to_string();
    }
    if parent.is_empty() {
        return child.to_string();
    }
    format!("{}/{}", parent.trim_end_matches(['/', '\\']), child.trim_start_matches(['/', '\\']))
}

/// Normalises `.` / `..` / duplicate separators (keeps a Windows drive prefix).
pub fn normalize(path: &str) -> String {
    let unified = path.replace('\\', "/");
    let drive = if unified.len() >= 2 && unified.as_bytes()[1] == b':' {
        Some(unified[..2].to_string())
    } else {
        None
    };
    let rest = if drive.is_some() {
        &unified[2..]
    } else {
        &unified[..]
    };
    // The root separator follows the drive prefix. Dropping it turns a
    // fully qualified path into one relative to that drive's current directory.
    let absolute = rest.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if let Some(last) = parts.last() {
                    if *last != ".." {
                        parts.pop();
                        continue;
                    }
                }
                if !absolute {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    let body = parts.join("/");
    if let Some(drive) = drive {
        return format!("{drive}{}{body}", if absolute { "/" } else { "" });
    }
    if absolute {
        format!("/{body}")
    } else if body.is_empty() {
        ".".into()
    } else {
        body
    }
}

pub fn parent(path: &str) -> String {
    let normalized = normalize(path);
    match normalized.trim_end_matches('/').rfind('/') {
        Some(2) if normalized.as_bytes().get(1) == Some(&b':') => normalized[..3].to_string(),
        Some(index) => normalized[..index].to_string(),
        None => String::new(),
    }
}

pub fn basename(path: &str) -> String {
    normalize(path)
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_string()
}

pub fn extname(path: &str) -> String {
    let name = basename(path);
    match name.rfind('.') {
        Some(index) if index > 0 => name[index + 1..].to_string(),
        _ => String::new(),
    }
}

/// Reads a file as lines, splitting on `\n` and trimming a trailing `\r`.
pub fn read_lines(path: &str) -> Vec<String> {
    read_text(path)
        .split('\n')
        .map(|line| line.trim_end_matches('\r').to_string())
        .collect()
}

/// Case-insensitive substring search across a directory tree. Returns
/// `relative:line: text` entries.
pub fn grep(root: &str, needle: &str, pattern: Option<&str>, case_sensitive: bool) -> Vec<String> {
    let needle_lower = needle.to_lowercase();
    let matcher = pattern.and_then(|pattern| regex::Regex::new(pattern).ok());
    let mut out = Vec::new();
    for relative in walk(root, false, -1, false) {
        let full = join(root, &relative);
        if let Some(matcher) = &matcher {
            if !matcher.is_match(&relative) {
                continue;
            }
        }
        let Ok(text) = std::fs::read_to_string(&full) else {
            continue;
        };
        for (index, line) in text.lines().enumerate() {
            let hit = if case_sensitive {
                line.contains(needle)
            } else {
                line.to_lowercase().contains(&needle_lower)
            };
            if hit {
                out.push(format!("{relative}:{}: {line}", index + 1));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_matches_segments_and_doublestar() {
        assert!(glob_match("*.txt", "a.txt"));
        assert!(!glob_match("*.txt", "dir/a.txt"));
        assert!(glob_match("**/*.txt", "dir/sub/a.txt"));
        assert!(glob_match("src/?.candle", "src/a.candle"));
    }

    #[test]
    fn windows_asset_paths_keep_the_drive_root() {
        assert_eq!(normalize(r"D:\SDK\Candle\..\assets"), "D:/SDK/assets");
        assert_eq!(normalize("D:/../assets"), "D:/assets");
        assert_eq!(normalize("D:assets"), "D:assets");
        assert_eq!(parent(r"D:\SDK\gallery.exe"), "D:/SDK");
        assert_eq!(parent("D:/SDK"), "D:/");
        assert_eq!(join(&parent("D:/SDK"), "assets"), "D:/assets");
    }

    #[test]
    fn joins_and_normalises_paths() {
        assert_eq!(join("a/b", "c.txt"), "a/b/c.txt");
        assert_eq!(normalize("a/b/../c/./d"), "a/c/d");
        assert_eq!(parent("a/b/c.txt"), "a/b");
        assert_eq!(extname("a/b/c.txt"), "txt");
    }
}
