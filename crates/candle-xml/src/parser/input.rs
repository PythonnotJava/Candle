//! Pass one lexical unit at a time to xml-rs and queue its original coordinates.
//! The queue also holds the next unit when xml-rs reads ahead to end a text run.

use super::source::Bytes;
use super::{At, Fault, MAX_ATTRIBUTES, MAX_NAME, Result, Source, dtd, valid_qname};
use std::collections::{HashSet, VecDeque};
use std::io::{self, Read};

/// Associates an original location and lexical details with one event expected from xml-rs.
pub(super) struct Mark {
    /// Position of the lexical unit before adaptation.
    pub(super) at: At,
    /// Information needed to restore the original spelling or event kind.
    pub(super) metadata: Metadata,
}

/// Details retained outside xml-rs so normalization and lookahead do not discard source information.
pub(super) enum Metadata {
    /// Event whose type and content need no special reconstruction.
    Normal,
    /// Declaration whose original version may differ from the one passed to xml-rs.
    Declaration {
        /// Complete declaration as read from the source.
        raw: String,
        /// Original version label before applying XML 1.0 character rules.
        version: String,
    },
    /// Internal document type represented by a temporary processing instruction.
    Doctype {
        /// Root element name declared by the DOCTYPE.
        name: String,
        /// Original document type markup including the internal subset.
        raw: String,
    },
    /// Top-level whitespace that the event reader might otherwise discard.
    Space(String),
    /// Start tag with namespace declarations to merge back into its attribute list.
    Tag {
        /// Original attribute positions paired with declared prefixes.
        declarations: Vec<(usize, String)>,
        /// Whether the element used the built-in xml prefix before adaptation.
        xml_prefix: bool,
    },
    /// Closing event for a normal or empty-element tag.
    End {
        /// Whether to restore the built-in xml prefix on the closing name.
        xml_prefix: bool,
    },
}

/// Adapts a bounded byte source one lexical unit at a time and tracks the corresponding event marks.
pub(super) struct Input {
    /// Primary input with entity expansion and source position tracking.
    bytes: Bytes,
    /// Adapted bytes of the current lexical unit.
    buffer: Vec<u8>,
    /// Next byte in the unit to return to xml-rs.
    cursor: usize,
    /// Pending coordinates and metadata in the same order as parser events.
    marks: VecDeque<Mark>,
    /// Original lexical failure retained while the read interface reports an I/O error.
    failed: Option<Fault>,
    /// Whether a document element has already begun.
    root: bool,
    /// Whether a document type has already been encountered.
    doctype: bool,
    /// Number of open elements.
    depth: usize,
    /// Maximum permitted element nesting.
    max_depth: usize,
    /// Remaining lexical byte allowance after charging previously emitted units.
    max_bytes: usize,
    /// Per-element count of active declarations and flag for the original xml prefix.
    scopes: Vec<(usize, bool)>,
    /// Attribute defaults and whitespace rules collected from the internal subset.
    rules: dtd::Rules,
}

/// Recognize the four XML whitespace bytes.
fn space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r')
}

/// Preserve source coordinates and namespace information while preparing normalized XML for xml-rs.
impl Input {
    /// Initialize a scanner with independent depth and byte bounds and no open elements.
    pub(super) fn new(source: Source, max_depth: usize, max_bytes: usize) -> Self {
        Self {
            bytes: Bytes::new(source, max_bytes),
            buffer: Vec::new(),
            cursor: 0,
            marks: VecDeque::new(),
            failed: None,
            root: false,
            doctype: false,
            depth: 0,
            max_depth,
            max_bytes,
            scopes: Vec::new(),
            rules: dtd::Rules::new(),
        }
    }

    /// Distinguish a real declaration from the implicit document-start event.
    pub(super) fn has_declaration(&self) -> bool {
        matches!(
            self.marks.front().map(|m| &m.metadata),
            Some(Metadata::Declaration { .. })
        )
    }

    /// Prefer a saved lexical diagnostic, falling back to the next mark or current byte position.
    pub(super) fn error(&mut self, message: &str) -> Fault {
        self.failed.take().unwrap_or_else(|| {
            self.marks
                .front()
                .map_or_else(|| self.bytes.at(), |m| m.at)
                .fault(message)
        })
    }

    /// Remove the oldest event mark and report a mismatch if none is available.
    pub(super) fn take_mark(&mut self) -> Result<Mark> {
        self.marks
            .pop_front()
            .ok_or_else(|| self.bytes.at().fault("missing XML event location"))
    }

    /// Copy one input byte into the current unit and return it for syntax checks.
    fn copy_byte(&mut self) -> Result<u8> {
        let b = self.bytes.take()?;
        self.buffer.push(b);
        Ok(b)
    }

