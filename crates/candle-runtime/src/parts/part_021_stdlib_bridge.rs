// ----------------------------------------------------------- stdlib bridge
//
// `candle-stdlib` holds the implementations in plain Rust; these `extern "C"`
// entry points adapt them to Candle's managed objects. Naming convention:
// `candle_rt_std_<area>_<verb>`.

use candle_stdlib::{datetime, encode, fsx, hash, json, kv, processx, regexp};

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_mcp_start(catalog: *mut CandleObject, args: *mut CandleObject) -> i64 {
    candle_stdlib::mcp::start(&std_string(catalog), list_of_strings(args), false)
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_mcp_next() -> *mut CandleObject {
    heap_string(candle_stdlib::mcp::next_call())
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_mcp_reply(value: *mut CandleObject, failed: bool) {
    candle_stdlib::mcp::reply(&std_string(value), failed);
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_mcp_token() -> *mut CandleObject {
    heap_string(candle_stdlib::mcp::token())
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_mcp_now() -> i64 {
    candle_stdlib::mcp::now()
}
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_mcp_progress(value: f64, total: f64, message: *mut CandleObject) {
    candle_stdlib::mcp::progress(value, total, &std_string(message));
}

fn std_string(value: *mut CandleObject) -> String {
    string_bytes(value)
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
        .unwrap_or_default()
}

fn std_list(items: Vec<String>, type_id: u32) -> *mut CandleObject {
    // Previously a GC during the next heap_string call could free every
    // previous item: raw pointers stored in a Rust Vec are not GC roots.
    let mut heap = heap().lock().expect("Candle heap lock poisoned");
    let result = heap.allocate(
        ObjectPayload::List {
            elements: Vec::with_capacity(items.len()).into(),
            elements_are_references: true,
        },
        type_id,
    );
    for item in items {
        let child = heap.allocate_in_batch(ObjectPayload::String(item.into_bytes().into()), TYPE_STRING);
        // SAFETY: the heap is locked and no collection can occur in this batch.
        if let ObjectPayload::List { elements, .. } = unsafe { &mut (*result).payload } {
            elements.push(child as u64);
        }
    }
    result
}

use candle_stdlib::text as std_text;

fn std_bytes_list(bytes: impl Iterator<Item = u8>, type_id: u32) -> *mut CandleObject {
    let elements = bytes.map(u64::from).collect();
    heap().lock().unwrap().allocate(
        ObjectPayload::List { elements, elements_are_references: false }, type_id,
    )
}

fn std_bytes(value: *mut CandleObject) -> Vec<u8> {
    let heap = heap().lock().unwrap();
    if !heap.object_set.contains(&(value as usize)) { return Vec::new(); }
    // SAFETY: the list is live, and its storage stays locked during the copy.
    match unsafe { &(*value).payload } {
        ObjectPayload::List { elements, elements_are_references: false } =>
            elements.iter().map(|&n| n as u8).collect(),
        _ => Vec::new(),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_index_of(a: *mut CandleObject, b: *mut CandleObject) -> i64 {
    std_text::position(&std_string(a), &std_string(b), false)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_last_index_of(a: *mut CandleObject, b: *mut CandleObject) -> i64 {
    std_text::position(&std_string(a), &std_string(b), true)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_replace_all(a: *mut CandleObject, b: *mut CandleObject, c: *mut CandleObject) -> *mut CandleObject {
    heap_string(std_string(a).replace(&std_string(b), &std_string(c)))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_replace_first(a: *mut CandleObject, b: *mut CandleObject, c: *mut CandleObject) -> *mut CandleObject {
    heap_string(std_string(a).replacen(&std_string(b), &std_string(c), 1))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_ascii_upper(a: *mut CandleObject) -> *mut CandleObject {
    heap_string(std_string(a).to_ascii_uppercase())
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_ascii_lower(a: *mut CandleObject) -> *mut CandleObject {
    heap_string(std_string(a).to_ascii_lowercase())
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_split(a: *mut CandleObject, b: *mut CandleObject, type_id: u32) -> *mut CandleObject {
    std_list(std_text::split(&std_string(a), &std_string(b)), type_id)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_join(a: *mut CandleObject, b: *mut CandleObject) -> *mut CandleObject {
    // Borrow the pieces until the result is assembled. In particular a
    // StringBuffer should not allocate an extra String for every chunk.
    let mut text = String::new();
    {
        let heap = heap().lock().expect("Candle heap lock poisoned");
        if heap.object_set.contains(&(a as usize)) {
            // SAFETY: the heap lock prevents collection while reading the list.
            if let ObjectPayload::List { elements, elements_are_references: true } =
                unsafe { &(*a).payload }
            {
                let separator = std_string(b);
                for (index, &element) in elements.iter().enumerate() {
                    if index != 0 {
                        text.push_str(&separator);
                    }
                    if heap.object_set.contains(&(element as usize)) {
                        if let Some(bytes) = string_bytes(element as *mut CandleObject) {
                            text.push_str(&String::from_utf8_lossy(bytes));
                        }
                    }
                }
            }
        }
    }
    heap_string(text)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_bytes_from_raw(a: *mut CandleObject, type_id: u32) -> *mut CandleObject {
    std_bytes_list(std_string(a).chars().map(|ch| ch as u8), type_id)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_bytes_to_raw(a: *mut CandleObject) -> *mut CandleObject {
    heap_string(std_bytes(a).into_iter().map(char::from).collect())
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_utf8_encode(a: *mut CandleObject, type_id: u32) -> *mut CandleObject {
    std_bytes_list(std_string(a).bytes(), type_id)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_utf8_decode(a: *mut CandleObject) -> *mut CandleObject {
    heap_string(String::from_utf8_lossy(&std_bytes(a)).into_owned())
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_utf8_len(a: *mut CandleObject) -> i64 {
    string_bytes(a).map_or(0, |s| s.len() as i64)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_utf8_valid(a: *mut CandleObject) -> bool {
    std::str::from_utf8(&std_bytes(a)).is_ok()
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_format_int(a: i64) -> *mut CandleObject {
    heap_string(a.to_string())
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_format_double(a: f64) -> *mut CandleObject {
    heap_string(std_text::format_double(a))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_parse_int_or(a: *mut CandleObject, b: i64, c: i64) -> i64 {
    std_text::parse_int_or(&std_string(a), b, c)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_parse_double_or(a: *mut CandleObject, b: f64) -> f64 {
    std_string(a).trim().parse().unwrap_or(b)
}

// Most legacy predicates have Ret::Int, not Ret::Bool. The LLVM caller
// consumes all 64 bits, so return an explicit 0/1 rather than a Rust bool.
// --- JSON ---

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_json_parse(text: *mut CandleObject) -> i64 {
    json::parse(&std_string(text))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_json_release(handle: i64) {
    json::release(handle);
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_json_root(handle: i64) -> i64 {
    json::root(handle)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_json_path(
    handle: i64,
    index: i64,
    path: *mut CandleObject,
) -> i64 {
    let path = std_string(path);
    let base = if index < 0 { json::root(handle) } else { index };
    if base < 0 {
        return -1;
    }
    // A path starting with `.`/`[` is relative; bare keys resolve from `base`.
    let trimmed = path.trim_start_matches('.');
    let base_node = if trimmed.starts_with('[') { base } else { base };
    let found = json::path_at(handle, base_node, trimmed);
    found
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_json_child(
    handle: i64,
    index: i64,
    key: *mut CandleObject,
) -> i64 {
    json::child(handle, index, &std_string(key))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_json_at(handle: i64, index: i64, position: i64) -> i64 {
    json::at(handle, index, position)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_json_count(handle: i64, index: i64) -> i64 {
    json::count(handle, index)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_json_kind(handle: i64, index: i64) -> i64 {
    json::kind(handle, index)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_json_is_null(handle: i64, index: i64) -> i64 {
    i64::from(json::is_null(handle, index))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_json_as_string(handle: i64, index: i64) -> *mut CandleObject {
    heap_string(json::as_string(handle, index))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_json_as_int(handle: i64, index: i64) -> i64 {
    json::as_int(handle, index)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_json_as_double(handle: i64, index: i64) -> f64 {
    json::as_double(handle, index)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_json_as_bool(handle: i64, index: i64) -> i64 {
    i64::from(json::as_bool(handle, index))
}

#[cfg(test)]
mod predicate_abi_tests {
    use super::*;
    use candle_stdlib::primitives::{PRIMITIVES, Param, Ret};

    #[test]
    fn predicate_abi_uses_the_integer_width_declared_to_llvm() {
        // Rust's C bool only defines the low byte. Check both the native
        // signature and the compiler table, even when a particular CPU
        // happens to zero the rest of the return register.
        type P = *mut CandleObject;
        macro_rules! check {
            (($($arg:ty),*) => $($symbol:ident),+ $(,)?) => {{
                type Signature = extern "C" fn($($arg),*) -> i64;
                $(
                    let _: Signature = $symbol;
                    let entry = PRIMITIVES.iter().find(|e| e.symbol == stringify!($symbol)).unwrap();
                    assert_eq!(entry.ret, Ret::Int, "{}", entry.name);
                )+
            }};
        }
        check!((i64, i64) => candle_rt_std_json_is_null, candle_rt_std_json_as_bool);
        check!((i64) => candle_rt_std_cancel_flag, candle_rt_std_spawn_kill,
            candle_rt_std_chan_alive, candle_rt_std_http_stream_done);
        check!((P) => candle_rt_std_path_exists, candle_rt_std_path_is_dir,
            candle_rt_std_path_delete, candle_rt_std_secret_delete);
        check!((P, P) => candle_rt_std_regex_test, candle_rt_std_file_write_text,
            candle_rt_std_file_append_text, candle_rt_std_file_write_bytes,
            candle_rt_std_path_rename, candle_rt_std_path_copy, candle_rt_std_kv_save,
            candle_rt_std_kv_append_line, candle_rt_std_secret_set);
        check!((i64, P) => candle_rt_std_chan_send);
        let _: extern "C" fn(P, i64, i64, u32) -> P = candle_rt_std_path_walk;
        let walk = PRIMITIVES.iter().find(|e| e.name == "pathWalk").unwrap();
        assert_eq!(walk.params, &[Param::String, Param::Int, Param::Int]);
    }

    #[test]
    fn json_config_flags_return_exact_zero_or_one() {
        let handle = json::parse(r#"{"stream":true,"off":false,"missing":null}"#);
        let root = json::root(handle);
        for (key, null, enabled) in [("stream", 0, 1), ("off", 0, 0), ("missing", 1, 0)] {
            let slot = json::path_at(handle, root, key);
            assert!(slot >= 0);
            assert_eq!(candle_rt_std_json_is_null(handle, slot), null);
            assert_eq!(candle_rt_std_json_as_bool(handle, slot), enabled);
        }
        json::release(handle);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_json_stringify(handle: i64, index: i64) -> *mut CandleObject {
    heap_string(json::stringify(handle, index))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_json_keys(
    handle: i64,
    index: i64,
    list_type_id: u32,
) -> *mut CandleObject {
    std_list(json::keys(handle, index), list_type_id)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_json_quote(text: *mut CandleObject) -> *mut CandleObject {
    let text = std_string(text);
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other if (other as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", other as u32)),
            other => out.push(other),
        }
    }
    out.push('"');
    heap_string(out)
}

// --- encodings / hashing ---

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_base64_encode(text: *mut CandleObject) -> *mut CandleObject {
    heap_string(encode::base64_encode(std_string(text).as_bytes()))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_base64_decode(text: *mut CandleObject) -> *mut CandleObject {
    heap_string(
        String::from_utf8_lossy(&encode::base64_decode(&std_string(text))).into_owned(),
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_base64url_encode(text: *mut CandleObject) -> *mut CandleObject {
    heap_string(encode::base64url_encode(std_string(text).as_bytes()))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_hex_encode(text: *mut CandleObject) -> *mut CandleObject {
    heap_string(encode::hex_encode(std_string(text).as_bytes()))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_hex_decode(text: *mut CandleObject) -> *mut CandleObject {
    heap_string(String::from_utf8_lossy(&encode::hex_decode(&std_string(text))).into_owned())
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_url_encode(text: *mut CandleObject) -> *mut CandleObject {
    heap_string(encode::url_encode(&std_string(text), false))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_url_encode_path(text: *mut CandleObject) -> *mut CandleObject {
    heap_string(encode::url_encode(&std_string(text), true))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_url_decode(text: *mut CandleObject) -> *mut CandleObject {
    heap_string(encode::url_decode(&std_string(text)))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_sha256(text: *mut CandleObject) -> *mut CandleObject {
    heap_string(hash::sha256_hex(std_string(text).as_bytes()))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_sha1(text: *mut CandleObject) -> *mut CandleObject {
    heap_string(hash::sha1_hex(std_string(text).as_bytes()))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_hmac_sha256(
    key: *mut CandleObject,
    message: *mut CandleObject,
) -> *mut CandleObject {
    heap_string(hash::hmac_sha256_hex(
        std_string(key).as_bytes(),
        std_string(message).as_bytes(),
    ))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_uuid() -> *mut CandleObject {
    heap_string(hash::uuid_v4())
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_random_int(bound: i64) -> i64 {
    hash::random_int(bound)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_random_double() -> f64 {
    hash::random_double()
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_random_seed(seed: i64) {
    hash::seed_random(seed);
}

// --- time ---

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_datetime_field(
    millis: i64,
    offset_minutes: i64,
    name: *mut CandleObject,
) -> i64 {
    datetime::field(
        datetime::from_epoch_millis(millis, offset_minutes),
        &std_string(name),
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_datetime_format(
    millis: i64,
    offset_minutes: i64,
    pattern: *mut CandleObject,
) -> *mut CandleObject {
    heap_string(datetime::format(millis, offset_minutes, &std_string(pattern)))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_datetime_parse(text: *mut CandleObject) -> i64 {
    datetime::parse_iso(&std_string(text))
}

// --- regex ---

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_regex_test(
    pattern: *mut CandleObject,
    text: *mut CandleObject,
) -> i64 {
    i64::from(regexp::test(&std_string(pattern), &std_string(text)))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_regex_find(
    pattern: *mut CandleObject,
    text: *mut CandleObject,
    list_type_id: u32,
) -> *mut CandleObject {
    std_list(regexp::find(&std_string(pattern), &std_string(text)), list_type_id)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_regex_find_all(
    pattern: *mut CandleObject,
    text: *mut CandleObject,
    list_type_id: u32,
) -> *mut CandleObject {
    std_list(
        regexp::find_all(&std_string(pattern), &std_string(text)),
        list_type_id,
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_regex_replace_all(
    pattern: *mut CandleObject,
    text: *mut CandleObject,
    replacement: *mut CandleObject,
) -> *mut CandleObject {
    heap_string(regexp::replace_all(
        &std_string(pattern),
        &std_string(text),
        &std_string(replacement),
    ))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_regex_replace_first(
    pattern: *mut CandleObject,
    text: *mut CandleObject,
    replacement: *mut CandleObject,
) -> *mut CandleObject {
    heap_string(regexp::replace_first(
        &std_string(pattern),
        &std_string(text),
        &std_string(replacement),
    ))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_regex_split(
    pattern: *mut CandleObject,
    text: *mut CandleObject,
    limit: i64,
    list_type_id: u32,
) -> *mut CandleObject {
    std_list(
        regexp::split(&std_string(pattern), &std_string(text), limit),
        list_type_id,
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_regex_count(
    pattern: *mut CandleObject,
    text: *mut CandleObject,
) -> i64 {
    regexp::count(&std_string(pattern), &std_string(text))
}

// --- filesystem ---

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_file_read_text(path: *mut CandleObject) -> *mut CandleObject {
    heap_string(fsx::read_text(&std_string(path)))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_file_write_text(
    path: *mut CandleObject,
    text: *mut CandleObject,
) -> i64 {
    i64::from(fsx::write_text(&std_string(path), &std_string(text)))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_file_append_text(
    path: *mut CandleObject,
    text: *mut CandleObject,
) -> i64 {
    i64::from(fsx::append_text(&std_string(path), &std_string(text)))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_file_write_bytes(
    path: *mut CandleObject,
    text: *mut CandleObject,
) -> i64 {
    i64::from(fsx::write_bytes(&std_string(path), &std_string(text)))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_file_read_bytes(path: *mut CandleObject) -> *mut CandleObject {
    heap_string(fsx::read_bytes(&std_string(path)))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_path_exists(path: *mut CandleObject) -> i64 {
    i64::from(fsx::exists(&std_string(path)))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_path_is_dir(path: *mut CandleObject) -> i64 {
    i64::from(fsx::is_dir(&std_string(path)))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_path_rename(
    from: *mut CandleObject,
    to: *mut CandleObject,
) -> i64 {
    i64::from(fsx::rename(&std_string(from), &std_string(to)))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_path_copy(
    from: *mut CandleObject,
    to: *mut CandleObject,
) -> i64 {
    i64::from(fsx::copy(&std_string(from), &std_string(to)))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_path_delete(path: *mut CandleObject) -> i64 {
    i64::from(fsx::delete(&std_string(path)))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_path_size(path: *mut CandleObject) -> i64 {
    fsx::stat(&std_string(path)).size
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_path_modified(path: *mut CandleObject) -> i64 {
    fsx::stat(&std_string(path)).modified
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_path_join(
    parent: *mut CandleObject,
    child: *mut CandleObject,
) -> *mut CandleObject {
    heap_string(fsx::join(&std_string(parent), &std_string(child)))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_path_normalize(path: *mut CandleObject) -> *mut CandleObject {
    heap_string(fsx::normalize(&std_string(path)))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_path_parent(path: *mut CandleObject) -> *mut CandleObject {
    heap_string(fsx::parent(&std_string(path)))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_path_basename(path: *mut CandleObject) -> *mut CandleObject {
    heap_string(fsx::basename(&std_string(path)))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_path_extname(path: *mut CandleObject) -> *mut CandleObject {
    heap_string(fsx::extname(&std_string(path)))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_path_walk(
    root: *mut CandleObject,
    include_hidden: i64,
    max_depth: i64,
    list_type_id: u32,
) -> *mut CandleObject {
    std_list(
        fsx::walk(&std_string(root), include_hidden != 0, max_depth, false),
        list_type_id,
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_path_glob(
    root: *mut CandleObject,
    pattern: *mut CandleObject,
    list_type_id: u32,
) -> *mut CandleObject {
    std_list(
        fsx::glob(&std_string(root), &std_string(pattern)),
        list_type_id,
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_fs_grep(
    root: *mut CandleObject,
    needle: *mut CandleObject,
    list_type_id: u32,
) -> *mut CandleObject {
    std_list(
        fsx::grep(&std_string(root), &std_string(needle), None, true),
        list_type_id,
    )
}

// --- processes ---

// Process.run reads the two streams immediately after exec returns.
// Each worker must see the pair produced by its own child process.
thread_local! {
    static PROCESS_OUTPUT: std::cell::RefCell<(String, String)> = const {
        std::cell::RefCell::new((String::new(), String::new()))
    };
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_exec(
    program: *mut CandleObject,
    args: *mut CandleObject,
    cwd: *mut CandleObject,
) -> i64 {
    exec_with(program, args, cwd, -1)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_exec_timeout(
    program: *mut CandleObject,
    args: *mut CandleObject,
    cwd: *mut CandleObject,
    timeout_ms: i64,
) -> i64 {
    exec_with(program, args, cwd, timeout_ms)
}

fn exec_with(
    program: *mut CandleObject,
    args: *mut CandleObject,
    cwd: *mut CandleObject,
    timeout_ms: i64,
) -> i64 {
    let argv = list_of_strings(args);
    let (program, cwd) = (std_string(program), std_string(cwd));
    let result = blocking_io(|| processx::exec(&program, &argv, &cwd, &[], timeout_ms));
    PROCESS_OUTPUT.set((result.stdout, result.stderr));
    if result.timed_out {
        -2
    } else {
        result.status
    }
}

/// `exec` with environment variables and a cancel token.
///
/// `env` is `\n`-separated `NAME=VALUE` lines (same packing rule as `args`),
/// `timeout_ms <= 0` = no timeout, `token <= 0` = no cancellation.
#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_exec_env(
    program: *mut CandleObject,
    args: *mut CandleObject,
    cwd: *mut CandleObject,
    env: *mut CandleObject,
    timeout_ms: i64,
    token: i64,
) -> i64 {
    let argv = list_of_strings(args);
    let pairs: Vec<(String, String)> = std_string(env)
        .lines()
        .filter(|line| !line.is_empty())
        .filter_map(|line| line.split_once('='))
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    let (program, cwd) = (std_string(program), std_string(cwd));
    let result = blocking_io(|| processx::exec_ex(&program, &argv, &cwd, &pairs, timeout_ms, token));
    PROCESS_OUTPUT.set((result.stdout, result.stderr));
    if result.timed_out {
        -2
    } else {
        result.status
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_last_stdout() -> *mut CandleObject {
    heap_string(PROCESS_OUTPUT.with_borrow(|pair| pair.0.clone()))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_last_stderr() -> *mut CandleObject {
    heap_string(PROCESS_OUTPUT.with_borrow(|pair| pair.1.clone()))
}

fn list_of_strings(value: *mut CandleObject) -> Vec<String> {
    let Some(list) = (unsafe { value.as_ref() }) else {
        return Vec::new();
    };
    if let ObjectPayload::List { elements, elements_are_references: true } = &list.payload {
        return elements
            .iter()
            .map(|element| std_string(*element as *mut CandleObject))
            .collect();
    }
    // A plain String is treated as a `\n`-separated argv list: the Candle
    // process facade still packs its arguments for the original ABI.
    let packed = std_string(value);
    if packed.is_empty() {
        return Vec::new();
    }
    packed.split('\n').map(|part| part.to_string()).collect()
}

// --- cancel tokens ---

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_cancel_new() -> i64 {
    processx::cancel_new()
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_cancel_signal(token: i64) {
    processx::cancel_signal(token);
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_cancel_flag(token: i64) -> i64 {
    i64::from(processx::cancel_flag(token))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_cancel_wait(token: i64, timeout_ms: i64) -> i64 {
    blocking_io(|| processx::cancel_wait(token, timeout_ms))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_cancel_release(token: i64) {
    processx::cancel_release(token);
}

// --- spawn / kill (long-running tool) ---

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_spawn(
    program: *mut CandleObject,
    args: *mut CandleObject,
    cwd: *mut CandleObject,
) -> i64 {
    let (program, argv, cwd) = (std_string(program), list_of_strings(args), std_string(cwd));
    blocking_io(|| processx::spawn(&program, &argv, &cwd))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_spawn_running(handle: i64) -> i64 {
    processx::running(handle)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_spawn_kill(handle: i64) -> i64 {
    i64::from(blocking_io(|| processx::kill(handle)))
}

// --- key/value files (JSON documents + JSONL transcripts) ---

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_kv_load(path: *mut CandleObject) -> i64 {
    kv::load(&std_string(path))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_kv_save(
    path: *mut CandleObject,
    text: *mut CandleObject,
) -> i64 {
    i64::from(kv::save(&std_string(path), &std_string(text)))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_kv_append_line(
    path: *mut CandleObject,
    line: *mut CandleObject,
) -> i64 {
    i64::from(kv::append_line(&std_string(path), &std_string(line)))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_kv_read_lines(
    path: *mut CandleObject,
    list_type_id: u32,
) -> *mut CandleObject {
    std_list(kv::read_lines(&std_string(path)), list_type_id)
}

// --- credentials ---

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_secret_get(name: *mut CandleObject) -> *mut CandleObject {
    heap_string(candle_stdlib::secret::get(&std_string(name)))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_secret_set(
    name: *mut CandleObject,
    value: *mut CandleObject,
) -> i64 {
    i64::from(candle_stdlib::secret::set(&std_string(name), &std_string(value)))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_secret_delete(name: *mut CandleObject) -> i64 {
    i64::from(candle_stdlib::secret::delete(&std_string(name)))
}

// --- logging / diff / channels / token budget (candle-stdlib::agent) ---

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_log_write(level: i64, message: *mut CandleObject) {
    candle_stdlib::agent::log::write(level, &std_string(message));
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_log_set_path(path: *mut CandleObject) {
    candle_stdlib::agent::log::set_path(&std_string(path));
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_log_set_level(level: i64) {
    candle_stdlib::agent::log::set_level(level);
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_log_level() -> i64 {
    candle_stdlib::agent::log::level()
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_diff_unified(
    before: *mut CandleObject,
    after: *mut CandleObject,
) -> *mut CandleObject {
    heap_string(candle_stdlib::agent::diffx::unified(
        &std_string(before),
        &std_string(after),
    ))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_diff_changed(
    before: *mut CandleObject,
    after: *mut CandleObject,
) -> i64 {
    candle_stdlib::agent::diffx::changed(&std_string(before), &std_string(after))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_chan_open() -> i64 {
    candle_stdlib::agent::chan::open()
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_chan_send(id: i64, text: *mut CandleObject) -> i64 {
    i64::from(candle_stdlib::agent::chan::send(id, &std_string(text)))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_chan_recv(id: i64, timeout_ms: i64) -> *mut CandleObject {
    heap_string(candle_stdlib::agent::chan::recv(id, timeout_ms).unwrap_or_default())
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_chan_pending(id: i64) -> i64 {
    candle_stdlib::agent::chan::pending(id)
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_chan_close(id: i64) {
    candle_stdlib::agent::chan::close(id);
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_chan_alive(id: i64) -> i64 {
    i64::from(candle_stdlib::agent::chan::alive(id))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_tokens_estimate(text: *mut CandleObject) -> i64 {
    candle_stdlib::agent::tokens::estimate(&std_string(text))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_tokens_truncate(text: *mut CandleObject, limit: i64) -> *mut CandleObject {
    heap_string(candle_stdlib::agent::tokens::truncate(&std_string(text), limit))
}

// --- gzip (P3: payload compression for tool output / transcripts) ---

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_gzip(text: *mut CandleObject) -> *mut CandleObject {
    // gzip output is binary; Candle strings must be UTF-8, so it is hex encoded
    // (`gunzipText` reverses it). Round-tripping through a lossy UTF-8 conversion
    // silently destroyed the payload.
    let bytes = encode::gzip(std_string(text).as_bytes());
    heap_string(encode::hex_encode(&bytes))
}

#[unsafe(no_mangle)]
pub extern "C" fn candle_rt_std_gunzip(text: *mut CandleObject) -> *mut CandleObject {
    let raw = encode::hex_decode(&std_string(text));
    let bytes = encode::gunzip(&raw);
    heap_string(String::from_utf8_lossy(&bytes).into_owned())
}
