//! Шапки, оглавление, опись выгрузки, идентификаторы и чтение текста. Образцы —
//! из тестов `object_attributes.rs`, `configuration.rs`, `config_dump_info.rs`,
//! `object_uuid.rs` и `mod.rs` оригинала.

use ci_bsl_meta::common::metadata_reference;
use ci_bsl_meta::configuration;
use ci_bsl_meta::dump_info::{self, Row};
use ci_bsl_meta::files::decode_text;
use ci_bsl_meta::header::{self, Header, labels_json, object_belonging, predefined_names};
use ci_bsl_meta::uuids::{command_uuids, form_uuid, object_uuid};

fn parsed(xml: &str) -> Header {
    header::parse(xml).unwrap()
}

fn objects(xml: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for object in configuration::parse(xml).unwrap() {
        names.push(format!("{}.{}", object.meta_type, object.name));
    }
    names
}

fn row(name: Option<&str>, id: Option<&str>, version: Option<&str>) -> Row {
    let own = |value: Option<&str>| -> Option<String> {
        match value {
            Some(value) => Some(value.to_string()),
            None => None,
        }
    };
    Row {
        name: own(name),
        id: own(id),
        version: own(version),
    }
}

#[test]
fn header_stops_at_child_objects() {
    let header = parsed(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<MetaDataObject xmlns:v8="http://v8.1c.ru/8.1/data/core">
  <Catalog uuid="abc">
    <Properties>
      <Name>Контрагенты</Name>
      <Synonym>
        <v8:item><v8:lang>ru</v8:lang><v8:content>Контрагенты (партнёры)</v8:content></v8:item>
      </Synonym>
      <Comment/>
    </Properties>
    <ChildObjects>
      <Attribute><Properties><Name>Поле</Name>
        <Synonym><v8:item><v8:lang>ru</v8:lang><v8:content>НЕ ЭТОТ</v8:content></v8:item></Synonym>
      </Properties></Attribute>
    </ChildObjects>
  </Catalog>
</MetaDataObject>"#,
    );
    assert_eq!(header.meta_type, "Catalog");
    assert_eq!(header.name, "Контрагенты");
    assert_eq!(header.synonym.as_deref(), Some("Контрагенты (партнёры)"));
}

#[test]
fn entity_in_synonym() {
    let header = parsed(
        r#"<MetaDataObject xmlns:v8="v"><Catalog><Properties>
          <Name>Партнёры</Name><Synonym><v8:item><v8:lang>ru</v8:lang>
          <v8:content>Отдел &amp; Партнёры</v8:content></v8:item></Synonym>
        </Properties></Catalog></MetaDataObject>"#,
    );
    assert_eq!(header.synonym.as_deref(), Some("Отдел & Партнёры"));
}

