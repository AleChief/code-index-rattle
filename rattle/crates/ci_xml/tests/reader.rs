//! Ожидания сняты с `quick-xml` 0.41 (`Reader::from_str`, настройки по умолчанию).

use ci_xml::{Attribute, Event, Reader, XmlError, damage, local_name};

fn attribute(name: &str, value: &str) -> Attribute {
    Attribute {
        name: name.to_string(),
        value: value.to_string(),
    }
}

fn start(name: &str, attributes: Vec<Attribute>) -> Event {
    Event::Start {
        name: name.to_string(),
        attributes,
    }
}

fn end(name: &str) -> Event {
    Event::End {
        name: name.to_string(),
    }
}

fn text(value: &str) -> Event {
    Event::Text(value.to_string())
}

/// События до `Eof` или первой ошибки.
fn read(xml: &str) -> (Vec<Event>, Option<XmlError>) {
    let mut reader = Reader::new(xml);
    let mut events = Vec::new();
    loop {
        match reader.next() {
            Ok(Event::Eof) => return (events, None),
            Ok(event) => events.push(event),
            Err(error) => return (events, Some(error)),
        }
    }
}

fn failure(xml: &str) -> (String, usize) {
    let error = read(xml).1.expect("ожидалась ошибка");
    (error.message, error.offset)
}

#[test]
fn events_in_order() {
    let xml = "\u{FEFF}<?xml version=\"1.0\"?>\n<Form xmlns:v8=\"u\"><!-- > --><v8:Type a='1'/>Имя</Form >";
    let (events, error) = read(xml);
    assert_eq!(error, None);
    assert_eq!(
        events,
        vec![
            Event::Other,
            text("\n"),
            start("Form", vec![attribute("xmlns:v8", "u")]),
            Event::Other,
            Event::Empty {
                name: "v8:Type".to_string(),
                attributes: vec![attribute("a", "1")]
            },
            text("Имя"),
            end("Form"),
        ]
    );
}

#[test]
fn text_resolves_references_and_line_ends() {
    let (events, error) =
        read("<a>A&amp;B &#38;&#x410; &lt;&gt;&quot;&apos; &foo; &#0; &#X41;\r\nв\rг</a>");
    assert_eq!(error, None);
    assert_eq!(events[1], text("A&B &А <>\"' &foo; &#0; &#X41;\nв\nг"));
}

#[test]
fn cdata_is_raw() {
    let (events, error) = read("<a><![CDATA[x < &amp; ]] ]>\r\n]]></a>");
    assert_eq!(error, None);
    assert_eq!(events[1], Event::CData("x < &amp; ]] ]>\r\n".to_string()));
}

#[test]
fn attribute_values() {
    let (events, _) = read("<a x:t = \"1&amp;&#9;\r\n\t2\" b='\"&gt;' c=\"a > b\"/>");
    let attributes = vec![
        attribute("x:t", "1&\t  2"),
        attribute("b", "\">"),
        attribute("c", "a > b"),
    ];
    assert_eq!(
        events,
        vec![Event::Empty {
            name: "a".to_string(),
            attributes
        }]
    );
}

#[test]
fn broken_attributes_are_skipped() {
    let mut reader = Reader::new("<a n=\"1\" n=\"2\" w u=3 bad=\"&foo;\" z=\"9\">");
    let event = reader.next().unwrap();
    assert_eq!(
        event,
        start("a", vec![attribute("n", "1"), attribute("z", "9")])
    );
    assert_eq!(
        reader.attributes_unchecked(),
        vec![
            attribute("n", "1"),
            attribute("n", "2"),
            attribute("bad", ""),
            attribute("z", "9")
        ]
    );
    assert_eq!(
        reader.attributes_blank(),
        vec![
            attribute("n", "1"),
            attribute("bad", ""),
            attribute("z", "9")
        ]
    );
    assert_eq!(
        reader.attributes_raw(),
        vec![
            attribute("n", "1"),
            attribute("bad", "&foo;"),
            attribute("z", "9")
        ]
    );
}

