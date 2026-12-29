use super::*;
use std::io;

/// Create an in-memory parser with fixed limits for event-level tests.
fn parser(input: &str) -> Parser {
    Parser::new(
        crate::input::open(input.to_owned(), 0, 1 << 20).unwrap(),
        128,
        100_000,
        1 << 20,
    )
}

/// Drain the parser into ordered event values, propagating the first error.
fn collect(mut parser: Parser) -> Result<Vec<Value>> {
    let mut result = Vec::new();
    while let Some(value) = parser.next()? {
        result.push(value);
    }
    assert!(parser.next()?.is_none());
    Ok(result)
}

/// Collect every event from a fixture expected to be well formed.
fn events(input: &str) -> Vec<Value> {
    collect(parser(input)).unwrap_or_else(|e| panic!("{input}\n{e:?}"))
}

/// Assert that a malformed fixture fails during event collection.
fn reject(input: &str) {
    let error = collect(parser(input)).expect_err(input);
    assert!(error.line > 0 && error.column > 0 && !error.message.is_empty());
}

/// Check declaration metadata, mixed node kinds and positions in one event sequence.
#[test]
fn prolog_mixed_content_and_coordinates() {
    let input = concat!(
        "\u{feff}<?xml version='1.0' encoding='gbK' standalone='no'?>\r\n",
        "<!--前--><?work foo?>\r",
        "<!DOCTYPE r [<!ENTITY w '好'>]>\n",
        "<r>中&w; &amp; &#x1f310;<![CDATA[<data>]]><x/>\r\n  end</r>\n"
    );
    let e = events(input);
    let kinds: Vec<_> = e.iter().map(|x| x["kind"].as_str().unwrap()).collect();
    assert_eq!(
        kinds,
        [
            "declaration",
            "text",
            "comment",
            "pi",
            "text",
            "doctype",
            "text",
            "start",
            "text",
            "cdata",
            "start",
            "end",
            "text",
            "end",
            "text"
        ]
    );
    assert_eq!(e[0]["encoding"], "gbK");
    assert_eq!(e[0]["version"], "1.0");
    assert_eq!(e[0]["standalone"], "no");
    assert_eq!(e[1]["value"], "\n");
    assert_eq!(e[2]["value"], "前");
    assert_eq!(e[3]["name"], "work");
    assert_eq!(e[3]["value"], "foo");
    assert_eq!(e[3]["column"], 9);
    assert_eq!(e[5]["line"], 3);
    assert_eq!(e[5]["column"], 1);
    assert_eq!(e[5]["name"], "r");
    assert_eq!(e[5]["value"], "<!DOCTYPE r [<!ENTITY w '好'>]>");
    assert_eq!(e[8]["value"], "中好 & 🌐");
    assert_eq!(e[8]["line"], 4);
    assert_eq!(e[8]["column"], 4);
    assert_eq!(e[9]["value"], "<data>");
    assert_eq!(e[12]["value"], "\n  end");
    assert_eq!(e[13]["line"], 5);
    assert_eq!(e[13]["column"], 6);
    assert_eq!(e[14]["value"], "\n");
}

/// Verify that implicit document boundaries do not create artificial XML events.
#[test]
fn implicit_document_has_no_declaration_or_synthetic_pi() {
    let e = events(" \t<?d?><?w data?><r> \n<!--a--><![CDATA[]]></r>\t");
    assert_eq!(e[0]["value"], " \t");
    assert_eq!(e[1]["kind"], "pi");
    assert_eq!(e[2]["name"], "w");
    assert_eq!(e[4]["value"], " \n");
    assert_eq!(e[6]["value"], "");
    assert_eq!(e.last().unwrap()["value"], "\t");
    let e = events("<?xml version='1.0'?><r/>");
    assert_eq!(e[0]["encoding"], "");
    assert_eq!(e[0]["standalone"], "");
    assert_eq!(events("<r/>").len(), 2);
}

