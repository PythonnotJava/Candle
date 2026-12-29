use super::*;
use std::io::Read;

/// Represent each test byte as a single Candle raw-string character.
fn raw(bytes: &[u8]) -> String {
    bytes.iter().copied().map(char::from).collect()
}

/// Decode fixture bytes through the same bounded input adapter used by reader handles.
fn decode(bytes: &[u8]) -> Result<String, String> {
    let mut reader = input::open(raw(bytes), 2, bytes.len()).map_err(|e| e.message)?;
    let mut result = String::new();
    reader
        .read_to_string(&mut result)
        .map_err(|e| e.to_string())?;
    Ok(result)
}

/// Verify BOM detection and reject declarations that conflict with the actual byte encoding.
#[test]
fn detects_bom_and_checks_declared_encoding() {
    let doc = "<?xml version='1.0' encoding='UTF-16'?><文>🕯</文>";
    for little in [false, true] {
        let bytes: Vec<_> = std::iter::once(0xfeff)
            .chain(doc.encode_utf16())
            .flat_map(|u| {
                if little {
                    u.to_le_bytes()
                } else {
                    u.to_be_bytes()
                }
            })
            .collect();
        assert_eq!(decode(&bytes).unwrap(), doc);
        assert!(decode(&bytes[..bytes.len() - 1]).is_err());
    }
    assert!(decode(b"\xef\xbb\xbf<?xml version='1.0' encoding='GBK'?><x/>").is_err());
    assert!(decode(b"<?xml version='1.0' encoding='missing'?><x/>").is_err());
    assert!(decode(b"<?xml version='1.0' encoding='ascii'?><x>\xff</x>").is_err());
    assert!(decode(b"<x>\xf0\x90").is_err());
}

/// Exercise multibyte decoding at the boundary between input buffers.
#[test]
fn multibyte_character_split_across_input_buffers() {
    let text = format!("<x>{}🕯文</x>", "a".repeat(8188));
    assert_eq!(decode(text.as_bytes()).unwrap(), text);
    let latin = b"<?xml version='1.0' encoding='ISO-8859-1'?><x>\xe9\x85</x>";
    assert!(decode(latin).unwrap().ends_with("<x>é\u{85}</x>"));
    let gbk = b"<?xml version='1.0' encoding='GBK'?><x>\xd6\xd0\xce\xc4</x>";
    assert!(decode(gbk).unwrap().ends_with("<x>中文</x>"));
}

/// Read one native event batch and decode its JSON envelope for assertions.
fn batch(id: i64, n: i64) -> Value {
    serde_json::from_str(&read(id, n)).unwrap()
}

/// Verify that only the leading byte order mark is consumed by the decoder.
#[test]
fn consumes_only_the_initial_byte_order_mark() {
    for mode in [0, 2] {
        for (input, valid) in [("\u{feff}<r/>", true), ("\u{feff}\u{feff}<r/>", false)] {
            let source = if mode == 0 {
                input.to_owned()
            } else {
                raw(input.as_bytes())
            };
            let res = batch(open(source, mode, 16, 16, 128), 10);
            assert_eq!(res["error"].is_null(), valid, "{res}");
        }
    }
}

/// Check handle isolation, independent batch progress and deterministic cleanup.
#[test]
fn streaming_readers_are_independent_and_close_deterministically() {
    let a = open("<a><b/></a>".into(), 0, 16, 16, 128);
    let b = open("<c/>".into(), 0, 16, 16, 128);
    assert_eq!(batch(a, 1)["events"][0]["name"], "a");
    let all = batch(b, 10);
    assert_eq!(all["events"][1]["kind"], "end");
    assert_eq!(all["done"], true);
    assert!(!registry().readers.contains_key(&b));
    assert_eq!(batch(a, 1)["events"][0]["name"], "b");
    close(a);
    close(a);
    assert!(batch(a, 1)["error"].is_string());
    for args in [(0, 0, 100, 100), (0, 8, 100, 2), (1, 8, 100, 100)] {
        let id = open("<r/>".into(), args.0, args.1, args.2, args.3);
        let res = batch(id, 1);
        assert!(res["error"].is_string());
        assert!(!registry().readers.contains_key(&id));
    }
}

/// Read a large file incrementally and verify that early closure releases its handle.
#[test]
fn file_reader_handles_many_batches_and_early_close() {
    let path = std::env::temp_dir().join(format!("candle-xml-{}-文档.xml", std::process::id()));
    let text = format!("<r>{}</r>", "<v>计数</v>".repeat(8192));
    std::fs::write(&path, text.as_bytes()).unwrap();
    let start = || {
        open(
            path.to_str().unwrap().to_string(),
            1,
            16,
            20000,
            text.len() as i64,
        )
    };
    let partial = start();
    assert_eq!(batch(partial, 4)["events"].as_array().unwrap().len(), 4);
    close(partial);
    let id = start();
    let mut count = 0;
    loop {
        let result = batch(id, 128);
        assert!(result["error"].is_null(), "{result}");
        count += result["events"].as_array().unwrap().len();
        if result["done"] == true {
            break;
        }
    }
    std::fs::remove_file(path).unwrap();
    assert_eq!(count, 2 + 8192 * 3);
}