#[test]
fn many_attributes_with_repeats() {
    let mut xml = String::from("<a");
    for i in 0..20_000 {
        xml.push_str(&format!(" k{}=\"{}\"", i % 10_000, i));
    }
    xml.push('>');
    let mut reader = Reader::new(&xml);
    match reader.next().unwrap() {
        Event::Start { attributes, .. } => {
            assert_eq!(attributes.len(), 10_000);
            assert_eq!(attributes[9_999], attribute("k9999", "9999"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn mismatched_and_unmatched_end_tags() {
    assert_eq!(
        failure("<a><b></a>"),
        (
            "ill-formed document: expected `</b>`, but `</a>` was found".to_string(),
            6
        )
    );
    assert_eq!(
        failure("<a></a>\n</b>"),
        (
            "ill-formed document: close tag `</b>` does not match any open tag".to_string(),
            8
        )
    );
}

#[test]
fn reading_goes_on_after_ill_formed_document() {
    let mut reader = Reader::new("<a>x & y<b></a>");
    assert_eq!(reader.next().unwrap(), start("a", vec![]));
    assert_eq!(reader.next().unwrap(), text("x "));
    let error = reader.next().unwrap_err();
    assert_eq!(
        error.message,
        "ill-formed document: entity or character reference not closed: `;` not found before end of input"
    );
    assert_eq!(error.offset, 5);
    assert_eq!(reader.offset(), 8);
    assert_eq!(reader.next().unwrap(), start("b", vec![]));
    assert!(reader.next().is_err());
    assert_eq!(reader.depth(), 1);
    assert_eq!(reader.next().unwrap(), Event::Eof);
}

#[test]
fn cut_files() {
    let cases = [
        (
            "<a>\n<b",
            "tag not closed: `>` not found before end of input",
            4,
        ),
        (
            "<a>\n<",
            "tag not closed: `>` not found before end of input",
            4,
        ),
        (
            "<a b=\"1>",
            "attribute value not closed: `\"` not found before end of input",
            0,
        ),
        (
            "<a b='1>",
            "attribute value not closed: `'` not found before end of input",
            0,
        ),
        (
            "<a><!-- x --",
            "comment not closed: `-->` not found before end of input",
            3,
        ),
        (
            "<!-->",
            "comment not closed: `-->` not found before end of input",
            0,
        ),
        (
            "<![CDATA[ ]]",
            "CDATA not closed: `]]>` not found before end of input",
            0,
        ),
        (
            "<!DOCTYPE a [ <!-- ]> ",
            "DOCTYPE not closed: `>` not found before end of input",
            0,
        ),
        (
            "<?xml version",
            "XML declaration not closed: `?>` not found before end of input",
            0,
        ),
        (
            "<?xml",
            "XML declaration not closed: `?>` not found before end of input",
            0,
        ),
        (
            "<?xmlx",
            "processing instruction not closed: `?>` not found before end of input",
            0,
        ),
        (
            "<?pi x>",
            "processing instruction not closed: `?>` not found before end of input",
            0,
        ),
        (
            "<?>",
            "processing instruction not closed: `?>` not found before end of input",
            0,
        ),
        ("<!x>", "unknown or missed symbol in markup", 0),
    ];
    for (xml, message, offset) in cases {
        let mut reader = Reader::new(xml);
        let error = loop {
            match reader.next() {
                Ok(Event::Eof) => panic!("нет ошибки: {xml}"),
                Ok(_) => {}
                Err(error) => break error,
            }
        };
        assert_eq!(error.message, format!("syntax error: {message}"), "{xml}");
        assert_eq!(error.offset, offset, "{xml}");
        assert_eq!(reader.next().unwrap(), Event::Eof, "{xml}");
    }
}

#[test]
fn open_tags_at_the_end_are_not_an_error() {
    let mut reader = Reader::new("<a><b>");
    reader.next().unwrap();
    reader.next().unwrap();
    assert_eq!(reader.next().unwrap(), Event::Eof);
    assert_eq!(reader.depth(), 2);
}

#[test]
fn doctype_with_subset() {
    let xml = "<!doctype a [<!ENTITY e \"]>\"><!-- ]> --><?p ]> ?><!ELEMENT b (c)>]><a/>";
    let (events, error) = read(xml);
    assert_eq!(error, None);
    assert_eq!(events.len(), 2);
    assert_eq!(events[0], Event::Other);
    assert_eq!(
        failure("<!DOCTYPE >"),
        ("ill-formed document: `<!DOCTYPE>` declaration does not contain a name of a document type".to_string(), 10)
    );
}

#[test]
fn read_to_end_gives_the_inside() {
    let mut reader = Reader::new("<r><a>1<a>2</a></a><b/></r>");
    reader.next().unwrap();
    reader.next().unwrap();
    let (from, to) = reader.read_to_end("a").unwrap();
    assert_eq!(&reader.source()[from..to], "1<a>2</a>");
    assert_eq!(
        reader.next().unwrap(),
        Event::Empty {
            name: "b".to_string(),
            attributes: vec![]
        }
    );
    let mut reader = Reader::new("<a>");
    reader.next().unwrap();
    assert_eq!(
        reader.read_to_end("a").unwrap_err().message,
        "ill-formed document: start tag not closed: `</a>` not found before end of input"
    );
}

#[test]
fn deep_nesting_needs_no_stack() {
    let depth = 200_000;
    let xml = format!("{}{}", "<a>".repeat(depth), "</a>".repeat(depth));
    let (events, error) = read(&xml);
    assert_eq!(error, None);
    assert_eq!(events.len(), depth * 2);
}

#[test]
fn local_names() {
    assert_eq!(local_name("v8:Type"), "Type");
    assert_eq!(local_name("Type"), "Type");
    assert_eq!(local_name(":"), "");
}

#[test]
fn damage_of_a_document() {
    let whole = "\u{feff}<?xml version=\"1.0\"?>\n<a>\n<b x=\"1\">т</b><c/></a>\n<!-- конец -->\n";
    assert_eq!(damage(whole), None);
    assert_eq!(damage("<a/>"), None);
    let last = whole.rfind("</a>").unwrap() + 3;
    for (end, _) in whole.char_indices().filter(|(end, _)| *end <= last) {
        assert!(damage(&whole[..end]).is_some(), "{end}");
    }
    let merged = whole.replace("<c/>", "\n<<<<<<< HEAD\n<c/>\n=======\n>>>>>>> other\n");
    assert!(damage(&merged).is_some());
    assert!(damage("").is_some() && damage("не XML").is_some());
}
