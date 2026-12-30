//! Связи уровня конфигурации и права ролей. Разметка и ожидания — из тестов
//! `xml/metadata_refs.rs`, `xml/config_dump_info.rs` и `xml/edt_mdo.rs`.

use ci_bsl_parts::edt::{ConfigRef, parse_config_refs};
use ci_bsl_parts::refs::{
    parse_defined_type_targets, parse_dump_info_ids, parse_exchange_plan_content,
    parse_functional_option_content, parse_functional_option_location, parse_subsystem_content,
};
use ci_bsl_parts::roles::{Right, parse_role_access};
use ci_bsl_parts::templates::parse_header;
use ci_bsl_parts::types::{classify_type, edt_type_to_cfg, pretty_types};

#[test]
fn subsystem_content() {
    let xml = r#"<?xml version="1.0"?>
<MetaDataObject xmlns:xr="x" xmlns:xsi="y">
  <Subsystem uuid="s1">
    <Properties>
      <Name>CRM</Name>
      <Content>
        <xr:Item xsi:type="xr:MDObjectRef">Document.РассылкаКлиентам</xr:Item>
        <xr:Item xsi:type="xr:MDObjectRef">Catalog.Претензии</xr:Item>
      </Content>
    </Properties>
    <ChildObjects/>
  </Subsystem>
</MetaDataObject>"#;
    assert_eq!(
        parse_subsystem_content(xml).unwrap(),
        ["Document.РассылкаКлиентам", "Catalog.Претензии"]
    );
    let xml = r#"<MetaDataObject xmlns:xr="x"><Subsystem><Properties><Content>
          <xr:Item>Document.Счёт &lt; Оплата</xr:Item>
        </Content></Properties></Subsystem></MetaDataObject>"#;
    assert_eq!(
        parse_subsystem_content(xml).unwrap(),
        ["Document.Счёт < Оплата"]
    );
    let xml = r#"<MetaDataObject><Subsystem><Properties><Name>X</Name>
          <Content/></Properties><ChildObjects/></Subsystem></MetaDataObject>"#;
    assert!(parse_subsystem_content(xml).unwrap().is_empty());
}

#[test]
fn functional_option_content() {
    let xml = r#"<?xml version="1.0"?>
<MetaDataObject xmlns:xr="http://v8.1c.ru/8.3/xcf/readable">
  <FunctionalOption><Properties><Name>ИспользоватьЛимиты</Name>
    <Location>Constant.ИспользоватьЛимиты</Location>
    <Content>
      <xr:Object>Document.ЛимитыРасходаДенежныхСредств</xr:Object>
      <xr:Object>AccumulationRegister.ЛимитыРасходаДенежныхСредств</xr:Object>
      <xr:Object>Document.ЗаявкаНаРасходованиеДенежныхСредств.Attribute.СверхЛимита</xr:Object>
    </Content>
  </Properties></FunctionalOption>
</MetaDataObject>"#;
    assert_eq!(
        parse_functional_option_content(xml).unwrap(),
        [
            "Document.ЛимитыРасходаДенежныхСредств",
            "AccumulationRegister.ЛимитыРасходаДенежныхСредств",
            "Document.ЗаявкаНаРасходованиеДенежныхСредств.Attribute.СверхЛимита",
        ]
    );
    let empty = r#"<MetaDataObject><FunctionalOption><Properties><Name>ФО</Name>
          <Location>Constant.ФО</Location><Content/></Properties></FunctionalOption></MetaDataObject>"#;
    assert!(parse_functional_option_content(empty).unwrap().is_empty());
}

#[test]
fn exchange_plan_content() {
    let xml = r#"<?xml version="1.0"?>
<ExchangePlanContent xmlns="z">
  <Item><Metadata>Catalog.ВариантыОтчетов</Metadata><AutoRecord>Deny</AutoRecord></Item>
  <Item><Metadata>Catalog.Партнеры</Metadata><AutoRecord>Allow</AutoRecord></Item>
</ExchangePlanContent>"#;
    assert_eq!(
        parse_exchange_plan_content(xml).unwrap(),
        ["Catalog.ВариантыОтчетов", "Catalog.Партнеры"]
    );
}

fn target(name: &str) -> (String, bool) {
    (name.to_string(), false)
}

