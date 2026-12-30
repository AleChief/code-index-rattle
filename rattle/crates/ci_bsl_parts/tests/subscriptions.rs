//! Подписки на события. Разметка и ожидания — из тестов
//! `xml/event_subscriptions.rs` и `xml/edt_mdo.rs`.

use ci_bsl_parts::edt;
use ci_bsl_parts::events::event_to_russian;
use ci_bsl_parts::subscriptions::{Subscription, parse_source_types, parse_subscription_xml};

const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<MetaDataObject xmlns:v8="http://v8.1c.ru/8.3/data/core">
  <EventSubscription uuid="abc">
    <Properties>
      <Name>ОбновлениеСрезаПриЗаписи</Name>
      <Source>
        <Type>
          <v8:Type>cfg:DocumentRef.РеализацияТоваровУслуг</v8:Type>
          <v8:Type>cfg:DocumentRef.ПоступлениеТоваровУслуг</v8:Type>
        </Type>
      </Source>
      <Event>ПриЗаписи</Event>
      <Handler>ОбновлениеСреза.ПриЗаписиДокумента</Handler>
    </Properties>
  </EventSubscription>
</MetaDataObject>
"#;

fn parse(xml: &str) -> Subscription {
    match parse_subscription_xml(xml) {
        Ok(Some(found)) => found,
        other => panic!("{other:?}"),
    }
}

#[test]
fn full_subscription() {
    let found = parse(SAMPLE);
    assert_eq!(found.name, "ОбновлениеСрезаПриЗаписи");
    assert_eq!(found.event, "ПриЗаписи");
    assert_eq!(found.handler_module, "ОбновлениеСреза");
    assert_eq!(found.handler_proc, "ПриЗаписиДокумента");
    assert_eq!(
        found.sources,
        [
            "cfg:DocumentRef.ПоступлениеТоваровУслуг",
            "cfg:DocumentRef.РеализацияТоваровУслуг"
        ]
    );
    assert!(!found.adopted);
}

#[test]
fn sets_and_unknown_elements() {
    let found = parse(
        r#"<MetaDataObject xmlns:v8="urn:v8"><EventSubscription><Properties>
          <Name>Подписка</Name><Source>
            <v8:Type>cfg:DocumentManager.Заказ</v8:Type>
            <v8:TypeSet>cfg:DocumentObject</v8:TypeSet>
            <v8:TypeSet>cfg:DefinedType.Набор</v8:TypeSet>
            <v8:FutureSource>cfg:DocumentObject.Заказ</v8:FutureSource>
          </Source><Event>BeforeWrite</Event><Handler>Модуль.Обработчик</Handler>
        </Properties></EventSubscription></MetaDataObject>"#,
    );
    assert_eq!(found.sources, ["cfg:DocumentManager.Заказ"]);
    assert_eq!(
        found.type_sets,
        ["cfg:DefinedType.Набор", "cfg:DocumentObject"]
    );
    assert_eq!(found.warnings, ["unknown source element: v8:FutureSource"]);
}

#[test]
fn defined_type_keeps_entities_and_cdata() {
    let xml = r#"<MetaDataObject xmlns:v8="urn:v8"><DefinedType><Properties>
          <Type><v8:Type>cfg:DocumentObject.А&amp;Б</v8:Type>
          <v8:TypeSet><![CDATA[cfg:CatalogObject]]></v8:TypeSet></Type>
        </Properties></DefinedType></MetaDataObject>"#;
    let types = parse_source_types(xml, "Type").unwrap();
    assert_eq!(types.sources, ["cfg:DocumentObject.А&Б"]);
    assert_eq!(types.type_sets, ["cfg:CatalogObject"]);
    assert!(types.warnings.is_empty());
}

#[test]
fn entity_does_not_split_the_name() {
    let found = parse(
        r#"<MetaDataObject><EventSubscription><Properties>
          <Name>Обновление &amp; Среза</Name><Event>OnWrite</Event>
          <Handler>Модуль.Обработчик</Handler>
        </Properties></EventSubscription></MetaDataObject>"#,
    );
    assert_eq!(found.name, "Обновление & Среза");
}

#[test]
fn adopted_subscription_may_lack_event_and_handler() {
    let xml = r#"<MetaDataObject xmlns:v8="urn:v8"><EventSubscription uuid="1"><InternalInfo/><Properties>
          <ObjectBelonging>Adopted</ObjectBelonging>
          <Name>ПриЗаписиДокумента</Name><Comment/>
          <ExtendedConfigurationObject>2</ExtendedConfigurationObject>
          <Source><v8:Type>cfg:DocumentObject.Расш1Документ</v8:Type></Source>
        </Properties></EventSubscription></MetaDataObject>"#;
    let found = parse(xml);
    assert!(found.adopted);
    assert_eq!(found.name, "ПриЗаписиДокумента");
    assert_eq!(found.sources, ["cfg:DocumentObject.Расш1Документ"]);
    assert_eq!(
        (found.event.as_str(), found.handler_module.as_str()),
        ("", "")
    );
    assert_eq!(found.handler_proc, "");
    let own = xml.replace("Adopted", "Native");
    assert_eq!(parse_subscription_xml(&own), Ok(None));
}

