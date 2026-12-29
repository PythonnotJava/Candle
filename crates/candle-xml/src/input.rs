//! XML input is either already decoded Candle text, or a byte stream. Keep
//! files streaming even when decoding a legacy encoding or UTF-16.
use crate::Fault;
use encoding_rs::{Decoder, DecoderResult, Encoding, UTF_8, UTF_16BE, UTF_16LE};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Cursor, Read};

/// A byte source that may be moved between threads with its reader handle.
type Input = Box<dyn Read + Send>;
/// Size in bytes of the fixed output buffer used for incremental decoding.
const BLOCK: usize = 8192;

/// Report a failure at the start of input before parser coordinates exist.
fn bad(m: impl Into<String>) -> Fault {
    Fault::new(m, 1, 1)
}

/// Open decoded text, a file or a raw byte string and reconcile its encoding declaration with any byte order mark.
pub(crate) fn open(source: String, mode: i64, max: usize) -> Result<Input, Fault> {
    let raw: Input = match mode {
        0 => {
            if source.len() > max {
                return Err(bad("XML input exceeds maxBytes"));
            }
            let mut text = Cursor::new(source.into_bytes());
            if text.get_ref().starts_with(b"\xef\xbb\xbf") {
                text.set_position(3);
            }
            return Ok(Box::new(text));
        }
        1 => {
            let f = File::open(&source).map_err(|e| bad(format!("cannot read XML file: {e}")))?;
            let meta = f.metadata().map_err(|e| bad(e.to_string()))?;
            if !meta.is_file() || meta.len() > max as u64 {
                return Err(bad("expected a regular XML file within maxBytes"));
            }
            Box::new(f)
        }
        2 => {
            let bytes: Vec<u8> = source
                .chars()
                .take(max + 1)
                .map(|c| u8::try_from(c as u32).map_err(|_| bad("invalid XML byte")))
                .collect::<Result<_, _>>()?;
            if bytes.len() > max {
                return Err(bad("XML input exceeds maxBytes"));
            }
            Box::new(Cursor::new(bytes))
        }
        _ => return Err(bad("invalid XML input mode")),
    };
    let mut input = BufReader::with_capacity(BLOCK, raw);
    let head = input.fill_buf().map_err(|e| bad(e.to_string()))?;
    if head.len() > max {
        return Err(bad("XML input exceeds maxBytes"));
    }
    let (encoding, skip) = Encoding::for_bom(head).unwrap_or_else(|| {
        if head.starts_with(&[0, b'<', 0]) {
            (UTF_16BE, 0)
        } else if head.starts_with(&[b'<', 0]) {
            (UTF_16LE, 0)
        } else {
            (UTF_8, 0)
        }
    });
    let prefix = &head[skip..];
    let sample = if encoding == UTF_16LE || encoding == UTF_16BE {
        let chars = prefix.chunks_exact(2).map(|b| {
            let pair = [b[0], b[1]];
            if encoding == UTF_16BE {
                u16::from_be_bytes(pair)
            } else {
                u16::from_le_bytes(pair)
            }
        });
        String::from_utf16_lossy(&chars.collect::<Vec<_>>())
    } else {
        String::from_utf8_lossy(prefix).into_owned()
    };
    let mut selected = encoding;
    let mut ascii = false;
    let mut latin1 = false;
    if let Some(label) = declared_encoding(&sample)? {
        ascii = label.eq_ignore_ascii_case("us-ascii") || label.eq_ignore_ascii_case("ascii");
        latin1 = label.eq_ignore_ascii_case("iso-8859-1") || label.eq_ignore_ascii_case("latin1");
        let requested = if label.eq_ignore_ascii_case("utf-16") {
            if skip != 2 {
                return Err(bad("UTF-16 XML requires a byte order mark"));
            }
            encoding
        } else {
            Encoding::for_label_no_replacement(label.as_bytes())
                .ok_or_else(|| bad(format!("unsupported XML encoding: {label}")))?
        };
        if (skip > 0 || encoding != UTF_8 || requested == UTF_16LE || requested == UTF_16BE)
            && requested != encoding
        {
            return Err(bad("XML declaration conflicts with byte encoding"));
        }
        selected = requested;
    }
    input.consume(skip);
    Ok(Box::new(Transcode {
        input,
        decoder: selected.new_decoder_without_bom_handling(),
        ascii,
        latin1,
        data: [0; BLOCK],
        start: 0,
        end: 0,
        remaining: max - skip,
        finished: false,
    }))
}