#[test]
fn defined_type_targets() {
    let xml = r#"<?xml version="1.0"?>
<MetaDataObject xmlns:v8="c">
  <DefinedType uuid="d1">
    <InternalInfo>
      <xr:GeneratedType name="DefinedType.X" category="DefinedType">
        <xr:TypeId>abc</xr:TypeId>
      </xr:GeneratedType>
    </InternalInfo>
    <Properties>
      <Name>X</Name>
      <Type>
        <v8:Type>cfg:CatalogRef.Пользователи</v8:Type>
        <v8:Type>cfg:CatalogRef.Пользователи</v8:Type>
        <v8:Type>cfg:EnumRef.ВидыДат</v8:Type>
        <v8:Type>xs:string</v8:Type>
      </Type>
    </Properties>
  </DefinedType>
</MetaDataObject>"#;
    // Повтор убран, примитив отброшен, `GeneratedType` — не тип.
    assert_eq!(
        parse_defined_type_targets(xml).unwrap(),
        [target("Catalog.Пользователи"), target("Enum.ВидыДат")]
    );
}

#[test]
fn functional_option_location() {
    let xml = r#"<MetaDataObject><FunctionalOption><Properties>
          <Name>ВариантыВерсионированияОбъектов</Name>
          <Location>InformationRegister.НастройкиВерсионированияОбъектов.Resource.Вариант</Location>
          <Content/></Properties></FunctionalOption></MetaDataObject>"#;
    let (object, raw) = parse_functional_option_location(xml).unwrap().unwrap();
    assert_eq!(
        object,
        "InformationRegister.НастройкиВерсионированияОбъектов"
    );
    assert!(raw.ends_with("Resource.Вариант"));
    let xml = r#"<MetaDataObject><FunctionalOption><Properties>
          <Location>Constant.ИспользоватьСкладскойУчет</Location>
          </Properties></FunctionalOption></MetaDataObject>"#;
    let (object, _) = parse_functional_option_location(xml).unwrap().unwrap();
    assert_eq!(object, "Constant.ИспользоватьСкладскойУчет");
    let xml = r#"<MetaDataObject><FunctionalOption><Properties>
          <Location/></Properties></FunctionalOption></MetaDataObject>"#;
    assert!(parse_functional_option_location(xml).unwrap().is_none());
}

fn right(object: &str, name: &str, granted: bool) -> Right {
    Right {
        object_name: object.to_string(),
        right_name: name.to_string(),
        granted,
        restricted: false,
    }
}

#[test]
fn role_rights() {
    let xml = r#"<?xml version="1.0"?>
<Rights xmlns="r">
  <setForNewObjects>false</setForNewObjects>
  <object>
    <name>Document.РеализацияТоваровУслуг</name>
    <right><name>Read</name><value>true</value></right>
    <right><name>Insert</name><value>false</value></right>
    <right><name>Posting</name><value>true</value></right>
  </object>
  <object>
    <name>Catalog.Контрагенты</name>
    <right><name>Read</name><value>true</value></right>
  </object>
</Rights>"#;
    let access = parse_role_access(xml);
    assert_eq!(access.incomplete, None);
    assert_eq!(
        access.rights,
        [
            right("Document.РеализацияТоваровУслуг", "Read", true),
            right("Document.РеализацияТоваровУслуг", "Insert", false),
            right("Document.РеализацияТоваровУслуг", "Posting", true),
            right("Catalog.Контрагенты", "Read", true),
        ]
    );
}

#[test]
fn dump_info_ids() {
    let xml = r#"<ConfigDumpInfo>
            <Metadata name="Catalog.Контрагенты" id="aaaaaaaa-1111-2222-3333-444444444444" configVersion="v1"/>
            <Metadata name="Catalog.Контрагенты.Form.ФормаЭлемента" id="bbbbbbbb-1111-2222-3333-444444444444" configVersion="v1"/>
            <Metadata name="Catalog.Контрагенты.ObjectModule" id="aaaaaaaa-1111-2222-3333-444444444444.ObjectModule" configVersion="v1"/>
        </ConfigDumpInfo>"#;
    let ids = parse_dump_info_ids(xml).unwrap();
    // Записи модулей — не объекты.
    assert_eq!(ids.len(), 2);
    assert_eq!(ids[0].0, "aaaaaaaa-1111-2222-3333-444444444444");
    assert_eq!(ids[0].1, "Catalog.Контрагенты");
    assert!(parse_dump_info_ids("<ConfigDumpInfo><Metadata").is_err());
}

fn triples(refs: &[ConfigRef]) -> Vec<(&str, &str, &str)> {
    refs.iter()
        .map(|row| (row.kind, row.to_object.as_str(), row.from_path.as_str()))
        .collect()
}