    /// Check and copy an exact byte sequence into the unit.
    fn expect(&mut self, sequence: &[u8]) -> Result<()> {
        for &b in sequence {
            let at = self.bytes.at();
            if self.copy_byte()? != b {
                return Err(at.fault("invalid XML markup"));
            }
        }
        Ok(())
    }

    /// Copy through the terminating delimiter of a delimited markup section.
    fn until(&mut self, delimiter: &[u8]) -> Result<()> {
        let start = self.buffer.len();
        loop {
            self.copy_byte()?;
            if self.buffer[start..].ends_with(delimiter) {
                return Ok(());
            }
        }
    }

    /// Copy whitespace and indicate whether a separator was present.
    fn whitespace(&mut self) -> Result<bool> {
        let start = self.buffer.len();
        while self.bytes.peek()?.is_some_and(space) {
            self.copy_byte()?;
        }
        Ok(start != self.buffer.len())
    }

    /// Read a bounded name and return the corresponding text in the unit buffer.
    fn name(&mut self) -> Result<&str> {
        let start = self.buffer.len();
        let at = self.bytes.at();
        while let Some(b) = self.bytes.peek()? {
            if space(b) || matches!(b, b'/' | b'>' | b'=') {
                break;
            }
            self.copy_byte()?;
            if self.buffer.len() - start > MAX_NAME {
                return Err(at.fault("XML name length limit exceeded"));
            }
        }
        let name = std::str::from_utf8(&self.buffer[start..])
            .map_err(|_| at.fault("invalid UTF-8 name"))?;
        if !valid_qname(name) {
            return Err(at.fault("invalid qualified XML name"));
        }
        Ok(name)
    }

    /// Normalize a quoted attribute, expanding references without letting entity text terminate the caller's value.
    fn attribute_value(&mut self, tokenized: bool) -> Result<()> {
        let level = self.bytes.level();
        let quote = self.copy_byte()?;
        let start = self.buffer.len();
        if !matches!(quote, b'\'' | b'"') {
            return Err(self.bytes.at().fault("XML attributes must be quoted"));
        }
        loop {
            self.bytes.resume(level, self.depth)?;
            if self.bytes.peek()? == Some(b'&') {
                let before = self.buffer.len();
                self.bytes.reference(&mut self.buffer, self.depth)?;
                if tokenized && numeric_space(&self.buffer[before..]) {
                    self.buffer.truncate(before);
                    self.buffer.push(b' ');
                }
                continue;
            }
            let at = self.bytes.at();
            match self.bytes.take()? {
                b if b == quote && self.bytes.level() == level => {
                    if tokenized {
                        collapse_spaces(&mut self.buffer, start);
                    }
                    self.buffer.push(b);
                    return Ok(());
                }
                b if b == quote => {
                    self.buffer
                        .extend_from_slice(if b == b'"' { b"&quot;" } else { b"&apos;" })
                }
                b'<' => return Err(at.fault("unescaped < in XML attribute")),
                b'\t' | b'\n' | b'\r' => self.buffer.push(b' '),
                b => self.buffer.push(b),
            }
            if self.buffer.len() > self.max_bytes {
                return Err(at.fault("XML byte limit exceeded"));
            }
        }
    }

