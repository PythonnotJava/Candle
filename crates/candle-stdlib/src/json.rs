//! A flat, allocation-light JSON document model for Candle programs.
//!
//! Immutable documents are addressed by a process-wide handle, so publishing
//! a JsonDoc to another section works even when the producer thread retires.
//! Sharding keeps unrelated readers and parsers off the same lock.

use std::collections::HashMap;
use std::sync::{
    Arc, LazyLock, RwLock,
    atomic::{AtomicI64, Ordering},
};

pub const T_NULL: i64 = 0;
pub const T_BOOL: i64 = 1;
pub const T_INT: i64 = 2;
pub const T_DOUBLE: i64 = 3;
pub const T_STRING: i64 = 4;
pub const T_ARRAY: i64 = 5;
pub const T_OBJECT: i64 = 6;

#[derive(Clone, Debug)]
pub enum Node {
    Null,
    Bool(bool),
    Int(i64),
    Double(f64),
    Str(String),
    Array(Vec<usize>),
    Object(Vec<(String, usize)>),
    /// Not a real value: only produced when a lookup fails. `is_null` reports
    /// true for it so callers can write `doc.get("missing").isNull()`.
    Missing,
}

struct Doc {
    nodes: Vec<Node>,
    /// Index of the document root. Children are built before their parents, so
    /// the root is not necessarily node 0.
    root: usize,
}

type Shard = RwLock<HashMap<i64, Arc<Doc>>>;
static DOCS: LazyLock<[Shard; 32]> = LazyLock::new(|| std::array::from_fn(|_| Shard::default()));
static NEXT: AtomicI64 = AtomicI64::new(1);

fn documents(handle: i64) -> &'static Shard {
    &DOCS[handle as usize % DOCS.len()]
}

fn with_doc<T>(handle: i64, f: impl FnOnce(&Doc) -> T) -> Option<T> {
    let table = documents(handle).read().unwrap_or_else(|p| p.into_inner());
    table.get(&handle).map(|doc| f(doc))
}

fn build(doc: &mut Doc, value: serde_json::Value) -> usize {
    match value {
        serde_json::Value::Null => {
            doc.nodes.push(Node::Null);
            doc.nodes.len() - 1
        }
        serde_json::Value::Bool(flag) => {
            doc.nodes.push(Node::Bool(flag));
            doc.nodes.len() - 1
        }
        serde_json::Value::Number(number) => {
            let node = match number.as_i64() {
                Some(integer) => Node::Int(integer),
                None => Node::Double(number.as_f64().unwrap_or(0.0)),
            };
            doc.nodes.push(node);
            doc.nodes.len() - 1
        }
        serde_json::Value::String(text) => {
            doc.nodes.push(Node::Str(text));
            doc.nodes.len() - 1
        }
        serde_json::Value::Array(items) => {
            let mut children = Vec::with_capacity(items.len());
            for item in items {
                children.push(build(doc, item));
            }
            doc.nodes.push(Node::Array(children));
            doc.nodes.len() - 1
        }
        serde_json::Value::Object(entries) => {
            let mut pairs = Vec::with_capacity(entries.len());
            for (key, item) in entries {
                let child = build(doc, item);
                pairs.push((key, child));
            }
            doc.nodes.push(Node::Object(pairs));
            doc.nodes.len() - 1
        }
    }
}

/// Parses `text` and returns a document handle (> 0), or 0 when it is not JSON.
pub fn parse(text: &str) -> i64 {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return 0;
    };
    let mut doc = Doc {
        nodes: Vec::new(),
        root: 0,
    };
    doc.root = build(&mut doc, value);
    let handle = NEXT.fetch_add(1, Ordering::Relaxed);
    documents(handle)
        .write()
        .unwrap_or_else(|p| p.into_inner())
        .insert(handle, Arc::new(doc));
    handle
}

pub fn release(handle: i64) {
    let removed = documents(handle)
        .write()
        .unwrap_or_else(|p| p.into_inner())
        .remove(&handle);
    // Drop large trees outside the write lock.
    drop(removed);
}

pub fn kind(handle: i64, index: i64) -> i64 {
    with_node(handle, index, |node| match node {
        Node::Null | Node::Missing => T_NULL,
        Node::Bool(_) => T_BOOL,
        Node::Int(_) => T_INT,
        Node::Double(_) => T_DOUBLE,
        Node::Str(_) => T_STRING,
        Node::Array(_) => T_ARRAY,
        Node::Object(_) => T_OBJECT,
    })
    .unwrap_or(T_NULL)
}

pub fn is_null(handle: i64, index: i64) -> bool {
    if index < 0 {
        return true;
    }
    with_node(handle, index, |node| {
        matches!(node, Node::Null | Node::Missing)
    })
    .unwrap_or(true)
}