/// Check declaration ordering, local namespace scope and prefix shadowing.
#[test]
fn namespace_declarations_are_local_ordered_and_shadowable() {
    let e = events(
        "<r id='v' xmlns='urn:r' xmlns:p='urn:1' p:x='a' xml:lang='zh'>\
        <p:q xmlns:p='urn:2' xmlns=''><a xmlns:p='urn:2'/></p:q><p:z/></r>",
    );
    assert_eq!(e[0]["namespaceUri"], "urn:r");
    let attrs = e[0]["attributes"].as_array().unwrap();
    assert_eq!(attrs.len(), 5);
    assert_eq!(attrs[0]["namespaceUri"], "");
    assert_eq!(attrs[1]["name"], "xmlns");
    assert_eq!(attrs[1]["namespaceUri"], NS_XMLNS_URI);
    assert_eq!(attrs[2]["prefix"], "xmlns");
    assert_eq!(attrs[2]["localName"], "p");
    assert_eq!(attrs[3]["name"], "p:x");
    assert_eq!(attrs[3]["namespaceUri"], "urn:1");
    assert_eq!(attrs[4]["namespaceUri"], NS_XML_URI);
    assert_eq!(e[1]["namespaceUri"], "urn:2");
    assert_eq!(e[1]["attributes"][1]["value"], "");
    assert_eq!(e[2]["namespaceUri"], "");
    assert_eq!(e[2]["attributes"][0]["value"], "urn:2");
    assert_eq!(e[5]["namespaceUri"], "urn:1");
    assert_eq!(e[5]["attributes"], json!([]));
}

/// Exercise entity replacement as markup and normalization within attribute values.
#[test]
fn internal_entities_markup_and_attribute_whitespace() {
    let input = concat!(
        "<!DOCTYPE r [<!--x > ]--><?test?>",
        "<!ELEMENT r (#PCDATA|n)*><!ATTLIST r x CDATA #IMPLIED>",
        "<!ENTITY a 'A &amp; &#65;'><!ENTITY b '&a;&quot;'>",
        "<!ENTITY c \"<n x='&b;'>ok</n>\">]>",
        "<r x=\"&b;\r\n\t&#9;&#10;&#13;\">&a;&c;!</r>"
    );
    let e = events(input);
    assert_eq!(e[0]["value"], input.split("<r ").next().unwrap());
    assert_eq!(e[1]["attributes"][0]["value"], "A & A\"  \t\n\r");
    assert_eq!(e[2]["value"], "A & A");
    assert_eq!(e[3]["name"], "n");
    assert_eq!(e[3]["attributes"][0]["value"], "A & A\"");
    assert_eq!(e[4]["value"], "ok");
    assert_eq!(e[6]["value"], "!");
}

/// Check rejection of malformed syntax, invalid bindings and conflicting expanded names.
#[test]
fn malformed_namespaces_and_xml_are_rejected() {
    for input in [
        "",
        " ",
        "no",
        " <r/>bad",
        "<a/><b/>",
        "<r><a></r>",
        "<r>",
        "<r></s>",
        "<r attr=hello/>",
        "<r a='1'a='2'/>",
        "<r a='1' a='2'/>",
        "<1/>",
        "<a:1 xmlns:a='u'/>",
        "<:r/>",
        "<r a:b:c='x'/>",
        "<q:r/>",
        "<r p:a='v'/>",
        "<r xmlns='a' xmlns='b'/>",
        "<r xmlns:p='a' xmlns:p='b'/>",
        "<r xmlns:p='urn:s' xmlns:q='urn:s' p:a='1' q:a='2'/>",
        "<r xmlns:p='http://www.w3.org/XML/1998/namespace'/>",
        "<r xmlns:p='http://www.w3.org/2000/xmlns/'/>",
        "<r xmlns:xml='bad'/>",
        "<r>bad]]></r>",
        "<r><!--a--b--></r>",
        "<r>&noSuch;</r>",
        "<r>&#0;</r>",
        "<r>&#xD800;</r>",
        "<r>\u{1}</r>",
        "<![CDATA[hi]]><r/>",
        "<r><?xml version='1.0'?></r>",
        "<?xml version='1.0' encoding='123'?><r/>",
        "<?xml version='2.0'?><r/>",
        "<r/><!DOCTYPE r>",
        "<!DOCTYPE r><!DOCTYPE r><r/>",
        "<!DOCTYPE><r/>",
        "<!DOCTYPE r [<!ENTITY e 'a'>><r/>",
        "<!DOCTYPE r [<!ENTITY e '<x>'>]><r>&e;</r>",
    ] {
        reject(input);
    }
}