    /// Process a start tag, apply missing DTD defaults and enqueue both events for an empty element.
    fn tag(&mut self, at: At) -> Result<()> {
        if self.depth >= self.max_depth {
            return Err(at.fault("XML depth limit exceeded"));
        }
        if self.depth == 0 && self.root {
            return Err(at.fault("multiple XML root elements"));
        }
        self.root = true;
        let has_rules = !self.rules.is_empty();
        let name = self.name()?;
        let key = has_rules.then(|| name.to_owned());
        // xml-rs rejects the predefined xml prefix on element names. Keep
        // the original prefix flag separately so <xml:a> and <xml_a> can
        // never be paired, and leave namespace checks for attributes intact.
        let xml_prefix = name.starts_with("xml:");
        if xml_prefix {
            self.buffer[4] = b'_';
        }
        let rules = key.and_then(|name| self.rules.get(&name).cloned());
        let mut defaults = rules.iter().flat_map(|r| r.defaults.iter());
        let mut seen = HashSet::new();
        let level = self.bytes.level();
        let mut declarations = Vec::new();
        let mut prefixes = HashSet::new();
        let mut active = self.scopes.last().map_or(0, |&(count, _)| count);
        let mut count = 0;
        let empty = loop {
            self.bytes.resume(level, self.depth)?;
            let separated = self.whitespace()?;
            if matches!(self.bytes.peek()?, Some(b'>' | b'/')) {
                // Apply the first declaration only when the attribute was
                // absent, including #FIXED in this non-validating parser.
                // Feeding a quoted default through the normal scanner keeps
                // namespace declarations and entity handling identical.
                if let Some((_, snippet)) = defaults.find(|(name, _)| !seen.contains(name)) {
                    self.bytes.inject(snippet.clone(), self.depth, at)?;
                    continue;
                }
            }
            match self.bytes.peek()? {
                Some(b'>') => {
                    self.copy_byte()?;
                    break false;
                }
                Some(b'/') => {
                    self.expect(b"/>")?;
                    break true;
                }
                _ if !separated => return Err(self.bytes.at().fault("invalid XML start tag")),
                _ => {}
            }
            if count >= MAX_ATTRIBUTES {
                return Err(at.fault("XML attribute limit exceeded"));
            }
            let name = self.name()?;
            let tokenized = rules.as_ref().is_some_and(|attrs| {
                seen.insert(name.to_owned());
                attrs.tokenized.get(name) == Some(&true)
            });
            let prefix = if name == "xmlns" {
                Some("")
            } else {
                name.strip_prefix("xmlns:")
            };
            let declaration = prefix.is_some();
            if let Some(prefix) = prefix {
                active += 1;
                if active > MAX_ATTRIBUTES {
                    return Err(at.fault("too many active XML namespace declarations"));
                }
                if !prefixes.insert(prefix.to_owned()) {
                    return Err(at.fault("duplicate XML namespace declaration"));
                }
                declarations.push((count, prefix.to_owned()));
            }
            self.whitespace()?;
            self.expect(b"=")?;
            self.whitespace()?;
            let start = self.buffer.len();
            self.attribute_value(tokenized)?;
            // xml-rs resolves a URI onto every name using its prefix. Bound
            // the size of a single expansion before it allocates those copies.
            if declaration && self.buffer.len() - start > 4096 + 2 {
                return Err(at.fault("XML namespace URI length limit exceeded"));
            }
            count += 1;
        };
        self.marks.push_back(Mark {
            at,
            metadata: Metadata::Tag {
                declarations,
                xml_prefix,
            },
        });
        if empty {
            self.marks.push_back(Mark {
                at,
                metadata: Metadata::End { xml_prefix },
            });
        } else {
            self.scopes.push((active, xml_prefix));
            self.depth += 1;
        }
        Ok(())
    }

    /// Dispatch markup after an opening angle bracket, checking nesting and tracking lexical details.
    fn markup(&mut self, at: At) -> Result<()> {
        self.expect(b"<")?;
        let metadata = match self.bytes.peek()? {
            Some(b'/') => {
                self.bytes.closing_tag(self.depth)?;
                let (_, xml_prefix) = self
                    .scopes
                    .pop()
                    .ok_or_else(|| at.fault("unexpected XML closing tag"))?;
                self.depth -= 1;
                self.copy_byte()?;
                if self.name()?.starts_with("xml:") != xml_prefix {
                    return Err(at.fault("mismatched XML closing tag"));
                }
                if xml_prefix {
                    self.buffer[5] = b'_';
                }
                self.whitespace()?;
                self.expect(b">")?;
                Metadata::End { xml_prefix }
            }
            Some(b'?') => {
                self.copy_byte()?;
                self.until(b"?>")?;
                if self.buffer.starts_with(b"<?xml")
                    && self.buffer.get(5).copied().is_some_and(space)
                {
                    if self.buffer.contains(&b'&') {
                        return Err(at.fault("references not allowed in XML declaration"));
                    }
                    self.declaration(at)?
                } else {
                    Metadata::Normal
                }
            }
            Some(b'!') => {
                self.copy_byte()?;
                match self.bytes.peek()? {
                    Some(b'-') => {
                        self.expect(b"--")?;
                        self.until(b"-->")?;
                        Metadata::Normal
                    }
                    Some(b'[') => {
                        self.expect(b"[CDATA[")?;
                        self.until(b"]]>")?;
                        Metadata::Normal
                    }
                    Some(b'D') if !self.root && !self.doctype => {
                        self.doctype = true;
                        self.expect(b"DOCTYPE")?;
                        let (name, raw) = dtd::read(
                            &mut self.bytes,
                            std::mem::take(&mut self.buffer),
                            at,
                            &mut self.rules,
                        )?;
                        // XML declarations and root whitespace are position-sensitive.
                        // A PI placeholder keeps the parser in the prolog and never
                        // exposes a DTD to a second entity resolver.
                        self.buffer.extend_from_slice(b"<?d?>");
                        Metadata::Doctype { name, raw }
                    }
                    _ => return Err(at.fault("unexpected XML markup declaration")),
                }
            }
            _ => return self.tag(at),
        };
        self.marks.push_back(Mark { at, metadata });
        Ok(())
    }