/// Looks `key` up in an object node; returns the child index or -1.
pub fn child(handle: i64, index: i64, key: &str) -> i64 {
    with_node(handle, index, |node| match node {
        Node::Object(pairs) => pairs
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, child)| *child as i64)
            .unwrap_or(-1),
        _ => -1,
    })
    .unwrap_or(-1)
}

/// Array element by position; -1 when out of range or not an array.
pub fn at(handle: i64, index: i64, position: i64) -> i64 {
    with_node(handle, index, |node| match node {
        Node::Array(items) => items
            .get(position as usize)
            .map(|child| *child as i64)
            .unwrap_or(-1),
        _ => -1,
    })
    .unwrap_or(-1)
}

pub fn count(handle: i64, index: i64) -> i64 {
    with_node(handle, index, |node| match node {
        Node::Array(items) => items.len() as i64,
        Node::Object(pairs) => pairs.len() as i64,
        _ => 0,
    })
    .unwrap_or(0)
}

/// Object keys in document order; empty for non-objects.
pub fn keys(handle: i64, index: i64) -> Vec<String> {
    with_node(handle, index, |node| match node {
        Node::Object(pairs) => pairs.iter().map(|(key, _)| key.clone()).collect(),
        _ => Vec::new(),
    })
    .unwrap_or_default()
}

pub fn as_string(handle: i64, index: i64) -> String {
    with_node(handle, index, |node| match node {
        Node::Str(text) => text.clone(),
        Node::Int(number) => number.to_string(),
        Node::Double(number) => number.to_string(),
        Node::Bool(flag) => flag.to_string(),
        _ => String::new(),
    })
    .unwrap_or_default()
}

pub fn as_int(handle: i64, index: i64) -> i64 {
    with_node(handle, index, |node| match node {
        Node::Int(number) => *number,
        Node::Double(number) => *number as i64,
        Node::Bool(flag) => i64::from(*flag),
        Node::Str(text) => text.parse::<i64>().unwrap_or(0),
        _ => 0,
    })
    .unwrap_or(0)
}

pub fn as_double(handle: i64, index: i64) -> f64 {
    with_node(handle, index, |node| match node {
        Node::Int(number) => *number as f64,
        Node::Double(number) => *number,
        Node::Bool(flag) => {
            if *flag {
                1.0
            } else {
                0.0
            }
        }
        Node::Str(text) => text.parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    })
    .unwrap_or(0.0)
}

pub fn as_bool(handle: i64, index: i64) -> bool {
    with_node(handle, index, |node| match node {
        Node::Bool(flag) => *flag,
        Node::Int(number) => *number != 0,
        Node::Str(text) => !text.is_empty(),
        _ => false,
    })
    .unwrap_or(false)
}

pub fn root(handle: i64) -> i64 {
    with_doc(handle, |doc| doc.root as i64).unwrap_or(-1)
}

/// Renders the document root back to JSON text.
pub fn stringify_root(handle: i64) -> String {
    stringify(handle, root(handle))
}

pub fn stringify(handle: i64, index: i64) -> String {
    fn render(doc: &Doc, index: usize, out: &mut String) {
        match &doc.nodes[index] {
            Node::Null | Node::Missing => out.push_str("null"),
            Node::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
            Node::Int(number) => out.push_str(&number.to_string()),
            Node::Double(number) => out.push_str(&number.to_string()),
            Node::Str(text) => {
                out.push('"');
                for ch in text.chars() {
                    match ch {
                        '"' => out.push_str("\\\""),
                        '\\' => out.push_str("\\\\"),
                        '\n' => out.push_str("\\n"),
                        '\r' => out.push_str("\\r"),
                        '\t' => out.push_str("\\t"),
                        other if (other as u32) < 0x20 => {
                            out.push_str(&format!("\\u{:04x}", other as u32))
                        }
                        other => out.push(other),
                    }
                }
                out.push('"');
            }
            Node::Array(items) => {
                out.push('[');
                for (position, child) in items.iter().enumerate() {
                    if position > 0 {
                        out.push(',');
                    }
                    render(doc, *child, out);
                }
                out.push(']');
            }
            Node::Object(pairs) => {
                out.push('{');
                for (position, (key, child)) in pairs.iter().enumerate() {
                    if position > 0 {
                        out.push(',');
                    }
                    out.push_str(&serde_json::to_string(key).expect("serializing a string"));
                    out.push(':');
                    render(doc, *child, out);
                }
                out.push('}');
            }
        }
    }
    let doc = documents(handle)
        .read()
        .unwrap_or_else(|p| p.into_inner())
        .get(&handle)
        .cloned();
    let Some(doc) = doc else { return String::new() };
    if index < 0 || index as usize >= doc.nodes.len() {
        return String::new();
    }
    let mut out = String::new();
    render(&doc, index as usize, &mut out);
    out
}