#[test]
fn edt_config_refs() {
    let subsystem = r#"<?xml version="1.0" encoding="UTF-8"?>
<mdclass:Subsystem xmlns:mdclass="http://g5.1c.ru/v8/dt/metadata/mdclass" uuid="s">
  <name>Продажи</name>
  <content>Catalog.Контрагенты</content>
  <content>Document.ЗаказКлиента</content>
</mdclass:Subsystem>"#;
    assert_eq!(
        triples(&parse_config_refs("Subsystem", subsystem)),
        [
            ("subsystem_content", "Catalog.Контрагенты", ""),
            ("subsystem_content", "Document.ЗаказКлиента", ""),
        ]
    );
    let plan = r#"<?xml version="1.0" encoding="UTF-8"?>
<mdclass:ExchangePlan xmlns:mdclass="http://g5.1c.ru/v8/dt/metadata/mdclass" uuid="e">
  <name>Обмен</name>
  <content>
    <mdObject>Constant.ВестиУчет</mdObject>
    <autoRecord>Allow</autoRecord>
  </content>
</mdclass:ExchangePlan>"#;
    assert_eq!(
        triples(&parse_config_refs("ExchangePlan", plan)),
        [("exchange_plan_content", "Constant.ВестиУчет", "")]
    );
    let defined = r#"<?xml version="1.0" encoding="UTF-8"?>
<mdclass:DefinedType xmlns:mdclass="http://g5.1c.ru/v8/dt/metadata/mdclass" uuid="d">
  <name>Партнер</name>
  <type>
    <types>CatalogRef.Контрагенты</types>
    <types>DocumentRef.ЗаказКлиента</types>
    <types>String</types>
  </type>
</mdclass:DefinedType>"#;
    let refs = parse_config_refs("DefinedType", defined);
    assert_eq!(
        triples(&refs),
        [
            ("defined_type_content", "Catalog.Контрагенты", ""),
            ("defined_type_content", "Document.ЗаказКлиента", ""),
        ]
    );
    assert!(refs.iter().all(|row| row.is_composite));
    let option = r#"<?xml version="1.0" encoding="UTF-8"?>
<mdclass:FunctionalOption xmlns:mdclass="http://g5.1c.ru/v8/dt/metadata/mdclass" uuid="f">
  <name>ВестиУчетПоСкладам</name>
  <location>InformationRegister.Настройки.Resource.Значение</location>
  <content>Document.ЗаказКлиента.Attribute.Склад</content>
</mdclass:FunctionalOption>"#;
    assert_eq!(
        triples(&parse_config_refs("FunctionalOption", option)),
        [
            (
                "functional_option_location",
                "InformationRegister.Настройки",
                "InformationRegister.Настройки.Resource.Значение"
            ),
            (
                "functional_option_content",
                "Document.ЗаказКлиента.Attribute.Склад",
                ""
            ),
        ]
    );
    assert!(parse_config_refs("Catalog", subsystem).is_empty());
}

#[test]
fn type_names() {
    for (text, want) in [
        ("String", "xs:string"),
        ("Number", "xs:decimal"),
        ("CatalogRef.Товары", "cfg:CatalogRef.Товары"),
        ("DefinedType.Сумма", "cfg:DefinedType.Сумма"),
        ("AnyRef", "cfg:AnyRef"),
    ] {
        assert_eq!(edt_type_to_cfg(text), want);
    }
    let universal = |name: &str| Some((name.to_string(), true));
    assert_eq!(classify_type("cfg:AnyRef"), universal("*AnyRef"));
    assert_eq!(classify_type("cfg:CatalogRef"), universal("*CatalogRef"));
    assert_eq!(
        classify_type("cfg:DefinedType.Сумма"),
        universal("*DefinedType.Сумма")
    );
    assert_eq!(
        classify_type("cfg:DocumentRef.Заказ"),
        Some(target("Document.Заказ"))
    );
    assert_eq!(classify_type("cfg:BusinessProcessRoutePoint.Задание"), None);
    assert_eq!(
        classify_type("cfg:BusinessProcessRoutePointRef.Задание"),
        Some(target("BusinessProcess.Задание"))
    );
    assert_eq!(classify_type("xs:string"), None);
    let types = [
        "xs:decimal".to_string(),
        "cfg:CatalogRef.Склады".to_string(),
    ];
    assert_eq!(pretty_types(&types), "Число | СправочникСсылка.Склады");
}

/// Ожидания сняты с `bsl-indexer index`: у первого файла не закрыт `<lang>`.
#[test]
fn header_of_a_template() {
    let header = |lang: &str| {
        format!(
            "<MetaDataObject xmlns:v8=\"v\"><Template><Properties><Name>Макет</Name><Synonym>\
             <v8:item><v8:lang>{lang}<v8:content>Подпись</v8:content></v8:item></Synonym>\
             </Properties></Template></MetaDataObject>"
        )
    };
    let want = |synonym: Option<&str>| {
        let synonym = synonym.map(|text: &str| text.to_string());
        Some(("Template".to_string(), "Макет".to_string(), synonym))
    };
    assert_eq!(parse_header(&header("ru ")), want(None));
    assert_eq!(parse_header(&header("ru</v8:lang>")), want(Some("Подпись")));
    assert_eq!(
        parse_header("<MetaDataObject><Template/></MetaDataObject>"),
        None
    );
}