/// Reject external resource requests and recursive or excessive entity expansions.
#[test]
fn external_resources_and_entity_abuse_are_rejected() {
    for input in [
        "<!DOCTYPE r SYSTEM 'file:///never-read'><r/>",
        "<!DOCTYPE r PUBLIC 'id' 'file:///never-read'><r/>",
        "<!DOCTYPE r [<!ENTITY e SYSTEM 'file:///never-read'>]><r>&e;</r>",
        "<!DOCTYPE r [<!ENTITY % p 'text'> %p;]><r/>",
        "<!DOCTYPE r [<!ENTITY e '&e;'>]><r>&e;</r>",
        "<!DOCTYPE r [<!ENTITY a '&b;'><!ENTITY b '&a;'>]><r x='&b;'/>",
        "<!DOCTYPE r [<!ENTITY a '<x/>'>]><r x='&a;'/>",
        "<!DOCTYPE r [<!ENTITY a '</r><r>'>]><r>&a;</r>",
    ] {
        reject(input);
    }
    let mut expansion = String::from("<!DOCTYPE r [<!ENTITY a0 '0123456789'>");
    for i in 1..10 {
        expansion.push_str(&format!(
            "<!ENTITY a{i} '{}'>",
            format!("&a{};", i - 1).repeat(10)
        ));
    }
    expansion.push_str("]><r>&a9;</r>");
    reject(&expansion);
}

/// Exercise the independent depth, node count and byte budgets.
#[test]
fn depth_node_and_byte_limits() {
    let bounded = |input: &'static str, depth, nodes, bytes| {
        collect(Parser::new(Box::new(input.as_bytes()), depth, nodes, bytes))
    };
    assert!(bounded("<r/>", 1, 1, 4).is_ok());
    assert!(bounded("<r/> ", 1, 2, 5).is_ok());
    assert!(bounded(" <r/> ", 1, 3, 6).is_ok());
    assert!(bounded("<r/>", 1, 1, 3).is_err());
    assert!(bounded("<r><x/></r>", 1, 10, 100).is_err());
    assert!(bounded("<r><x/></r>", 2, 2, 100).is_ok());
    assert!(bounded("<r>t</r>", 2, 1, 100).is_err());
}

/// Verify that earlier events remain readable before a later input failure.
#[test]
fn incremental_tiny_reads_do_not_require_eof() {
    /// Single-byte test source ending in a deliberate I/O failure.
    struct Chunk(&'static [u8]);
    /// Force the parser to handle UTF-8 and line endings split across reads.
    impl Read for Chunk {
        /// Return a single byte or fail after the last byte of the fixture.
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.0.is_empty() {
                return Err(io::Error::other("later read failed"));
            }
            self.0.read(&mut buf[..1])
        }
    }
    let mut p = Parser::new(Box::new(Chunk("<汉>\r\n<字/>".as_bytes())), 10, 10, 100);
    assert_eq!(p.next().unwrap().unwrap()["name"], "汉");
    assert_eq!(p.next().unwrap().unwrap()["value"], "\n");
    assert_eq!(p.next().unwrap().unwrap()["name"], "字");
    assert_eq!(p.next().unwrap().unwrap()["kind"], "end");
    assert_eq!(p.next().unwrap_err().line, 2);
    assert!(p.next().unwrap().is_none());
}

