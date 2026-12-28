//! A tiny regex facade for agent tooling: `find`, `match`, replace.
//!
//! Compiled patterns are cached (LRU-ish, bounded) because tool loops tend to
//! reuse the same two or three patterns thousands of times.

use std::cell::RefCell;
use std::collections::HashMap;

thread_local! {
    static CACHE: RefCell<HashMap<String, regex::Regex>> = RefCell::new(HashMap::new());
}

const CACHE_LIMIT: usize = 64;

fn with_regex<T>(pattern: &str, f: impl FnOnce(Option<&regex::Regex>) -> T) -> T {
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if !cache.contains_key(pattern) {
            match regex::Regex::new(pattern) {
                Ok(compiled) => {
                    if cache.len() >= CACHE_LIMIT {
                        cache.clear();
                    }
                    cache.insert(pattern.to_string(), compiled);
                }
                Err(_) => return f(None),
            }
        }
        f(cache.get(pattern))
    })
}

pub fn is_valid(pattern: &str) -> bool {
    with_regex(pattern, |regex| regex.is_some())
}

/// True when the pattern matches anywhere in `text`.
pub fn test(pattern: &str, text: &str) -> bool {
    with_regex(pattern, |regex| {
        regex.map(|regex| regex.is_match(text)).unwrap_or(false)
    })
}

/// The first match (or empty slice when there is none). Group 0 is the whole
/// match; groups 1.. follow.
pub fn find(pattern: &str, text: &str) -> Vec<String> {
    with_regex(pattern, |regex| {
        let Some(regex) = regex else {
            return Vec::new();
        };
        let Some(captures) = regex.captures(text) else {
            return Vec::new();
        };
        captures
            .iter()
            .map(|group| group.map(|found| found.as_str().to_string()).unwrap_or_default())
            .collect()
    })
}

/// All matches: every match contributes `group_count + 1` entries flattened.
pub fn find_all(pattern: &str, text: &str) -> Vec<String> {
    with_regex(pattern, |regex| {
        let Some(regex) = regex else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for captures in regex.captures_iter(text) {
            for group in captures.iter() {
                out.push(group.map(|found| found.as_str().to_string()).unwrap_or_default());
            }
        }
        out
    })
}

/// The number of non-overlapping matches.
pub fn count(pattern: &str, text: &str) -> i64 {
    with_regex(pattern, |regex| {
        regex.map(|regex| regex.find_iter(text).count() as i64).unwrap_or(0)
    })
}

/// Replaces the first match; `$1` style backrefs are honoured.
pub fn replace_first(pattern: &str, text: &str, replacement: &str) -> String {
    with_regex(pattern, |regex| {
        regex
            .map(|regex| {
                regex
                    .replacen(text, 1, |captures: &regex::Captures| {
                        expand(replacement, captures)
                    })
                    .into_owned()
            })
            .unwrap_or_else(|| text.to_string())
    })
}

/// Replaces every match. `replacement` is literal `$1` template text.
pub fn replace_all(pattern: &str, text: &str, replacement: &str) -> String {
    with_regex(pattern, |regex| {
        regex
            .map(|regex| {
                regex
                    .replace_all(text, |captures: &regex::Captures| expand(replacement, captures))
                    .into_owned()
            })
            .unwrap_or_else(|| text.to_string())
    })
}

/// Splits `text` on `pattern`; when `limit` > 0 at most `limit + 1` pieces.
pub fn split(pattern: &str, text: &str, limit: i64) -> Vec<String> {
    with_regex(pattern, |regex| {
        let Some(regex) = regex else {
            return vec![text.to_string()];
        };
        if limit <= 0 {
            return regex.split(text).map(|piece| piece.to_string()).collect();
        }
        let mut out = Vec::new();
        let mut last = 0usize;
        for (index, found) in regex.find_iter(text).enumerate() {
            if index as i64 >= limit {
                break;
            }
            out.push(text[last..found.start()].to_string());
            last = found.end();
        }
        out.push(text[last..].to_string());
        out
    })
}

fn expand(template: &str, captures: &regex::Captures) -> String {
    let (expanded, _) = expand_one(template, captures);
    expanded
}

fn expand_one(template: &str, captures: &regex::Captures) -> (String, usize) {
    let bytes = template.as_bytes();
    let mut out = String::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'$' || index + 1 >= bytes.len() {
            let ch = template[index..].chars().next().unwrap();
            out.push(ch);
            index += ch.len_utf8();
            continue;
        }
        if bytes[index + 1] == b'$' {
            out.push('$');
            index += 2;
            continue;
        }
        let mut name_end = index + 1;
        while name_end < bytes.len() && (bytes[name_end].is_ascii_alphanumeric() || bytes[name_end] == b'_') {
            name_end += 1;
        }
        let name = &template[index + 1..name_end];
        let replacement = if let Ok(number) = name.parse::<usize>() {
            captures
                .get(number)
                .map(|group| group.as_str().to_string())
                .unwrap_or_default()
        } else {
            captures
                .name(name)
                .map(|group| group.as_str().to_string())
                .unwrap_or_default()
        };
        out.push_str(&replacement);
        index = name_end;
    }
    (out, index)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_captures() {
        let groups = find(r"(\w+)=(\d+)", "a=1 b=2");
        assert_eq!(groups, vec!["a=1", "a", "1"]);
    }

    #[test]
    fn replaces_with_backrefs() {
        assert_eq!(replace_all(r"(\w+)", "a b", "<$1>"), "<a> <b>");
        assert_eq!(replace_first(r"a", "aaa", "b"), "baa");
    }

    #[test]
    fn reports_invalid_patterns() {
        assert!(!is_valid("("));
        assert!(!test("(", "x"));
    }
}
