//! Internal subsets only. No filename, URL or parameter entity is ever
//! forwarded to a resolver. Retain the original declaration as one event.

use super::source::{Bytes, Entity};
use super::{At, MAX_NAME, Result, valid_name, valid_qname};
use std::collections::HashMap;
use std::sync::Arc;
use xml::common::{is_name_char, is_xml10_char};

/// Normalization rules and missing-attribute defaults for one declared element name.
#[derive(Default, Clone)]
pub(super) struct Attributes {
    /// Maps attribute names to whether their declared type requires whitespace collapsing.
    pub(super) tokenized: HashMap<String, bool>,
    /// Ordered quoted attribute snippets available for missing attributes.
    pub(super) defaults: Vec<(String, Arc<[u8]>)>,
}

/// Per-element rules shared with the start-tag scanner.
pub(super) type Rules = HashMap<String, Arc<Attributes>>;

/// Read the document type and optional internal subset, returning the root name and original declaration.
pub(super) fn read(
    bytes: &mut Bytes,
    raw: Vec<u8>,
    at: At,
    rules: &mut Rules,
) -> Result<(String, String)> {
    let mut dtd = Dtd {
        bytes,
        raw,
        rules,
        parameters: HashMap::new(),
    };
    dtd.required_space()?;
    let name = dtd.name()?;
    dtd.ws()?;
    if dtd.bytes.peek()? == Some(b'[') {
        dtd.bump()?;
        dtd.subset()?;
        dtd.ws()?;
    }
    if dtd.bytes.peek()? != Some(b'>') {
        return Err(dtd
            .bytes
            .at()
            .fault("external XML subsets are disabled or malformed DOCTYPE"));
    }
    dtd.bump()?;
    let raw = String::from_utf8(dtd.raw).map_err(|_| at.fault("invalid UTF-8 DOCTYPE"))?;
    if !raw.chars().all(is_xml10_char) {
        return Err(at.fault("invalid character in XML DOCTYPE"));
    }
    Ok((name, raw))
}

/// Scans the internal subset while preserving the original markup and collecting local declarations.
struct Dtd<'a> {
    /// Input shared with the lexical adapter and its expansion budget.
    bytes: &'a mut Bytes,
    /// Attribute rules that apply to subsequent start tags.
    rules: &'a mut Rules,
    /// Parameter entity bindings scoped to this declaration.
    parameters: HashMap<String, Entity>,
    /// Original DOCTYPE bytes retained for the document type event.
    raw: Vec<u8>,
}