/// Follows `path` starting at `base` (used for relative lookups from a node).
pub fn path_at(handle: i64, base: i64, path: &str) -> i64 {
    if !path.is_empty() && !path.contains(['.', '[']) {
        return child(handle, base, path);
    }
    with_doc(handle, |doc| {
        let mut current = base;
        for step in split_path(path) {
            current = match (doc.nodes.get(current as usize), step) {
                (Some(Node::Object(pairs)), Step::Key(key)) => pairs
                    .iter()
                    .find(|(name, _)| name == &key)
                    .map(|(_, child)| *child as i64)
                    .unwrap_or(-1),
                (Some(Node::Array(items)), Step::Index(i)) => items
                    .get(i as usize)
                    .map(|index| *index as i64)
                    .unwrap_or(-1),
                _ => return -1,
            };
            if current < 0 {
                return -1;
            }
        }
        current
    })
    .unwrap_or(-1)
}

pub fn path(handle: i64, path: &str) -> i64 {
    path_at(handle, root(handle), path)
}

enum Step {
    Key(String),
    Index(i64),
}

fn split_path(path: &str) -> Vec<Step> {
    let mut steps = Vec::new();
    let mut key = String::new();
    let mut chars = path.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '.' => {
                if !key.is_empty() {
                    steps.push(Step::Key(std::mem::take(&mut key)));
                }
            }
            '[' => {
                if !key.is_empty() {
                    steps.push(Step::Key(std::mem::take(&mut key)));
                }
                let mut digits = String::new();
                while let Some(&next) = chars.peek() {
                    chars.next();
                    if next == ']' {
                        break;
                    }
                    digits.push(next);
                }
                steps.push(Step::Index(digits.parse::<i64>().unwrap_or(-1)));
            }
            other => key.push(other),
        }
    }
    if !key.is_empty() {
        steps.push(Step::Key(key));
    }
    steps
}

fn with_node<T>(handle: i64, index: i64, f: impl FnOnce(&Node) -> T) -> Option<T> {
    if index < 0 {
        return None;
    }
    with_doc(handle, |doc| doc.nodes.get(index as usize).map(f)).flatten()
}

/// Convenience used by `jsonStringField`-style callers: root object field.
pub fn field_string(text: &str, key: &str) -> String {
    let handle = parse(text);
    if handle == 0 {
        return String::new();
    }
    let value = child(handle, root(handle), key);
    let out = if value < 0 {
        String::new()
    } else {
        as_string(handle, value)
    };
    release(handle);
    out
}

pub fn field_int(text: &str, key: &str) -> i64 {
    let handle = parse(text);
    if handle == 0 {
        return 0;
    }
    let value = child(handle, root(handle), key);
    let out = if value < 0 { 0 } else { as_int(handle, value) };
    release(handle);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nested_objects_and_arrays() {
        let handle = parse(r#"{"choices":[{"delta":{"content":"hi"}}],"n":3}"#);
        assert!(handle > 0);
        let content = path(handle, "choices[0].delta.content");
        assert!(content >= 0);
        assert_eq!(as_string(handle, content), "hi");
        assert_eq!(kind(handle, content), T_STRING);
        assert_eq!(as_int(handle, child(handle, root(handle), "n")), 3);
        release(handle);
    }

    #[test]
    fn handle_outlives_publisher_and_release_is_visible_to_readers() {
        let first = parse(r#"{"n":42}"#);
        let second = std::thread::spawn(move || {
            let local = parse(r#"{"n":7}"#);
            assert_ne!(first, local);
            assert_eq!(as_int(first, path(first, "n")), 42);
            release(first);
            local
        })
        .join()
        .unwrap();
        assert_eq!(root(first), -1);
        assert_eq!(as_int(second, path(second, "n")), 7);
        release(second);
    }

    #[test]
    fn missing_paths_are_null() {
        let handle = parse(r#"{"a":1}"#);
        assert_eq!(path(handle, "b"), -1);
        assert!(is_null(handle, -1));
        release(handle);
    }

    #[test]
    fn stringify_round_trips() {
        let handle = parse(r#"{"a":[1,2,"x"]}"#);
        let text = stringify_root(handle);
        assert_eq!(text, r#"{"a":[1,2,"x"]}"#);
        release(handle);
    }

    #[test]
    fn invalid_json_returns_zero() {
        assert_eq!(parse("{not json"), 0);
    }
}