#[test]
fn labels_of_all_languages() {
    let header = parsed(
        r#"<MetaDataObject xmlns:v8="v"><CommonModule><Properties>
            <Name>ПодключаемоеОборудованиеРМКПовтИсп</Name>
            <Synonym>
              <v8:item><v8:lang>en</v8:lang><v8:content>TM peripherals</v8:content></v8:item>
              <v8:item><v8:lang>ru</v8:lang><v8:content>Подключаемое оборудование РМК</v8:content></v8:item>
              <v8:item><v8:lang>kk</v8:lang><v8:content></v8:content></v8:item>
            </Synonym>
            <Comment/>
          </Properties><ChildObjects><Attribute><Properties><Name>А</Name>
            <Synonym><v8:item><v8:lang>de</v8:lang><v8:content>Attr</v8:content></v8:item></Synonym>
          </Properties></Attribute></ChildObjects></CommonModule></MetaDataObject>"#,
    );
    assert_eq!(header.meta_type, "CommonModule");
    assert_eq!(
        header.synonym.as_deref(),
        Some("Подключаемое оборудование РМК")
    );
    assert_eq!(
        labels_json(&header.labels).as_deref(),
        Some(r#"{"en":"TM peripherals","ru":"Подключаемое оборудование РМК"}"#)
    );
    let bare = parsed(
        r#"<MetaDataObject><Catalog><Properties><Name>Б</Name><Synonym/></Properties></Catalog></MetaDataObject>"#,
    );
    assert_eq!(bare.synonym, None);
    assert_eq!(labels_json(&bare.labels), None);
}

#[test]
fn russian_synonym_wins() {
    let header = parsed(
        r#"<MetaDataObject xmlns:v8="http://v8.1c.ru/8.1/data/core"><CommonModule><Properties><Name>ОбщийМодуль1</Name><Synonym><v8:item><v8:lang>en</v8:lang><v8:content>Common</v8:content></v8:item><v8:item><v8:lang>ru</v8:lang><v8:content>Общий модуль</v8:content></v8:item></Synonym></Properties></CommonModule></MetaDataObject>"#,
    );
    assert_eq!(header.synonym.as_deref(), Some("Общий модуль"));
    let header = parsed(
        r#"<MetaDataObject><Constant><Properties><Name>Конст1</Name></Properties></Constant></MetaDataObject>"#,
    );
    assert_eq!(header.meta_type, "Constant");
    assert_eq!(header.name, "Конст1");
    assert_eq!(header.synonym, None);
}

#[test]
fn belonging_is_read_from_the_object_only() {
    for (xml, expected) in [
        (
            r#"<MetaDataObject><Catalog><Properties><Name>Контрагенты</Name><ObjectBelonging>Adopted</ObjectBelonging></Properties></Catalog></MetaDataObject>"#,
            Some("Adopted"),
        ),
        (
            r#"<MetaDataObject><Catalog><Properties><Name>МойСпр</Name><ObjectBelonging>Native</ObjectBelonging></Properties></Catalog></MetaDataObject>"#,
            Some("Native"),
        ),
        (
            r#"<MetaDataObject><Catalog><Properties><Name>Базовый</Name></Properties></Catalog></MetaDataObject>"#,
            None,
        ),
        (
            r#"<MetaDataObject><Catalog><Properties><Name>X</Name></Properties><ChildObjects><Attribute><Properties><Name>Поле</Name><ObjectBelonging>Native</ObjectBelonging></Properties></Attribute></ChildObjects></Catalog></MetaDataObject>"#,
            None,
        ),
    ] {
        assert_eq!(object_belonging(xml).as_deref(), expected);
    }
}

#[test]
fn predefined_items() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PredefinedData xmlns="http://v8.1c.ru/8.3/xcf/predef"
                xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"
                xsi:type="CatalogPredefinedItems" version="2.20">
    <Item id="d05404a0">
        <Name>Новый</Name>
        <Code>000000001</Code>
        <Description>Новый</Description>
        <IsFolder>false</IsFolder>
    </Item>
    <Item id="abc123">
        <Name>Брак</Name>
        <Code>000000002</Code>
        <Description>Брак</Description>
        <IsFolder>false</IsFolder>
    </Item>
</PredefinedData>"#;
    assert_eq!(predefined_names(xml), ["Новый", "Брак"]);
}

#[test]
fn configuration_lists_known_types() {
    let sample = r#"<?xml version="1.0" encoding="UTF-8"?>
<MetaDataObject xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:v8="http://v8.1c.ru/8.3/data/core">
  <Configuration uuid="abc">
    <Properties>
      <Name>Конфигурация</Name>
    </Properties>
    <ChildObjects>
      <Subsystem>Продажи</Subsystem>
      <Catalog>Контрагенты</Catalog>
      <Catalog>Номенклатура</Catalog>
      <Document>РеализацияТоваровУслуг</Document>
      <CommonModule>ОбщегоНазначенияСервер</CommonModule>
      <UnknownTagShouldBeSkipped>foo</UnknownTagShouldBeSkipped>
    </ChildObjects>
  </Configuration>
</MetaDataObject>
"#;
    assert_eq!(
        objects(sample),
        [
            "Subsystem.Продажи",
            "Catalog.Контрагенты",
            "Catalog.Номенклатура",
            "Document.РеализацияТоваровУслуг",
            "CommonModule.ОбщегоНазначенияСервер",
        ]
    );
    let xml = r#"<MetaDataObject><Configuration><ChildObjects>
          <Catalog>Товары &amp; Услуги</Catalog>
        </ChildObjects></Configuration></MetaDataObject>"#;
    assert_eq!(objects(xml), ["Catalog.Товары & Услуги"]);
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<MetaDataObject>
  <Configuration>
    <ChildObjects>
      <DocumentNumerator>НумераторЗаказов</DocumentNumerator>
      <StyleItem>ЦветПросроченной</StyleItem>
      <Style>ОсновнойСтиль</Style>
    </ChildObjects>
  </Configuration>
</MetaDataObject>"#;
    assert_eq!(
        objects(xml),
        [
            "DocumentNumerator.НумераторЗаказов",
            "StyleItem.ЦветПросроченной",
            "Style.ОсновнойСтиль",
        ]
    );
}