/// Extract an optional encoding label from the XML declaration in the sampled prefix.
fn declared_encoding(head: &str) -> Result<Option<&str>, Fault> {
    let Some(rest) = head.strip_prefix("<?xml") else {
        return Ok(None);
    };
    if !rest.starts_with(char::is_whitespace) {
        return Ok(None);
    }
    let (declaration, _) = rest
        .split_once("?>")
        .ok_or_else(|| bad("unterminated or excessively long XML declaration"))?;
    let Some((_, tail)) = declaration.split_once("encoding") else {
        return Ok(None);
    };
    let raw = tail
        .trim_start()
        .strip_prefix('=')
        .ok_or_else(|| bad("expected encoding value"))?
        .trim_start();
    let quote = raw
        .chars()
        .next()
        .filter(|q| *q == '"' || *q == '\'')
        .ok_or_else(|| bad("expected quoted encoding name"))?;
    let (name, _) = raw[1..]
        .split_once(quote)
        .ok_or_else(|| bad("invalid XML encoding"))?;
    if !name.starts_with(|c: char| c.is_ascii_alphabetic())
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    {
        return Err(bad("invalid XML encoding name"));
    }
    Ok(Some(name))
}

/// Incrementally transcodes bounded XML bytes to UTF-8 without replacing malformed sequences.
struct Transcode {
    /// Buffered source positioned just after any initial byte order mark.
    input: BufReader<Input>,
    /// Stateful decoder that carries incomplete characters between input buffers.
    decoder: Decoder,
    /// Require every source byte to fit the declared ASCII encoding.
    ascii: bool,
    /// Map Latin-1 bytes directly to Unicode, including the C1 range.
    latin1: bool,
    /// UTF-8 output awaiting delivery to the XML parser.
    data: [u8; BLOCK],
    /// Offset of the next decoded byte to copy.
    start: usize,
    /// Exclusive end of the valid UTF-8 output in the buffer.
    end: usize,
    /// Source byte allowance remaining after the mark and consumed input.
    remaining: usize,
    /// Whether the decoder has consumed its final input and flushed pending data.
    finished: bool,
}

/// Exposes transcoded bytes through the streaming reader interface.
impl Read for Transcode {
    /// Drain buffered output first, rejecting invalid source bytes or exhausted limits on refill.
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        let invalid = |m| io::Error::new(io::ErrorKind::InvalidData, m);
        while self.start == self.end && !self.finished {
            let bytes = self.input.fill_buf()?;
            if bytes.len() > self.remaining {
                return Err(invalid("XML input exceeds maxBytes"));
            }
            if self.ascii && !bytes.is_ascii() {
                return Err(invalid("non-ASCII byte in ASCII XML"));
            }
            let consumed;
            self.start = 0;
            self.end = 0;
            self.finished = bytes.is_empty();
            if self.latin1 {
                // The encoding_rs label alias is Windows-1252. XML requests
                // ISO-8859-1 itself, including its distinct C1 range.
                consumed = bytes.len().min(BLOCK / 2);
                for &byte in &bytes[..consumed] {
                    self.end += char::from(byte)
                        .encode_utf8(&mut self.data[self.end..])
                        .len();
                }
            } else {
                let (status, read, written) = self.decoder.decode_to_utf8_without_replacement(
                    bytes,
                    &mut self.data,
                    self.finished,
                );
                match status {
                    DecoderResult::Malformed(_, _) => {
                        return Err(invalid("invalid XML byte sequence"));
                    }
                    DecoderResult::OutputFull => self.finished = false,
                    DecoderResult::InputEmpty => {}
                }
                consumed = read;
                self.end = written;
            }
            self.remaining -= consumed;
            self.input.consume(consumed);
        }
        let n = out.len().min(self.end - self.start);
        out[..n].copy_from_slice(&self.data[self.start..self.start + n]);
        self.start += n;
        Ok(n)
    }
}
