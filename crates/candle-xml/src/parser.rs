//! Streaming events. xml-rs checks XML syntax and resolves namespaces. The
//! input adapter records lexical information that its event model omits.

/// Parses internal declarations and collects entity and attribute rules.
mod dtd;
/// Supplies normalized XML and tracks source details omitted by the event reader.
mod input;
/// Reads bounded byte streams and nested entity replacements.
mod source;
/// Checks event fidelity, namespace resolution, declaration handling and resource bounds.
#[cfg(test)]
mod tests;

use crate::Fault;
use input::{Input, Mark, Metadata};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::io::Read;
use xml::Encoding;
use xml::attribute::OwnedAttribute;
use xml::common::{is_name_char, is_name_start_char};
use xml::name::OwnedName;
use xml::namespace::{NS_XML_URI, NS_XMLNS_URI, Namespace};
use xml::reader::{EventReader, ParserConfig, XmlEvent};

/// Transferable byte stream consumed incrementally by the parser.
type Source = Box<dyn Read + Send>;
/// Parser operation that may fail with a source-positioned diagnostic.
type Result<T> = std::result::Result<T, Fault>;
/// Upper bound on attribute counts used by tag and DTD readers.
const MAX_ATTRIBUTES: usize = 4096;
/// Maximum permitted byte length for a name or reference.
const MAX_NAME: usize = 16 * 1024;

/// One-based position in the source XML before lexical adaptation.
#[derive(Clone, Copy)]
struct At {
    /// Line containing the start of the current token.
    line: usize,
    /// Character column on that line.
    column: usize,
}

/// Attach diagnostics to the beginning of a lexical unit.
impl At {
    /// Report a parser failure at this exact line and column.
    fn fault(self, message: impl Into<String>) -> Fault {
        Fault::new(message, self.line, self.column)
    }
}

/// Converts a bounded XML event stream into the flat records consumed by Candle.
pub(crate) struct Parser {
    /// Event reader over the position-preserving lexical adapter.
    reader: EventReader<Input>,
    /// Remaining node allowance, excluding matching end tags.
    remaining: usize,
    /// Byte budget for namespace URIs copied to elements and attributes.
    namespace_budget: usize,
    /// Whether end-of-input or a failure terminated this stream.
    finished: bool,
}

/// Configure XML parsing and expose at most one normalized event per call.
impl Parser {
    /// Create a reader with depth, node, input size and namespace expansion limits.
    pub(crate) fn new(
        source: Source,
        max_depth: usize,
        max_nodes: usize,
        max_bytes: usize,
    ) -> Self {
        // The outer reader has already decoded the original byte encoding.
        let config = ParserConfig::new()
            .ignore_comments(false)
            .whitespace_to_characters(true)
            .trim_whitespace(false)
            .cdata_to_characters(false)
            .coalesce_characters(false)
            .allow_multiple_root_elements(false)
            .override_encoding(Some(Encoding::Utf8))
            .ignore_invalid_encoding_declarations(true)
            .max_entity_expansion_depth(0)
            .max_entity_expansion_length(0)
            .max_attributes(MAX_ATTRIBUTES)
            .max_name_length(MAX_NAME)
            .max_attribute_length(max_bytes)
            .max_data_length(max_bytes);

        Self {
            reader: config.create_reader(Input::new(source, max_depth, max_bytes)),
            remaining: max_nodes,
            namespace_budget: max_bytes.saturating_mul(32).clamp(8 << 20, 256 << 20),
            finished: false,
        }
    }

    /// Yield the next event and permanently stop after exhaustion or a failure.
    pub(crate) fn next(&mut self) -> Result<Option<Value>> {
        if self.finished {
            return Ok(None);
        }
        let result = self.pull();
        self.finished = !matches!(result, Ok(Some(_)));
        result
    }