#[test]
fn dump_info_rows() {
    let xml = r#"<ConfigDumpInfo>
  <ConfigVersions>
    <Metadata name="Catalog.X" id="a" configVersion="catver">
      <Metadata name="Catalog.X.Attribute.Y" id="a1"/>
    </Metadata>
    <Metadata name="CommonModule.M" id="b" configVersion="modobj"/>
    <Metadata name="CommonModule.M.Module" id="b.0" configVersion="modver"/>
  </ConfigVersions>
</ConfigDumpInfo>"#;
    assert_eq!(
        dump_info::parse(xml).unwrap(),
        [
            row(Some("Catalog.X"), Some("a"), Some("catver")),
            row(Some("Catalog.X.Attribute.Y"), Some("a1"), None),
            row(Some("CommonModule.M"), Some("b"), Some("modobj")),
            row(Some("CommonModule.M.Module"), Some("b.0"), Some("modver")),
        ]
    );
    let xml = r#"<ConfigDumpInfo>
            <Metadata name="X"/>
            <Metadata name="Y" id="some-id-without-cv"/>
            <Metadata name="Z" configVersion="cv-without-id"/>
            <Metadata name="OK" id="cccccccc-1234-5678-90ab-cdef00112233" configVersion="okver"/>
        </ConfigDumpInfo>"#;
    let rows = dump_info::parse(xml).unwrap();
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[2], row(Some("Z"), None, Some("cv-without-id")));
    let xml = r#"<ConfigDumpInfo><Metadata id="x" configVersion="v"/><Metadata name="OK" configVersion="okv"/></ConfigDumpInfo>"#;
    assert_eq!(dump_info::parse(xml).unwrap()[0].name, None);
    for empty in ["", "<ConfigDumpInfo><Other/></ConfigDumpInfo>"] {
        assert_eq!(dump_info::parse(empty).unwrap(), []);
    }
}

#[test]
fn truncated_dump_info_is_an_error() {
    let full = r#"<?xml version="1.0"?>
<ConfigDumpInfo configVersion="rootver">
  <Metadata name="Catalog.X" id="aaaaaaaa-1111-2222-3333-444444444444" configVersion="v1"/>
  <Metadata name="Catalog.Y" id="bbbbbbbb-1111-2222-3333-444444444444" configVersion="v1"/>
  <Metadata name="Document.Z" id="cccccccc-1111-2222-3333-444444444444" configVersion="v1"/>
</ConfigDumpInfo>"#;
    assert_eq!(dump_info::parse(full).unwrap().len(), 3);
    // Где бы файл ни оборвался, короткой описи не бывает. Обрыв между тегами оригинал не замечает.
    for end in 1..full.len() {
        assert!(dump_info::parse(&full[..end]).is_err(), "{end}");
    }
    let whole = format!("{full}\n<!-- конец -->\n");
    assert_eq!(dump_info::parse(whole.as_str()).unwrap().len(), 3);
    assert_eq!(dump_info::parse("<ConfigDumpInfo/>").unwrap(), []);
    assert!(dump_info::parse("</wrong>").is_err());
    assert!(dump_info::parse("<<<not really xml>").is_err());
}

#[test]
fn uuid_of_object() {
    for (xml, expected) in [
        (
            r#"<?xml version="1.0" encoding="UTF-8"?>
<MetaDataObject xmlns="http://v8.1c.ru/8.3/MDClasses">
  <Document uuid="12f1d8bf-4a3c-4d51-9e0a-1234567890ab">
    <Properties><Name>X</Name></Properties>
  </Document>
</MetaDataObject>"#,
            Some("12f1d8bf-4a3c-4d51-9e0a-1234567890ab"),
        ),
        (
            r#"<?xml version="1.0"?>
<MetaDataObject><Catalog uuid="aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee">
<Properties><Name>Контрагенты</Name></Properties></Catalog></MetaDataObject>"#,
            Some("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"),
        ),
        (
            r#"<MetaDataObject><Document><Properties/></Document></MetaDataObject>"#,
            None,
        ),
        ("", None),
        ("<not xml at all", None),
        ("<a><b><<<", None),
    ] {
        assert_eq!(object_uuid(xml).as_deref(), expected);
    }
}