#[test]
fn not_a_subscription() {
    let xml = r#"<?xml version="1.0"?><MetaDataObject></MetaDataObject>"#;
    assert_eq!(parse_subscription_xml(xml), Ok(None));
}

#[test]
fn handler_without_module() {
    let found = parse(
        r#"<?xml version="1.0"?>
<MetaDataObject>
  <EventSubscription>
    <Properties>
      <Name>X</Name>
      <Event>E</Event>
      <Handler>BareName</Handler>
    </Properties>
  </EventSubscription>
</MetaDataObject>
"#,
    );
    assert_eq!(found.handler_module, "");
    assert_eq!(found.handler_proc, "BareName");
}

#[test]
fn events_are_translated() {
    let found = parse(
        r#"<?xml version="1.0"?>
<MetaDataObject>
  <EventSubscription>
    <Properties>
      <Name>Sub</Name>
      <Event>OnWrite</Event>
      <Handler>Mod.Proc</Handler>
    </Properties>
  </EventSubscription>
</MetaDataObject>
"#,
    );
    assert_eq!(found.event, "ПриЗаписи");
    for (event, want) in [
        ("BeforeWrite", "ПередЗаписью"),
        ("Posting", "ОбработкаПроведения"),
        ("UndoPosting", "ОбработкаУдаленияПроведения"),
        ("OnSetNewCode", "ПриУстановкеНовогоКода"),
        ("ПриЗаписи", "ПриЗаписи"),
        ("СовсемДругоеСобытие", "СовсемДругоеСобытие"),
        // Регистр важен: выгрузка пишет имена одинаково.
        ("onwrite", "onwrite"),
        ("FormGetProcessing", "ОбработкаПолученияФормы"),
        (
            "PresentationGetProcessing",
            "ОбработкаПолученияПредставления",
        ),
        (
            "PresentationFieldsGetProcessing",
            "ОбработкаПолученияПолейПредставления",
        ),
        ("OnSendDataToMaster", "ПриОтправкеДанныхГлавному"),
        ("OnSendNodeDataToSlave", "ПриОтправкеДанныхУзлаПодчиненному"),
        ("OnReceiveDataFromSlave", "ПриПолученииДанныхОтПодчиненного"),
    ] {
        assert_eq!(event_to_russian(event), want);
    }
}

#[test]
fn edt_subscription() {
    let found = edt::parse_subscription(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<mdclass:EventSubscription xmlns:mdclass="http://g5.1c.ru/v8/dt/metadata/mdclass" uuid="x">
  <name>ПодписьПриПроведении</name>
  <synonym><key>ru</key><value>Подпись при проведении</value></synonym>
  <source><types>DocumentObject.АвансовыйОтчет</types></source>
  <event>Posting</event>
  <handler>CommonModule.УчетЗарплаты.ПриПроведении</handler>
</mdclass:EventSubscription>"#,
    )
    .unwrap();
    assert_eq!(found.name, "ПодписьПриПроведении");
    assert_eq!(found.event, "ОбработкаПроведения");
    assert_eq!(found.handler_module, "CommonModule.УчетЗарплаты");
    assert_eq!(found.handler_proc, "ПриПроведении");
    assert_eq!(found.sources, ["cfg:DocumentObject.АвансовыйОтчет"]);
    assert!(!found.adopted);
}

#[test]
fn edt_adopted_subscription() {
    let mdo = r#"<?xml version="1.0" encoding="UTF-8"?>
<mdclass:EventSubscription xmlns:mdclass="http://g5.1c.ru/v8/dt/metadata/mdclass" uuid="x" extendedConfigurationObject="y">
  <name>ПриЗаписиДокумента</name>
  <objectBelonging>Adopted</objectBelonging>
  <source><types>DocumentObject.Расш1Документ</types></source>
</mdclass:EventSubscription>"#;
    let found = edt::parse_subscription(mdo).unwrap();
    assert!(found.adopted);
    assert_eq!(found.name, "ПриЗаписиДокумента");
    assert_eq!(found.sources, ["cfg:DocumentObject.Расш1Документ"]);
    assert_eq!(
        (found.event.as_str(), found.handler_proc.as_str()),
        ("", "")
    );
    assert!(edt::parse_subscription(&mdo.replace("Adopted", "Native")).is_none());
}

#[test]
fn another_object_with_the_same_fields_is_not_a_subscription() {
    let other = SAMPLE.replace("EventSubscription", "ScheduledJob");
    assert_eq!(parse_subscription_xml(&other), Ok(None));
    assert!(parse_subscription_xml(SAMPLE).unwrap().is_some());
}