    /// Combine an event and its lexical mark, restoring source details and charging resource budgets.
    fn pull(&mut self) -> Result<Option<Value>> {
        loop {
            let event = match self.reader.next() {
                Ok(XmlEvent::EndDocument) => return Ok(None),
                Ok(event) => event,
                Err(err) => return Err(self.reader.source_mut().error(err.msg())),
            };
            let input = self.reader.source_mut();
            if matches!(event, XmlEvent::StartDocument { .. }) && !input.has_declaration() {
                // xml-rs always emits a synthetic StartDocument.
                continue;
            }
            let Mark { at, metadata } = input.take_mark()?;
            if !matches!(event, XmlEvent::EndElement { .. }) {
                self.remaining = self
                    .remaining
                    .checked_sub(1)
                    .ok_or_else(|| at.fault("XML node limit exceeded"))?;
            }
            let mut value = match event {
                XmlEvent::StartDocument {
                    version: _,
                    encoding,
                    standalone,
                } => {
                    let Metadata::Declaration { raw, version } = metadata else {
                        return Err(at.fault("unexpected XML declaration"));
                    };
                    let encoding = if raw.contains("encoding") {
                        let mut bytes = encoding.bytes();
                        if !bytes.next().is_some_and(|c| c.is_ascii_alphabetic())
                            || !bytes.all(|c| {
                                c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-')
                            })
                        {
                            return Err(at.fault("invalid XML encoding name"));
                        }
                        encoding
                    } else {
                        String::new()
                    };
                    let standalone = match standalone {
                        Some(true) => "yes",
                        Some(false) => "no",
                        None => "",
                    };
                    json!({"kind":"declaration","name":"xml","value":raw,
                        "version":version,"encoding":encoding,"standalone":standalone})
                }
                XmlEvent::ProcessingInstruction { name, data } => match metadata {
                    _ if name.is_empty() || name.contains(':') => {
                        return Err(at.fault("invalid XML processing instruction target"));
                    }
                    Metadata::Doctype { name, raw } => {
                        json!({"kind":"doctype","name":name,"value":raw})
                    }
                    Metadata::Space(raw) => json!({"kind":"text","value":raw}),
                    _ => json!({"kind":"pi","name":name,"value":data.unwrap_or_default()}),
                },
                XmlEvent::StartElement {
                    name,
                    attributes,
                    namespace,
                } => {
                    let Metadata::Tag {
                        declarations,
                        xml_prefix,
                    } = metadata
                    else {
                        return Err(at.fault("unexpected XML start tag"));
                    };
                    // A single long URI can be repeated at every element and
                    // attribute. Bound this separately from entity expansion.
                    let expanded = 2 * name.namespace.as_ref().map_or(0, String::len)
                        + attributes
                            .iter()
                            .filter_map(|a| a.name.namespace.as_ref())
                            .map(String::len)
                            .sum::<usize>();
                    self.namespace_budget = self
                        .namespace_budget
                        .checked_sub(expanded)
                        .ok_or_else(|| at.fault("XML namespace expansion limit exceeded"))?;
                    let mut node = element(name, xml_prefix);
                    node["kind"] = "start".into();
                    node["attributes"] = attributes_json(attributes, namespace, declarations, at)?;
                    node
                }
                XmlEvent::EndElement { name } => {
                    let Metadata::End { xml_prefix } = metadata else {
                        return Err(at.fault("unexpected XML end tag"));
                    };
                    let mut node = element(name, xml_prefix);
                    node["kind"] = "end".into();
                    node
                }
                XmlEvent::Characters(s) | XmlEvent::Whitespace(s) => content("text", s),
                XmlEvent::CData(s) => content("cdata", s),
                XmlEvent::Comment(s) => content("comment", s),
                XmlEvent::EndDocument => unreachable!(),
            };
            value["line"] = at.line.into();
            value["column"] = at.column.into();
            return Ok(Some(value));
        }
    }
}

/// Encode the kind and value of a text, CDATA or comment event.
fn content(kind: &str, text: String) -> Value {
    let mut node = json!({"kind":kind});
    node["value"] = text.into();
    node
}

/// Restore any built-in xml prefix hidden from the event reader before encoding the name.
fn element(mut name: OwnedName, xml_prefix: bool) -> Value {
    if xml_prefix {
        name.local_name.drain(..4);
        name.prefix = Some("xml".to_owned());
        name.namespace = Some(NS_XML_URI.to_owned());
    }
    qualified(&name)
}

/// Encode the original qualified name alongside its prefix, local name and namespace URI.
fn qualified(name: &OwnedName) -> Value {
    let prefix = name.prefix.as_deref().unwrap_or("");
    let qualified = if prefix.is_empty() {
        name.local_name.clone()
    } else {
        format!("{prefix}:{}", name.local_name)
    };
    json!({"name":qualified,"prefix":prefix,"localName":name.local_name,
        "namespaceUri":name.namespace.as_deref().unwrap_or("")})
}

/// Require a valid XML name start followed only by legal continuation characters.
fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(is_name_start_char) && chars.all(is_name_char)
}

/// Check both name components and reject additional namespace separators.
fn valid_qname(name: &str) -> bool {
    match name.split_once(':') {
        Some((prefix, local)) => valid_name(prefix) && !local.contains(':') && valid_name(local),
        None => valid_name(name),
    }
}

/// Merge namespace declarations into their original positions and reject duplicate expanded attributes.
fn attributes_json(
    attrs: Vec<OwnedAttribute>,
    namespaces: Namespace,
    declarations: Vec<(usize, String)>,
    at: At,
) -> Result<Value> {
    let mut seen = HashSet::with_capacity(attrs.len());
    let mut result = Vec::with_capacity(attrs.len() + declarations.len());
    let mut declarations = declarations.into_iter().peekable();
    let mut attrs = attrs.iter();
    while declarations.peek().is_some() || attrs.len() > 0 {
        if let Some((_, prefix)) = declarations.next_if(|(i, _)| *i == result.len()) {
            let uri = namespaces.get(&prefix).unwrap_or("");
            if uri == NS_XMLNS_URI || (uri == NS_XML_URI && prefix != "xml") {
                return Err(at.fault("reserved XML namespace URI"));
            }
            let (name, local, prefix) = if prefix.is_empty() {
                ("xmlns".to_owned(), "xmlns", "")
            } else {
                (format!("xmlns:{prefix}"), prefix.as_str(), "xmlns")
            };
            result.push(json!({"name":name,"localName":local,"prefix":prefix,
                "namespaceUri":NS_XMLNS_URI,"value":uri}));
        } else {
            let attr = attrs
                .next()
                .ok_or_else(|| at.fault("invalid namespace declaration"))?;
            if !seen.insert((&attr.name.namespace, &attr.name.local_name)) {
                return Err(at.fault(format!(
                    "duplicate expanded attribute {}",
                    attr.name.local_name
                )));
            }
            let mut value = qualified(&attr.name);
            value["value"] = attr.value.as_str().into();
            result.push(value);
        }
    }
    Ok(Value::Array(result))
}
