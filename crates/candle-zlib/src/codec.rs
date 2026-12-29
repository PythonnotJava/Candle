//! Stateful DEFLATE processing shared by one-shot, chunked and legacy text APIs.
use candle_typed_data::LIMIT;
use zlib_rs::{
    Deflate, DeflateConfig, DeflateFlush, Inflate, InflateError, InflateFlush, Status, Strategy,
};

const CHUNK: usize = 32 * 1024;
type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Zlib,
    Gzip,
    Raw,
    Auto,
}

impl Format {
    fn parse(value: i64) -> Result<Self> {
        match value {
            0 => Ok(Self::Zlib),
            1 => Ok(Self::Gzip),
            2 => Ok(Self::Raw),
            3 => Ok(Self::Auto),
            _ => Err("Unknown compression format".into()),
        }
    }
}

/// A decoder waits for the first byte before choosing zlib or gzip in auto mode.
struct Decoder {
    format: Format,
    current: Option<Inflate>,
    dictionary: Option<Vec<u8>>,
    ended: bool,
}

impl Decoder {
    fn start(&mut self, first: u8) -> Result<()> {
        if self.format == Format::Auto {
            self.format = if first == 0x1f {
                Format::Gzip
            } else {
                Format::Zlib
            };
        }
        if self.format == Format::Gzip && self.dictionary.is_some() {
            return Err("gzip cannot use a preset dictionary".into());
        }
        if self.ended && self.format != Format::Gzip {
            return Err("Trailing bytes after compressed stream".into());
        }
        let mut inflater = Inflate::new(
            self.format != Format::Raw,
            if self.format == Format::Gzip { 31 } else { 15 },
        );
        if self.format == Format::Raw {
            if let Some(dict) = self.dictionary.take() {
                inflater.set_dictionary(&dict).map_err(|e| e.as_str())?;
            }
        }
        self.current = Some(inflater);
        self.ended = false;
        Ok(())
    }

    fn read(&mut self, input: &[u8], output: &mut [u8]) -> Result<(usize, usize, Status)> {
        let stream = self.current.as_mut().ok_or("Missing decompressor")?;
        let (before, written) = (stream.total_in(), stream.total_out());
        let status = match stream.decompress(input, output, InflateFlush::NoFlush) {
            Ok(status) => status,
            Err(InflateError::NeedDict { dict_id }) => {
                let dict = self.dictionary.take().ok_or_else(|| {
                    format!("Preset dictionary required (Adler-32 {dict_id:08x})")
                })?;
                stream
                    .set_dictionary(&dict)
                    .map_err(|_| "Incorrect preset dictionary")?;
                Status::Ok
            }
            Err(error) => {
                let detail = stream.error_message().unwrap_or_else(|| error.as_str());
                let message = match detail {
                    "invalid block type" => "reserved DEFLATE block type",
                    "invalid stored block lengths" => "invalid stored block length complement",
                    _ => detail,
                };
                return Err(format!("Invalid compressed data: {message}"));
            }
        };
        let used = (stream.total_in() - before) as usize;
        let made = (stream.total_out() - written) as usize;
        if status == Status::StreamEnd {
            self.current = None;
            self.ended = true;
        }
        Ok((used, made, status))
    }
}

enum Direction {
    Encode(Deflate),
    Decode(Decoder),
}

/// Operations on the same stream always share history and the remaining output budget.
pub(crate) struct Codec {
    direction: Direction,
    format: Format,
    started: bool,
    remaining: u64,
    scratch: Box<[u8]>,
}