/// Check that defaults apply only to the correct element and participate in namespace processing.
#[test]
fn default_attributes_are_local_and_normalized_before_namespace_resolution() {
    let xml = concat!(
        "<!DOCTYPE r [<!ENTITY uri 'urn:t'><!ENTITY pair ' one   two '>",
        "<!ATTLIST r xmlns CDATA '&uri;' xmlns:p CDATA #FIXED 'urn:p' ",
        "data CDATA #IMPLIED p:tokens NMTOKENS '&pair;  three ' explicit CDATA #FIXED 'no'>",
        "<!ATTLIST r explicit CDATA 'ignored' tone (1|2) '1'>",
        "<!ATTLIST item val NMTOKENS #REQUIRED fixed CDATA #FIXED ' a  b '>",
        "]><r explicit='yes' data=' a\t b '><item val=' &#32; x&#x20; &#x020;y&#9;z   '/></r>"
    );
    let e = events(xml);
    assert_eq!(e[1]["namespaceUri"], "urn:t");
    let attrs = e[1]["attributes"].as_array().unwrap();
    assert_eq!(attrs.len(), 6);
    assert_eq!(attrs[0]["value"], "yes");
    assert_eq!(attrs[1]["value"], " a  b ");
    assert_eq!(attrs[2]["name"], "xmlns");
    assert_eq!(attrs[3]["name"], "xmlns:p");
    assert_eq!(attrs[4]["name"], "p:tokens");
    assert_eq!(attrs[4]["namespaceUri"], "urn:p");
    assert_eq!(attrs[4]["value"], "one two three");
    assert_eq!(attrs[5]["value"], "1");
    assert_eq!(e[2]["namespaceUri"], "urn:t");
    assert_eq!(e[2]["attributes"][0]["value"], "x y\tz");
    assert_eq!(e[2]["attributes"][1]["value"], " a  b ");
    reject(
        "<!DOCTYPE a [<!ATTLIST a xmlns:b NMTOKEN #IMPLIED>]><a xmlns:b=' u ' xmlns:p='u' b:id='1' p:id='2'/>",
    );
}

/// Check deferred reference resolution and prohibit markup crossing entity boundaries.
#[test]
fn declaration_reference_timing_and_entity_boundaries() {
    let e = events(
        "<!DOCTYPE r [<!ENTITY e '&#60;n/&#62;'><!ENTITY f '&#38;later;'><!ENTITY later 'ok'>]><r>&e;&f;</r>",
    );
    assert_eq!(e[2]["name"], "n");
    assert_eq!(e[4]["value"], "ok");
    for input in [
        "<!DOCTYPE r [<!ENTITY e '&#60;x>'>]><r>&e;</r>",
        "<!DOCTYPE r [<!ENTITY e '&#38;'>]><r a='&e;'/>",
        "<!DOCTYPE r [<!ENTITY e '&#38;'>]><r>&e;#97;</r>",
        "<!DOCTYPE r [<!ENTITY e '&#60;!--'>]><r>&e;--></r>",
        "<!DOCTYPE r [<!ATTLIST r a CDATA '&later;'><!ENTITY later 'x'>]><r/>",
        "<!DOCTYPE r [<!ENTITY e '&e;'><!ATTLIST r a CDATA #FIXED '&e;'>]><r/>",
        "<!DOCTYPE r [<!ATTLIST r a (foo,bar) #IMPLIED>]><r/>",
        "<!DOCTYPE r [<!ATTLIST r a CDATA '&undeclared;'>]><r/>",
    ] {
        reject(input);
    }
    let xml = "<!DOCTYPE r [<!ATTLIST r a CDATA 'long default value'>]><r/>";
    assert!(collect(Parser::new(Box::new(xml.as_bytes()), 8, 16, xml.len())).is_err());
}

/// Accept valid notation identifiers without accessing their targets.
#[test]
fn notations_are_declarations_only() {
    let xml = concat!(
        "<!DOCTYPE r [<!NOTATION a PUBLIC 'text' 'urn:unused'>",
        "<!NOTATION b SYSTEM 'file:///this-does-not-exist'>",
        "<!ATTLIST r kind NOTATION ( a | b ) ' b  '>]><r/>"
    );
    assert_eq!(events(xml)[1]["attributes"][0]["value"], "b");
    reject("<!DOCTYPE r [<!NOTATION n SYSTEM>]><r/>");
    reject("<!DOCTYPE r [<!NOTATION n PUBLIC 'a\tb'>]><r/>");
}