    /// Gather character data until markup, preserving whitespace outside the root and rejecting other top-level text.
    fn text(&mut self, at: At) -> Result<()> {
        loop {
            self.bytes.resume(0, self.depth)?;
            match self.bytes.peek()? {
                Some(b'<') | None => break,
                Some(b) if self.depth == 0 && !space(b) => {
                    return Err(self.bytes.at().fault("unexpected text outside XML root"));
                }
                Some(b'&') => self.bytes.reference(&mut self.buffer, self.depth)?,
                Some(_) => {
                    self.copy_byte()?;
                }
            }
            if self.buffer.len() > self.max_bytes {
                return Err(at.fault("XML byte limit exceeded"));
            }
        }
        if self.buffer.is_empty() {
            return Ok(());
        }
        let metadata = if self.depth == 0 {
            // xml-rs otherwise swallows the last whitespace before EOF.
            let raw = String::from_utf8(std::mem::take(&mut self.buffer))
                .map_err(|_| at.fault("invalid UTF-8 whitespace"))?;
            self.buffer.extend_from_slice(b"<?w?>");
            Metadata::Space(raw)
        } else {
            Metadata::Normal
        };
        self.marks.push_back(Mark { at, metadata });
        Ok(())
    }

    // XML 1.0 Fifth Edition accepts VersionNum 1.[0-9]+. Keep the exact
    // declaration in the event but always check its content under XML 1.0,
    // including for later minor version labels.
    /// Preserve the declared version but use XML 1.0 rules when parsing its content.
    fn declaration(&mut self, at: At) -> Result<Metadata> {
        let raw = std::str::from_utf8(&self.buffer)
            .map_err(|_| at.fault("invalid UTF-8 XML declaration"))?
            .to_owned();
        let quote = raw
            .find(['\'', '"'])
            .ok_or_else(|| at.fault("missing XML version"))?;
        let start = quote + 1;
        let sep = raw.as_bytes()[quote] as char;
        let end = start
            + raw[start..]
                .find(sep)
                .ok_or_else(|| at.fault("unterminated XML version"))?;
        let version = raw[start..end].to_owned();
        if !version
            .strip_prefix("1.")
            .is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err(at.fault("invalid XML version"));
        }
        if version != "1.0" {
            self.buffer.splice(start..end, *b"1.0");
        }
        Ok(Metadata::Declaration { raw, version })
    }

    /// Refill with one nonempty lexical unit and charge its original size for synthetic events.
    fn fill(&mut self) -> Result<()> {
        self.cursor = 0;
        self.buffer.clear();
        // The decoder consumed the optional BOM. A second U+FEFF here is
        // character data outside the document element and must be rejected.
        while self.buffer.is_empty() {
            self.bytes.resume(0, self.depth)?;
            let at = self.bytes.at();
            match self.bytes.peek()? {
                None => break,
                Some(b'<') => self.markup(at)?,
                Some(_) => self.text(at)?,
            }
        }
        // Account for actual lexical bytes, never our internal PI markers.
        let length = match self.marks.back().map(|m| &m.metadata) {
            Some(Metadata::Space(raw) | Metadata::Doctype { raw, .. }) => raw.len(),
            _ => self.buffer.len(),
        };
        self.max_bytes = self
            .max_bytes
            .checked_sub(length)
            .ok_or_else(|| self.bytes.at().fault("XML byte limit exceeded"))?;
        Ok(())
    }
}

/// Recognize decimal or hexadecimal references to an ordinary space, including leading zeros.
fn numeric_space(reference: &[u8]) -> bool {
    let Some(value) = reference
        .strip_prefix(b"&#")
        .and_then(|v| v.strip_suffix(b";"))
    else {
        return false;
    };
    let (digits, space) = if let Some(hex) = value.strip_prefix(b"x") {
        (hex, b"20")
    } else {
        (value, b"32")
    };
    digits.trim_ascii_start() == digits
        && digits.ends_with(space)
        && digits[..digits.len() - 2].iter().all(|&b| b == b'0')
}

/// Literal tabs and line ends have already become spaces. XML 1.0 only
/// collapses U+0020 here, not tabs or newlines from numeric references.
fn collapse_spaces(buf: &mut Vec<u8>, start: usize) {
    let mut write = start;
    let mut pending = false;
    for read in start..buf.len() {
        let b = buf[read];
        if b == b' ' {
            pending = write > start;
        } else {
            if pending {
                buf[write] = b' ';
                write += 1;
                pending = false;
            }
            buf[write] = b;
            write += 1;
        }
    }
    buf.truncate(write);
}

/// Supply normalized lexical units to xml-rs through the standard read interface.
impl Read for Input {
    /// Copy the next available unit fragment, retaining the source diagnostic if a refill fails.
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        if self.cursor == self.buffer.len() {
            if let Err(fault) = self.fill() {
                self.failed = Some(fault);
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid XML input",
                ));
            }
        }
        let size = out.len().min(self.buffer.len() - self.cursor);
        out[..size].copy_from_slice(&self.buffer[self.cursor..self.cursor + size]);
        self.cursor += size;
        Ok(size)
    }
}