/// Parse declarations without resolving external resources or validating element content.
impl Dtd<'_> {
    /// Consume one byte and retain it in the declaration spelling.
    fn bump(&mut self) -> Result<u8> {
        let b = self.bytes.take()?;
        self.raw.push(b);
        Ok(b)
    }

    /// Consume an exact token or report a malformed declaration at the source location.
    fn expect(&mut self, token: &[u8]) -> Result<()> {
        for &b in token {
            let at = self.bytes.at();
            if self.bump()? != b {
                return Err(at.fault("invalid XML DOCTYPE syntax"));
            }
        }
        Ok(())
    }

    /// Consume optional XML whitespace within a declaration.
    fn ws(&mut self) -> Result<()> {
        while matches!(self.bytes.peek()?, Some(b' ' | b'\r' | b'\n' | b'\t')) {
            self.bump()?;
        }
        Ok(())
    }

    /// Require at least one whitespace separator between grammar tokens.
    fn required_space(&mut self) -> Result<()> {
        let start = self.raw.len();
        self.ws()?;
        if self.raw.len() == start {
            return Err(self.bytes.at().fault("expected whitespace in XML DOCTYPE"));
        }
        Ok(())
    }

    /// Read and validate a bounded XML name from the subset.
    fn name(&mut self) -> Result<String> {
        let start = self.raw.len();
        let at = self.bytes.at();
        while self.bytes.peek()?.is_some_and(|b| {
            !b.is_ascii() || b.is_ascii_alphanumeric() || matches!(b, b'_' | b':' | b'.' | b'-')
        }) {
            self.bump()?;
            if self.raw.len() - start > MAX_NAME {
                return Err(at.fault("XML name length limit exceeded"));
            }
        }
        let s = std::str::from_utf8(&self.raw[start..])
            .map_err(|_| at.fault("invalid UTF-8 in XML DOCTYPE"))?;
        if !valid_qname(s) {
            return Err(at.fault("invalid DOCTYPE name"));
        }
        Ok(s.into())
    }

    /// Scan declarations and parameter references up to the end of the current subset.
    fn subset(&mut self) -> Result<()> {
        let nested = self.bytes.level() != 0;
        loop {
            self.ws()?;
            if nested && self.bytes.peek()?.is_none() {
                return Ok(());
            }
            let at = self.bytes.at();
            match self.bump()? {
                b']' if !nested => return Ok(()),
                b'%' => {
                    self.parameter(at)?;
                    continue;
                }
                b'<' => {}
                _ => return Err(at.fault("invalid XML internal subset")),
            }
            match self.bump()? {
                b'?' => {
                    let target = self.name()?;
                    if target.eq_ignore_ascii_case("xml") || target.contains(':') {
                        return Err(at.fault("invalid XML processing instruction target"));
                    }
                    if self.bytes.peek()? != Some(b'?') {
                        self.required_space()?;
                    }
                    loop {
                        if self.bump()? == b'>' && self.raw.ends_with(b"?>") {
                            break;
                        }
                    }
                }
                b'!' if self.bytes.peek()? == Some(b'-') => {
                    self.expect(b"--")?;
                    let start = self.raw.len();
                    while !self.raw[start..].ends_with(b"--") {
                        self.bump()?;
                    }
                    self.expect(b">")?;
                }
                b'!' => {
                    let kind = self.name()?;
                    self.required_space()?;
                    match kind.as_str() {
                        "ENTITY" => self.entity()?,
                        "ELEMENT" => self.element()?,
                        "ATTLIST" => self.attlist()?,
                        "NOTATION" => self.notation()?,
                        _ => return Err(at.fault(format!("unsupported XML declaration {kind}"))),
                    }
                    self.ws()?;
                    self.expect(b">")?;
                }
                _ => return Err(at.fault("invalid declaration in XML DOCTYPE")),
            }
        }
    }

    // In the internal subset a PE may stand between complete declarations.
    // Its replacement cannot supply the closing ']' or finish an incomplete
    // declaration with bytes from its caller.
    /// Parse a complete internal parameter replacement while preserving its original reference in the event.
    fn parameter(&mut self, at: At) -> Result<()> {
        let name = self.name()?;
        self.expect(b";")?;
        let text = match self.parameters.get(&name) {
            Some(Entity::Internal(text)) => text.clone(),
            Some(Entity::External) => {
                return Err(at.fault("external XML parameter entities are disabled"));
            }
            None => return Err(at.fault(format!("undefined XML parameter entity %{name};"))),
        };
        let level = self.bytes.level();
        let end = self.raw.len();
        self.bytes.inject(text, 0, at)?;
        self.subset()?;
        self.bytes.resume(level, 0)?;
        // Preserve the original reference in the DOCTYPE event.
        self.raw.truncate(end);
        Ok(())
    }

    // A notation only identifies a format. Its identifier is lexical data,
    // never a request to open an external resource.
    /// Check a notation's name and identifier without opening any resource.
    fn notation(&mut self) -> Result<()> {
        if self.name()?.contains(':') {
            return Err(self.bytes.at().fault("invalid XML notation name"));
        }
        self.required_space()?;
        let public = match self.name()?.as_str() {
            "PUBLIC" => true,
            "SYSTEM" => false,
            _ => return Err(self.bytes.at().fault("invalid XML notation identifier")),
        };
        self.required_space()?;
        self.identifier(public)?;
        if public {
            let start = self.raw.len();
            self.ws()?;
            if self.raw.len() > start && matches!(self.bytes.peek()?, Some(b'\'' | b'"')) {
                self.identifier(false)?;
            }
        }
        Ok(())
    }

    /// Read a quoted identifier, applying public-identifier character rules when requested.
    fn identifier(&mut self, public: bool) -> Result<()> {
        let quote = self.bump()?;
        if !matches!(quote, b'\'' | b'"') {
            return Err(self.bytes.at().fault("expected quoted XML identifier"));
        }
        loop {
            let b = self.bump()?;
            if b == quote {
                return Ok(());
            }
            if public && !b.is_ascii_alphanumeric() && !b" \n\r-'()+,./:=?;!*#@$_%".contains(&b) {
                return Err(self.bytes.at().fault("invalid XML public identifier"));
            }
        }
    }

    /// Register a parameter or general entity, retaining the first binding of each name.
    fn entity(&mut self) -> Result<()> {
        let parameter = self.bytes.peek()? == Some(b'%');
        if parameter {
            self.bump()?;
            self.required_space()?;
        }
        let name = self.name()?;
        if name.contains(':') {
            return Err(self
                .bytes
                .at()
                .fault("XML entity names cannot contain a colon"));
        }
        self.required_space()?;
        let entity = if matches!(self.bytes.peek()?, Some(b'\'' | b'"')) {
            Entity::Internal(self.replacement()?)
        } else {
            self.external_id(parameter)?;
            Entity::External
        };
        if self.bytes.entities.len() + self.parameters.len() >= 4096 {
            return Err(self
                .bytes
                .at()
                .fault("XML entity declaration limit exceeded"));
        }
        // Parameter and general entities have separate name spaces. First
        // binding wins even when the original is an external declaration.
        let bindings = if parameter {
            &mut self.parameters
        } else {
            &mut self.bytes.entities
        };
        bindings.entry(name).or_insert(entity);
        Ok(())
    }

    /// Parse SYSTEM or PUBLIC syntax and optional notation data without resolving the identifier.
    fn external_id(&mut self, parameter: bool) -> Result<()> {
        let public = match self.name()?.as_str() {
            "PUBLIC" => true,
            "SYSTEM" => false,
            _ => return Err(self.bytes.at().fault("invalid XML entity declaration")),
        };
        self.required_space()?;
        if public {
            self.identifier(true)?;
            self.required_space()?;
        }
        self.identifier(false)?;
        let start = self.raw.len();
        self.ws()?;
        if !parameter && self.raw.len() > start && self.bytes.peek()? == Some(b'N') {
            self.expect(b"NDATA")?;
            self.required_space()?;
            if self.name()?.contains(':') {
                return Err(self.bytes.at().fault("invalid XML notation name"));
            }
        }
        Ok(())
    }

    /// Resolve character references in replacement text and defer general entity expansion until use.
    fn replacement(&mut self) -> Result<Arc<[u8]>> {
        let at = self.bytes.at();
        let quote = self.bump()?;
        let mut start = self.raw.len();
        let mut replacement = Vec::new();
        loop {
            match self.bump()? {
                b if b == quote => break,
                b'%' => {
                    return Err(at.fault("parameter reference inside internal subset declaration"));
                }
                b'&' => {
                    let index = self.raw.len();
                    while self.bump()? != b';' {
                        if self.raw.len() - index > MAX_NAME {
                            return Err(at.fault("entity name too long"));
                        }
                    }
                    let reference = std::str::from_utf8(&self.raw[index..self.raw.len() - 1])
                        .map_err(|_| at.fault("invalid UTF-8 entity reference"))?;
                    // Character references are resolved now. General entities
                    // in the replacement text are resolved only when used.
                    if let Some(c) = character_reference(reference) {
                        replacement.extend_from_slice(&self.raw[start..index - 1]);
                        replacement.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
                        start = self.raw.len();
                    } else if !valid_name(reference) || reference.contains(':') {
                        return Err(at.fault("invalid reference in XML entity"));
                    }
                }
                _ => {}
            }
        }
        replacement.extend_from_slice(&self.raw[start..self.raw.len() - 1]);
        Ok(Arc::from(replacement))
    }

    // A non-validating reader checks syntax without enforcing the declared content model.
    /// Check the syntax of an ELEMENT declaration without enforcing it against document content.
    fn element(&mut self) -> Result<()> {
        self.name()?;
        self.required_space()?;
        if self.bytes.peek()? == Some(b'(') {
            self.group(0)
        } else if matches!(self.name()?.as_str(), "EMPTY" | "ANY") {
            Ok(())
        } else {
            Err(self.bytes.at().fault("invalid ELEMENT declaration"))
        }
    }

    /// Parse a nested content group, enforcing nesting limits and consistent separators.
    fn group(&mut self, depth: u8) -> Result<()> {
        if depth >= 64 {
            return Err(self.bytes.at().fault("XML content model too deep"));
        }
        self.expect(b"(")?;
        self.ws()?;
        let mixed = depth == 0 && self.bytes.peek()? == Some(b'#');
        let mut separator = None;
        let mut first = true;
        loop {
            if mixed && first {
                self.expect(b"#PCDATA")?;
            } else if !mixed && self.bytes.peek()? == Some(b'(') {
                self.group(depth + 1)?;
            } else {
                self.name()?;
                if !mixed && matches!(self.bytes.peek()?, Some(b'?' | b'+' | b'*')) {
                    self.bump()?;
                }
            }
            self.ws()?;
            let b = self.bump()?;
            if b == b')' {
                break;
            }
            if !matches!(b, b',' | b'|')
                || mixed && b != b'|'
                || separator.is_some_and(|prev| prev != b)
            {
                return Err(self.bytes.at().fault("invalid XML content model"));
            }
            first = false;
            separator = Some(b);
            self.ws()?;
        }
        if mixed && !first {
            self.expect(b"*")?;
        } else if self.bytes.peek()? == Some(b'*')
            || !mixed && matches!(self.bytes.peek()?, Some(b'?' | b'+'))
        {
            self.bump()?;
        }
        Ok(())
    }

    /// Read a parenthesized set of attribute tokens or notation names.
    fn enumeration(&mut self, notation: bool) -> Result<()> {
        self.expect(b"(")?;
        loop {
            self.ws()?;
            let start = self.raw.len();
            while let Some(b) = self.bytes.peek()? {
                if b.is_ascii_whitespace() || matches!(b, b'|' | b')') {
                    break;
                }
                self.bump()?;
            }
            if start == self.raw.len()
                || !std::str::from_utf8(&self.raw[start..]).is_ok_and(|s| {
                    if notation {
                        valid_name(s) && !s.contains(':')
                    } else {
                        s.chars().all(is_name_char)
                    }
                })
            {
                return Err(self.bytes.at().fault("invalid XML attribute enumeration"));
            }
            self.ws()?;
            if self.bump()? == b')' {
                return Ok(());
            }
            if self.raw.last() != Some(&b'|') {
                return Err(self.bytes.at().fault("invalid XML attribute enumeration"));
            }
        }
    }

    /// Record ATTLIST normalization and default rules once per element and attribute pair.
    fn attlist(&mut self) -> Result<()> {
        let element = self.name()?;
        loop {
            if self.bytes.peek()? == Some(b'>') {
                return Ok(());
            }
            self.required_space()?;
            if self.bytes.peek()? == Some(b'>') {
                return Ok(());
            }
            let name = self.name()?;
            self.required_space()?;
            let tokenized = if self.bytes.peek()? == Some(b'(') {
                self.enumeration(false)?;
                true
            } else {
                match self.name()?.as_str() {
                    "CDATA" => false,
                    "NOTATION" => {
                        self.required_space()?;
                        self.enumeration(true)?;
                        true
                    }
                    "ID" | "IDREF" | "IDREFS" | "ENTITY" | "ENTITIES" | "NMTOKEN" | "NMTOKENS" => {
                        true
                    }
                    _ => return Err(self.bytes.at().fault("invalid XML attribute type")),
                }
            };
            self.required_space()?;
            let default = self.default_value()?;
            let attrs = Arc::make_mut(self.rules.entry(element.clone()).or_default());
            // XML 1.0 keeps the first declaration for each element/attribute pair.
            if attrs.tokenized.contains_key(&name) {
                continue;
            }
            if attrs.tokenized.len() >= super::MAX_ATTRIBUTES {
                return Err(self
                    .bytes
                    .at()
                    .fault("XML attribute declaration limit exceeded"));
            }
            attrs.tokenized.insert(name.clone(), tokenized);
            if let Some(quoted) = default {
                let mut snippet = format!(" {name}=").into_bytes();
                snippet.extend_from_slice(&quoted);
                attrs.defaults.push((name, Arc::from(snippet)));
            }
        }
    }

    /// Preserve a quoted default or return no value for implied and required attributes.
    fn default_value(&mut self) -> Result<Option<Vec<u8>>> {
        if self.bytes.peek()? == Some(b'#') {
            self.bump()?;
            match self.name()?.as_str() {
                "IMPLIED" | "REQUIRED" => return Ok(None),
                "FIXED" => self.required_space()?,
                _ => return Err(self.bytes.at().fault("invalid XML attribute default")),
            }
        }
        let start = self.raw.len();
        let quote = self.bump()?;
        if !matches!(quote, b'\'' | b'"') {
            return Err(self
                .bytes
                .at()
                .fault("expected quoted XML attribute default"));
        }
        loop {
            match self.bump()? {
                b if b == quote => return Ok(Some(self.raw[start..].to_vec())),
                b'<' => return Err(self.bytes.at().fault("invalid XML attribute default")),
                b'&' => {
                    let index = self.raw.len();
                    while self.bump()? != b';' {
                        if self.raw.len() - index > MAX_NAME {
                            return Err(self.bytes.at().fault("entity name too long"));
                        }
                    }
                    let name = std::str::from_utf8(&self.raw[index..self.raw.len() - 1])
                        .map_err(|_| self.bytes.at().fault("invalid UTF-8 entity reference"))?;
                    if !(character_reference(name).is_some()
                        || (valid_name(name) && !name.contains(':')))
                        || (!name.starts_with('#')
                            && !matches!(name, "amp" | "lt" | "gt" | "quot" | "apos")
                            && !matches!(self.bytes.entities.get(name), Some(Entity::Internal(_))))
                    {
                        return Err(self
                            .bytes
                            .at()
                            .fault("invalid reference in XML attribute default"));
                    }
                }
                _ => {}
            }
        }
    }
}

/// Convert decimal or hexadecimal character references only when the result is legal in XML 1.0.
fn character_reference(name: &str) -> Option<char> {
    let (digits, radix) = if let Some(hex) = name.strip_prefix("#x") {
        (hex, 16)
    } else {
        (name.strip_prefix('#')?, 10)
    };
    if digits.starts_with('+') {
        return None;
    }
    let c = char::from_u32(u32::from_str_radix(digits, radix).ok()?)?;
    is_xml10_char(c).then_some(c)
}