/// Check built-in xml namespace handling for both tags and attributes.
#[test]
fn xml_namespace_is_available_on_elements_and_attributes() {
    let e = events("<xml:r xml:lang='ja' xmlns='urn:a'><xml_x/><xml:x/></xml:r>");
    for index in [0, 3, 4, 5] {
        assert_eq!(e[index]["prefix"], "xml");
        assert_eq!(e[index]["namespaceUri"], NS_XML_URI);
    }
    assert_eq!(e[0]["name"], "xml:r");
    assert_eq!(e[3]["localName"], "x");
    assert_eq!(e[1]["namespaceUri"], "urn:a");
    for input in [
        "<?xml version='1.1'?><r>&#x1;</r>",
        "<r><? ?></r>",
        "<?x:y data?><r/>",
        "<xml:x></xml_x>",
        "<xml_x></xml:x>",
    ] {
        reject(input);
    }
}

/// Preserve later minor version labels while rejecting characters forbidden by XML 1.0.
#[test]
fn later_version_labels_keep_xml_10_character_rules() {
    for v in ["1.0", "1.1", "1.7", "1.123"] {
        let raw = format!("<?xml version='{v}'?>");
        let e = events(&format!("{raw}<r/>"));
        assert_eq!(e[0]["version"], v);
        assert_eq!(e[0]["value"], raw);
        reject(&format!("{raw}<r>&#x1;</r>"));
    }
    for v in ["2.0", "1.", "1.0x", "1. 0", "1.0.0"] {
        reject(&format!("<?xml version='{v}'?><r/>"));
    }
}

/// Reject parameter entities that splice together fragments of separate declarations.
#[test]
fn internal_parameter_entities_must_expand_to_complete_declarations() {
    let dtd = concat!(
        "<!DOCTYPE r [<!ENTITY % defs '<!ATTLIST r v CDATA \"&defs;\">'>",
        "<!ENTITY defs 'same name'><!ENTITY % group '&#37;defs;'>",
        "%group; <!ENTITY % empty ''>%empty; ]>"
    );
    let e = events(&format!("{dtd}<r>&defs;</r>"));
    assert_eq!(e[0]["value"], dtd);
    assert_eq!(e[1]["attributes"][0]["value"], "same name");
    assert_eq!(e[2]["value"], "same name");
    for subset in [
        "%unknown;",
        "<!ENTITY % p '&#37;p;'>%p;",
        "<!ENTITY % p '<!ELEMENT r EMPTY'>%p;>",
        "<!ENTITY % p ']>'>%p;",
        "<!ENTITY % p 'EMPTY'><!ELEMENT r %p;>",
        "<!ENTITY % p SYSTEM 'never'> <!ENTITY % alt '&#37;p;'>%alt;",
    ] {
        reject(&format!("<!DOCTYPE r [{subset}]><r/>"));
    }
}

/// Ensure identifiers remain inert and later declarations do not replace earlier bindings.
#[test]
fn identifiers_are_inert_and_first_binding_wins() {
    let dtd = concat!(
        "<!DOCTYPE r [<!ENTITY % p SYSTEM 'file:///ignored'>",
        "<!ENTITY p 'ok'><!ENTITY p SYSTEM 'file:///unread'>",
        "<!ENTITY e PUBLIC 'format' 'https://invalid.test/'>",
        "<!ENTITY e 'must not override external'>",
        "<!NOTATION n SYSTEM 'format'>",
        "<!ENTITY raw SYSTEM 'ignored' NDATA n>",
        "<!ATTLIST r a ENTITY 'raw'>]>"
    );
    let e = events(&format!("{dtd}<r>&p;</r>"));
    assert_eq!(e[1]["attributes"][0]["value"], "raw");
    assert_eq!(e[2]["value"], "ok");
    for body in ["<r>&e;</r>", "<r>&raw;</r>", "<r a='&e;'/>"] {
        reject(&format!("{dtd}{body}"));
    }
    for subset in [
        "<!ENTITY x PUBLIC 'id'>",
        "<!ENTITY % p SYSTEM 'id' NDATA n>",
        "<!ENTITY x SYSTEM 'id' NDATA>",
        "<!ENTITY x SYSTEM 'id'NDATA n>",
        "<!ENTITY % a SYSTEM 'id'>%a;",
        "<!ENTITY % a 'unused'><!ENTITY b '%a;'>",
        "<!ENTITY x SYSTEM 'id'><!ATTLIST r a CDATA '&x;'>",
    ] {
        reject(&format!("<!DOCTYPE r [{subset}]><r/>"));
    }
}