#[test]
fn uuid_of_form_in_both_styles() {
    for (xml, expected) in [
        (
            r#"<?xml version="1.0"?>
<Form xmlns="http://v8.1c.ru/8.3/xcf/logform"
      uuid="b4d8a4b7-1111-2222-3333-444444444444"
      title="Форма документа">
  <Events><Event name="ПриОткрытии">ПриОткрытии</Event></Events>
</Form>"#,
            Some("b4d8a4b7-1111-2222-3333-444444444444"),
        ),
        (
            r#"<?xml version="1.0" encoding="UTF-8"?>
<MetaDataObject xmlns="http://v8.1c.ru/8.3/MDClasses">
  <Form uuid="11112222-3333-4444-5555-666677778888">
    <Properties><Name>ФормаДокумента</Name></Properties>
  </Form>
</MetaDataObject>"#,
            Some("11112222-3333-4444-5555-666677778888"),
        ),
        (
            r#"<Form xmlns="http://v8.1c.ru/8.3/xcf/logform"
              uuid="b4d8a4b7-1111-2222-3333-444444444444"><Events/></Form>"#,
            Some("b4d8a4b7-1111-2222-3333-444444444444"),
        ),
        (r#"<Form><Events/></Form>"#, None),
    ] {
        assert_eq!(form_uuid(xml).as_deref(), expected);
    }
}

#[test]
fn uuids_of_commands() {
    let all = command_uuids(
        r#"<MetaDataObject><Catalog><ChildObjects>
          <Command uuid="cmd-1"><Properties><Name>Печать</Name></Properties></Command>
          <Command uuid="cmd-2"><Properties>
            <Name>Провести</Name>
            <Parameter><Name>НеИмяКоманды</Name></Parameter>
          </Properties></Command>
        </ChildObjects></Catalog></MetaDataObject>"#,
    );
    assert_eq!(all.len(), 2);
    assert_eq!(all["Печать"], "cmd-1");
    assert_eq!(all["Провести"], "cmd-2");
    let all = command_uuids(
        r#"<MetaDataObject><Catalog><ChildObjects>
          <Command uuid="command-uuid"><Properties>
            <Name>Печать &amp; Продажа</Name>
          </Properties></Command>
        </ChildObjects></Catalog></MetaDataObject>"#,
    );
    assert_eq!(all["Печать & Продажа"], "command-uuid");
}

#[test]
fn text_is_decoded_by_bom() {
    let text = "<?xml version=\"1.0\"?><a>Товары ё</a>";
    let utf16 = |little: bool| -> Vec<u8> {
        let mut bytes: Vec<u8> = Vec::new();
        for unit in "\u{feff}".encode_utf16().chain(text.encode_utf16()) {
            let pair = if little {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            };
            bytes.extend_from_slice(&pair);
        }
        bytes
    };
    let mut with_bom = vec![0xEF, 0xBB, 0xBF];
    with_bom.extend_from_slice(text.as_bytes());
    for bytes in [
        text.as_bytes().to_vec(),
        with_bom,
        utf16(true),
        utf16(false),
    ] {
        assert_eq!(decode_text(&bytes).unwrap(), text);
    }
    // Оборванная пара байтов и чужая кодировка — ошибка, а не пустой текст.
    let mut cut = utf16(true);
    cut.pop();
    assert!(decode_text(&cut).is_err());
    assert!(decode_text(&[0xC0, 0x80]).is_err());
}

#[test]
fn reference_needs_a_known_type() {
    assert_eq!(
        metadata_reference(" Report.X.Template.Схема "),
        Some("Report.X.Template.Схема")
    );
    for value in [
        "",
        "true",
        "SpreadsheetDocument",
        "Unknown.X",
        "Report.",
        "Report.X..Y",
        "*Report.X",
        "Report.X Y",
    ] {
        assert_eq!(metadata_reference(value), None, "{value}");
    }
}
