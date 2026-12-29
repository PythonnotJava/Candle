//! Buffered UTF-8 input, with bounded, in-memory general-entity references.
//! Entity replacement text cannot read past its own boundary or close tags
//! opened in the referring document.

use super::{At, MAX_NAME, Result, Source};
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::sync::Arc;

/// Distinguishes in-memory replacement text from a declared but unavailable external entity.
pub(super) enum Entity {
    /// Shared UTF-8 replacement bytes, expanded only when referenced.
    Internal(Arc<[u8]>),
    // Retain no identifier to resolve, just the fact that the name is bound.
    /// Marker for an external declaration that cannot be resolved.
    External,
}

/// Tracks progress and element balance inside one active replacement.
struct Expansion {
    /// Shared bytes of this entity or injected default attribute.
    bytes: Arc<[u8]>,
    /// Index of the next replacement byte.
    cursor: usize,
    /// Element depth at entry, which must be restored when the expansion finishes.
    depth: usize,
}

/// Reads normalized source bytes and nested replacement text under separate budgets.
pub(super) struct Bytes {
    /// Buffered physical input after any character-set conversion.
    reader: BufReader<Source>,
    /// Current position in the physical source, independent of expansion text.
    position: At,
    /// Whether a consumed carriage return may be followed by a line feed to skip.
    previous_cr: bool,
    /// Bytes still permitted from the physical UTF-8 stream.
    remaining: usize,
    /// Remaining allowance for injected replacement text and default attributes.
    expansion_budget: usize,
    /// Active replacement sources with the innermost one last.
    stack: Vec<Expansion>,
    /// Location used for diagnostics while replacement text is active.
    origin: At,
    /// General entity declarations available to the reference scanner.
    pub(super) entities: HashMap<String, Entity>,
}

/// Merge source and replacement streams without crossing token or element boundaries.
impl Bytes {
    /// Begin at line and column one and cap expansion by the smaller of the byte limit and eight MiB.
    pub(super) fn new(source: Source, max_bytes: usize) -> Self {
        let start = At { line: 1, column: 1 };
        Self {
            reader: BufReader::new(source),
            position: start,
            previous_cr: false,
            remaining: max_bytes,
            expansion_budget: max_bytes.min(8 * 1024 * 1024),
            stack: Vec::new(),
            origin: start,
            entities: HashMap::new(),
        }
    }

    /// Return the expansion origin when applicable, otherwise the physical source position.
    pub(super) fn at(&self) -> At {
        if self.stack.is_empty() {
            self.position
        } else {
            self.origin
        }
    }

    /// Return the number of active replacement streams for boundary checks.
    pub(super) fn level(&self) -> usize {
        self.stack.len()
    }

    /// Inspect the next physical byte without consuming it, mapping I/O errors to source coordinates.
    fn raw(&mut self) -> Result<Option<u8>> {
        let pos = self.position;
        let bytes = self
            .reader
            .fill_buf()
            .map_err(|e| pos.fault(e.to_string()))?;
        Ok(bytes.first().copied())
    }

    /// Charge one source byte and advance the buffered reader.
    fn consume_raw(&mut self) -> Result<()> {
        self.remaining = self
            .remaining
            .checked_sub(1)
            .ok_or_else(|| self.position.fault("XML byte limit exceeded"))?;
        self.reader.consume(1);
        Ok(())
    }

    /// Inspect the active source without crossing an entity boundary, skipping the LF of a CRLF pair.
    pub(super) fn peek(&mut self) -> Result<Option<u8>> {
        if let Some(entity) = self.stack.last() {
            return Ok(entity.bytes.get(entity.cursor).copied());
        }
        if self.previous_cr {
            self.previous_cr = false;
            if self.raw()? == Some(b'\n') {
                self.consume_raw()?;
            }
        }
        self.raw()
    }

    /// Consume a byte, normalize physical line endings and advance columns on UTF-8 leading bytes.
    pub(super) fn take(&mut self) -> Result<u8> {
        let byte = self
            .peek()?
            .ok_or_else(|| self.at().fault("unexpected end of XML input"))?;
        if let Some(entity) = self.stack.last_mut() {
            entity.cursor += 1;
            return Ok(byte);
        }
        self.consume_raw()?;
        if matches!(byte, b'\n' | b'\r') {
            self.previous_cr = byte == b'\r';
            self.position.line += 1;
            self.position.column = 1;
            return Ok(b'\n');
        }
        if byte & 0xc0 != 0x80 {
            self.position.column += 1;
        }
        Ok(byte)
    }

    /// Only resume an outer stream between complete tokens. An entity used
    /// in an attribute also cannot consume the closing quote of its caller.
    pub(super) fn resume(&mut self, level: usize, depth: usize) -> Result<()> {
        while self.stack.len() > level {
            let top = self.stack.last().unwrap();
            if top.cursor < top.bytes.len() {
                break;
            }
            if top.depth != depth {
                return Err(self.at().fault("unbalanced markup in XML entity"));
            }
            self.stack.pop();
        }
        Ok(())
    }

    /// Reject closing tags inside an entity that would close an element opened by its caller.
    pub(super) fn closing_tag(&self, depth: usize) -> Result<()> {
        if self.stack.last().is_some_and(|e| depth <= e.depth) {
            return Err(self.at().fault("XML entity closes an outer element"));
        }
        Ok(())
    }

    /// Leave the five predefined and numeric references for xml-rs. An
    /// internal general entity may contain markup, so feed it back through
    /// the same token reader, with the location of the original reference.
    pub(super) fn reference(&mut self, out: &mut Vec<u8>, depth: usize) -> Result<()> {
        let at = self.at();
        let start = out.len();
        out.push(self.take()?);
        loop {
            let b = self.take()?;
            out.push(b);
            if b == b';' {
                break;
            }
            if matches!(b, b'<' | b'&' | b' ' | b'\t' | b'\n') || out.len() - start > MAX_NAME + 1 {
                return Err(at.fault("invalid XML entity reference"));
            }
        }
        let name = std::str::from_utf8(&out[start + 1..out.len() - 1])
            .map_err(|_| at.fault("invalid UTF-8 entity reference"))?;
        if name.starts_with('#') || matches!(name, "amp" | "lt" | "gt" | "quot" | "apos") {
            return Ok(());
        }
        let bytes = match self.entities.get(name) {
            Some(Entity::Internal(bytes)) => bytes,
            Some(Entity::External) => {
                return Err(at.fault("external XML entity references are disabled"));
            }
            None => return Err(at.fault(format!("undefined XML entity &{name};"))),
        };
        self.inject(bytes.clone(), depth, at)?;
        out.truncate(start);
        Ok(())
    }

    /// DTD default attributes use the same budget as entity expansions.
    pub(super) fn inject(&mut self, bytes: Arc<[u8]>, depth: usize, at: At) -> Result<()> {
        if self.stack.len() >= 16 || self.stack.iter().any(|e| Arc::ptr_eq(&bytes, &e.bytes)) {
            return Err(at.fault("recursive or overly nested XML entity"));
        }
        self.expansion_budget = self
            .expansion_budget
            .checked_sub(bytes.len().max(1))
            .ok_or_else(|| at.fault("XML entity expansion limit exceeded"))?;
        self.origin = at;
        self.stack.push(Expansion {
            bytes,
            cursor: 0,
            depth,
        });
        Ok(())
    }
}