impl Codec {
    pub(crate) fn new(
        encode: bool,
        format: i64,
        level: i64,
        strategy: i64,
        maximum: i64,
    ) -> Result<Self> {
        let format = Format::parse(format)?;
        let remaining =
            u64::try_from(maximum).map_err(|_| "maxOutputBytes must be non-negative")?;
        let direction = if encode {
            if !(-1..=9).contains(&level) {
                return Err("Compression level must be -1 or 0 through 9".into());
            }
            let strategy = i32::try_from(strategy)
                .ok()
                .and_then(|n| Strategy::try_from(n).ok())
                .ok_or("Invalid compression strategy")?;
            let window_bits = match format {
                Format::Zlib => 15,
                Format::Gzip => 31,
                Format::Raw => -15,
                Format::Auto => return Err("Auto detection is for decoding only".into()),
            };
            let config = DeflateConfig {
                level: level as i32,
                strategy,
                window_bits,
                ..DeflateConfig::default()
            };
            Direction::Encode(Deflate::new_with_config(config))
        } else {
            Direction::Decode(Decoder {
                format,
                current: None,
                dictionary: None,
                ended: false,
            })
        };
        Ok(Self {
            direction,
            format,
            started: false,
            remaining,
            scratch: vec![0; CHUNK].into_boxed_slice(),
        })
    }

    /// A delayed zlib dictionary is consumed only after the input requests its ID.
    pub(crate) fn dictionary(&mut self, bytes: &[u8]) -> Result<()> {
        if self.started {
            return Err("Specify the dictionary before the first chunk".into());
        }
        if self.format == Format::Gzip {
            return Err("gzip cannot use a preset dictionary".into());
        }
        if bytes.is_empty() {
            return Err("Preset dictionary cannot be empty".into());
        }
        match &mut self.direction {
            Direction::Encode(stream) => {
                stream.set_dictionary(bytes).map_err(|e| e.as_str())?;
            }
            Direction::Decode(decoder) => decoder.dictionary = Some(bytes.to_vec()),
        }
        self.started = true;
        Ok(())
    }

    /// Drain pending bytes even if a compressed chunk exactly fills the output buffer.
    pub(crate) fn process(&mut self, mut input: &[u8], flush: DeflateFlush) -> Result<Vec<u8>> {
        self.started = true;
        let finish = flush == DeflateFlush::Finish;
        let mut output = Vec::new();
        loop {
            // The extra byte detects overflow while still allowing an exact-size trailer.
            let limit = (LIMIT - output.len()) as u64;
            let capacity = (self.remaining.min(limit) + 1).min(CHUNK as u64) as usize;
            let dst = &mut self.scratch[..capacity];
            let (used, made, status) = match &mut self.direction {
                Direction::Encode(stream) => {
                    let (before, written) = (stream.total_in(), stream.total_out());
                    let status = stream.compress(input, dst, flush).map_err(|e| e.as_str())?;
                    (
                        (stream.total_in() - before) as usize,
                        (stream.total_out() - written) as usize,
                        status,
                    )
                }
                Direction::Decode(decoder) => {
                    if flush == DeflateFlush::SyncFlush {
                        return Err("Only encoders can flush".into());
                    }
                    if decoder.current.is_none() {
                        if let Some(first) = input.first() {
                            decoder.start(*first)?;
                        } else if decoder.ended || !finish {
                            break;
                        } else {
                            return Err("unexpected end of compressed stream".into());
                        }
                    }
                    decoder.read(input, dst)?
                }
            };
            if made as u64 > self.remaining {
                return Err("Decompressed data exceeds maxOutputBytes".into());
            }
            if made as u64 > limit {
                return Err("Single output exceeds 512 MiB, use smaller chunks".into());
            }
            self.remaining -= made as u64;
            output
                .try_reserve(made)
                .map_err(|_| "Cannot allocate compression output")?;
            output.extend_from_slice(&dst[..made]);
            input = &input[used..];
            if status == Status::StreamEnd {
                if input.is_empty() {
                    break;
                }
                if matches!(self.direction, Direction::Encode(_)) {
                    return Err("Unexpected compressor end".into());
                }
                continue;
            }
            if used == 0 && made == 0 {
                if finish {
                    return Err("unexpected end of compressed stream".into());
                }
                if !input.is_empty() {
                    return Err("Compression stream made no progress".into());
                }
                break;
            }
            if !finish && input.is_empty() && made < capacity {
                break;
            }
        }
        Ok(output)
    }
}

/// Shared entry point for the prelude's existing gzip text helpers.
pub fn gzip_bytes(input: &[u8], encode: bool) -> Result<Vec<u8>> {
    Codec::new(encode, 1, -1, 0, LIMIT as i64)?.process(input, DeflateFlush::Finish)
}
