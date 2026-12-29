//! Stress the codec independently of the language adapters.
use candle_typed_data::{Buffer, td_error};
use candle_zlib::*;

fn unpack(b: Buffer) -> Vec<u8> {
    assert_eq!(td_error(&b), "");
    b.read(0, b.size() as i64, |v| v.to_vec()).unwrap()
}

fn open(encode: bool, kind: i64, level: i64, strategy: i64, limit: i64) -> Stream {
    let s = cz_open(encode, kind, level, strategy, limit);
    assert_eq!(cz_error(&s), "");
    s
}

fn encode(data: &[u8], kind: i64) -> Vec<u8> {
    let s = open(true, kind, 6, 0, i64::MAX);
    unpack(cz_push(
        &s,
        &Buffer::new(data.to_vec()),
        0,
        data.len() as i64,
        true,
    ))
}

#[test]
fn levels_strategies_and_arbitrary_chunk_boundaries() {
    let data: Vec<u8> = (0usize..150003)
        .map(|i| (i.wrapping_mul(719) ^ (i >> 7)) as u8)
        .collect();
    let original = Buffer::new(data.clone());
    for format in 0..=2 {
        for level in [-1, 0, 1, 6, 9] {
            for strategy in 0..=4 {
                let s = open(true, format, level, strategy, i64::MAX);
                let mut compressed = unpack(cz_push(&s, &original, 0, 32768, false));
                compressed.extend(unpack(cz_drain(&s, false)));
                compressed.extend(unpack(cz_push(
                    &s,
                    &original,
                    32768,
                    data.len() as i64 - 32768,
                    true,
                )));
                let d = open(false, format, 0, 0, data.len() as i64);
                let mut decoded = Vec::new();
                for chunk in compressed.chunks(1019) {
                    decoded.extend(unpack(cz_push(
                        &d,
                        &Buffer::new(chunk.to_vec()),
                        0,
                        chunk.len() as i64,
                        false,
                    )));
                }
                decoded.extend(unpack(cz_drain(&d, true)));
                assert_eq!(decoded.len(), data.len());
                assert_eq!(decoded, data);
            }
        }
    }
}

#[test]
fn exact_or_insufficient_budget_across_gzip_boundaries() {
    let mut bytes = encode(&vec![7; 32768], 1);
    bytes.extend(encode(&[], 1));
    bytes.extend(encode(&vec![8; 32768], 1));
    for kind in [1, 3] {
        for limit in [0, 65535, 65536] {
            let d = open(false, kind, 0, 0, limit);
            let mut count = 0;
            for &b in &bytes {
                let result = cz_push(&d, &Buffer::new(vec![b]), 0, 1, false);
                if !td_error(&result).is_empty() {
                    assert!(td_error(&result).contains("maxOutputBytes"));
                    break;
                }
                count += result.size();
            }
            if limit == 65536 {
                assert_eq!(count + unpack(cz_drain(&d, true)).len(), 65536);
            } else {
                assert!(!cz_error(&d).is_empty());
            }
        }
    }
}

#[test]
fn reject_truncation_trailing_junk_and_malformed_views() {
    for format in 0..=2 {
        let mut bytes = encode(b"Hello, world!", format);
        let original = Buffer::new(bytes.clone());
        for end in 0..bytes.len() {
            let d = open(false, format, 0, 0, 128);
            assert_ne!(
                td_error(&cz_push(&d, &original, 0, end as i64, true)),
                "",
                "format={format} offset={end}"
            );
        }
        bytes.push(0x1f);
        let d = open(false, format, 0, 0, 128);
        let trailing = Buffer::new(bytes);
        assert_ne!(
            td_error(&cz_push(&d, &trailing, 0, trailing.size() as i64, true)),
            ""
        );
        let bad = open(true, format, 6, 0, i64::MAX);
        assert_ne!(td_error(&cz_push(&bad, &original, -1, 10, true)), "");
        assert_ne!(cz_error(&bad), "");
        assert!(cz_close(&bad));
    }
}

#[test]
fn checksums_can_be_computed_in_parallel_then_combined() {
    let a = Buffer::new(b"1234".to_vec());
    let b = Buffer::new(b"56789".to_vec());
    for (crc, seed, expected) in [(true, 0, 0xcbf43926), (false, 1, 0x091e01de)] {
        let (x, y) = std::thread::scope(|s| {
            let x = s.spawn(|| cz_checksum(&a, 0, 4, seed, crc));
            let y = s.spawn(|| cz_checksum(&b, 0, 5, seed, crc));
            (x.join().unwrap(), y.join().unwrap())
        });
        assert_eq!(cz_combine(x, y, 5, crc), expected);
        assert_eq!(cz_checksum(&b, 0, 5, x, crc), expected);
    }
}

#[test]
fn preset_dictionaries_are_snapshots_and_zlib_verifies_ids() {
    for format in [0, 2] {
        let data = Buffer::new(b"sample dictionary sample dictionary".to_vec());
        let dict = Buffer::new(b"xxsample dictionaryyy".to_vec());
        let encoder = open(true, format, 6, 0, i64::MAX);
        assert_eq!(cz_dict(&encoder, &dict, 2, 17), "");
        let encoded = cz_push(&encoder, &data, 0, data.size() as i64, true);
        assert_eq!(td_error(&encoded), "");
        let decoder = open(false, format, 0, 0, 100);
        assert_eq!(cz_dict(&decoder, &dict, 2, 17), "");
        dict.write(2, 17, |v| v.fill(0)).unwrap();
        let plain = cz_push(&decoder, &encoded, 0, encoded.size() as i64, true);
        assert_eq!(unpack(plain), unpack(data));
        if format == 0 {
            let bad = open(false, format, 0, 0, 100);
            assert_eq!(cz_dict(&bad, &dict, 2, 17), "");
            assert!(
                td_error(&cz_push(&bad, &encoded, 0, encoded.size() as i64, true))
                    .contains("dictionary")
            );
        }
    }
}
