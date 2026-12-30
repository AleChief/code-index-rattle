//! Описания объектов 1C:EDT. Образцы — из тестов `edt_mdo.rs` оригинала.

use ci_bsl_meta::header::{Header, labels_json};
use ci_bsl_meta::mdo_header::{self, templates};
use ci_bsl_meta::structure::ObjectStructure;
use ci_bsl_meta::{mdo_links, mdo_xml};

const CATALOG: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<mdclass:Catalog xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:core="http://g5.1c.ru/v8/dt/mcore" xmlns:mdclass="http://g5.1c.ru/v8/dt/metadata/mdclass" uuid="cf336ad9">
  <name>АвансовыйОтчетПрисоединенныеФайлы</name>
  <synonym><key>ru</key><value>Присоединенные файлы</value></synonym>
  <standardAttributes>
    <name>Description</name>
    <synonym><key>ru</key><value>Имя файла</value></synonym>
  </standardAttributes>
  <attributes uuid="301fe396">
    <name>Автор</name>
    <synonym><key>ru</key><value>Автор</value></synonym>
    <type>
      <types>CatalogRef.ВнешниеПользователи</types>
      <types>CatalogRef.Пользователи</types>
    </type>
    <toolTip><key>ru</key><value>Пользователь, который добавил файл</value></toolTip>
    <fillChecking>ShowError</fillChecking>
  </attributes>
  <attributes uuid="6f5bef20">
    <name>ДатаСоздания</name>
    <type><types>Date</types></type>
  </attributes>
</mdclass:Catalog>"#;

const DOCUMENT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<mdclass:Document xmlns:mdclass="http://g5.1c.ru/v8/dt/metadata/mdclass" uuid="abc">
  <name>АвансовыйОтчет</name>
  <synonym><key>ru</key><value>Авансовый отчёт</value></synonym>
  <posting>Allow</posting>
  <registerRecordsDeletion>AutoDeleteOff</registerRecordsDeletion>
  <registerRecords>AccumulationRegister.ПрочиеРасчеты</registerRecords>
  <registerRecords>AccountingRegister.Хозрасчетный</registerRecords>
  <attributes uuid="1"><name>Организация</name><type><types>CatalogRef.Организации</types></type></attributes>
  <tabularSections uuid="2">
    <name>Товары</name>
    <attributes uuid="3"><name>Номенклатура</name><type><types>CatalogRef.Номенклатура</types></type></attributes>
  </tabularSections>
</mdclass:Document>"#;

const REGISTER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<mdclass:AccumulationRegister xmlns:mdclass="http://g5.1c.ru/v8/dt/metadata/mdclass" uuid="r">
  <name>ТоварыНаСкладах</name>
  <registerType>Balance</registerType>
  <resources uuid="r1"><name>Количество</name><type><types>Number</types></type></resources>
  <dimensions uuid="d1"><name>Склад</name><type><types>CatalogRef.Склады</types></type></dimensions>
  <dimensions uuid="d2"><name>Номенклатура</name><type><types>CatalogRef.Номенклатура</types></type></dimensions>
</mdclass:AccumulationRegister>"#;

fn parsed(xml: &str) -> Header {
    mdo_header::parse(xml).unwrap()
}

fn structure(xml: &str) -> ObjectStructure {
    mdo_xml::parse(xml).unwrap()
}

fn json(xml: &str) -> String {
    structure(xml).to_json().to_text()
}

fn links(xml: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for edge in mdo_links::parse(xml).unwrap() {
        let mut line = format!(
            "{} > {} : {}",
            edge.from_path, edge.to_object, edge.link_kind
        );
        if edge.is_composite {
            line.push_str(" +");
        }
        if edge.is_universal {
            line.push_str(" *");
        }
        lines.push(line);
    }
    lines
}

fn characteristic_types(root: &str, types: &[String]) -> String {
    let mut lines = String::new();
    for name in types {
        lines.push_str(format!("<types>{name}</types>").as_str());
    }
    format!(
        "<mdclass:{root} xmlns:mdclass=\"m\"><name>ВидыСубконто</name><type>{lines}</type>\
         <attributes><name>Владелец</name><type><types>CatalogRef.Склады</types></type></attributes>\
         <predefined><items id=\"a1\"><name>Прочий</name>\
         <type><types>CatalogRef.Номенклатура</types></type></items></predefined></mdclass:{root}>"
    )
}

#[test]
fn header_and_labels() {
    let header = parsed(CATALOG);
    assert_eq!(header.meta_type, "Catalog");
    assert_eq!(header.name, "АвансовыйОтчетПрисоединенныеФайлы");
    assert_eq!(header.synonym.as_deref(), Some("Присоединенные файлы"));
    assert_eq!(header.labels.len(), 1);
    let header = parsed(
        r#"<mdclass:Catalog xmlns:mdclass="m">
          <name>Партнёры</name>
          <synonym><key>ru</key><value>Отдел &amp; Партнёры &#1040;</value></synonym>
        </mdclass:Catalog>"#,
    );
    assert_eq!(header.synonym.as_deref(), Some("Отдел & Партнёры А"));
    // Основной синоним — первый непустой, даже если он не русский.
    let header = parsed(
        r#"<mdclass:CommonModule xmlns:mdclass="m">
          <name>ПодключаемоеОборудованиеРМКПовтИсп</name>
          <synonym><key>en</key><value>TM peripherals</value></synonym>
          <synonym><key>ru</key><value>Подключаемое оборудование &amp; РМК</value></synonym>
          <synonym><key>kk</key><value></value></synonym>
          <attributes><name>А</name><synonym><key>de</key><value>Attr</value></synonym></attributes>
        </mdclass:CommonModule>"#,
    );
    assert_eq!(header.synonym.as_deref(), Some("TM peripherals"));
    assert_eq!(
        labels_json(&header.labels).as_deref(),
        Some(r#"{"en":"TM peripherals","ru":"Подключаемое оборудование & РМК"}"#)
    );
}

#[test]
fn catalog_without_standard_attributes() {
    // Подпись, равная имени, читается, но в JSON не пишется.
    assert_eq!(
        structure(CATALOG).attributes[0].synonym.as_deref(),
        Some("Автор")
    );
    assert_eq!(
        json(CATALOG),
        concat!(
            r#"{"attributes":[{"name":"Автор","required":true,"#,
            r#""type":"СправочникСсылка.ВнешниеПользователи | СправочникСсылка.Пользователи"},"#,
            r#"{"name":"ДатаСоздания","type":"Дата"}],"#,
            r#""dimensions":[],"resources":[],"tabular_sections":[]}"#
        )
    );
    assert_eq!(
        links(CATALOG),
        [
            "Автор > Catalog.ВнешниеПользователи : attr +",
            "Автор > Catalog.Пользователи : attr +",
        ]
    );
}

#[test]
fn document_posting_records_and_table() {
    assert_eq!(
        json(DOCUMENT),
        concat!(
            r#"{"attributes":[{"name":"Организация","type":"СправочникСсылка.Организации"}],"#,
            r#""dimensions":[],"posting":{"Posting":"Allow","RegisterRecordsDeletion":"AutoDeleteOff"},"#,
            r#""resources":[],"tabular_sections":[{"attributes":[{"name":"Номенклатура","#,
            r#""type":"СправочникСсылка.Номенклатура"}],"name":"Товары"}]}"#
        )
    );
    assert_eq!(
        links(DOCUMENT),
        [
            " > AccumulationRegister.ПрочиеРасчеты : recorder",
            " > AccountingRegister.Хозрасчетный : recorder",
            "Организация > Catalog.Организации : attr",
            "Товары.Номенклатура > Catalog.Номенклатура : tabular_attr",
        ]
    );
}

#[test]
fn register_dimensions_and_resources() {
    let register = structure(REGISTER);
    assert_eq!(register.dimensions.len(), 2);
    assert_eq!(register.resources[0].type_str, "Число");
    assert_eq!(
        register.properties,
        [("RegisterType".to_string(), "Balance".to_string())]
    );
    assert_eq!(
        links(REGISTER),
        [
            "Склад > Catalog.Склады : register_dim",
            "Номенклатура > Catalog.Номенклатура : register_dim",
        ]
    );
    assert_eq!(
        links(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<mdclass:InformationRegister xmlns:mdclass="http://g5.1c.ru/v8/dt/metadata/mdclass" uuid="r">
  <name>СведенияОСотрудниках</name>
  <resources uuid="r1"><name>Организация</name><type><types>CatalogRef.Организации</types></type></resources>
  <resources uuid="r2"><name>Сумма</name><type><types>Number</types></type></resources>
  <dimensions uuid="d1"><name>Сотрудник</name><type><types>CatalogRef.Сотрудники</types></type></dimensions>
</mdclass:InformationRegister>"#
        ),
        [
            "Организация > Catalog.Организации : attr",
            "Сотрудник > Catalog.Сотрудники : register_dim",
        ]
    );
}

#[test]
fn owners_and_main_schema() {
    assert_eq!(
        links(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<mdclass:Catalog xmlns:mdclass="http://g5.1c.ru/v8/dt/metadata/mdclass" uuid="c">
  <name>БанковскиеСчета</name>
  <owners>Catalog.Контрагенты</owners>
  <owners>Catalog.Организации</owners>
</mdclass:Catalog>"#
        ),
        [
            " > Catalog.Контрагенты : owner",
            " > Catalog.Организации : owner",
        ]
    );
    assert_eq!(
        links(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<mdclass:Report xmlns:mdclass="http://g5.1c.ru/v8/dt/metadata/mdclass" uuid="r">
  <name>АнализНачисленийИУдержаний</name>
  <mainDataCompositionSchema>Report.АнализНачисленийИУдержаний.Template.ОсновнаяСхемаКомпоновкиДанных</mainDataCompositionSchema>
  <templates uuid="t1"><name>ОсновнаяСхемаКомпоновкиДанных</name></templates>
</mdclass:Report>"#
        ),
        [
            "MainDataCompositionSchema > Report.АнализНачисленийИУдержаний.Template.ОсновнаяСхемаКомпоновкиДанных : metadata_property"
        ]
    );
    let empty: Vec<String> = Vec::new();
    assert_eq!(
        links(
            r#"<mdclass:Report xmlns:mdclass="m" uuid="r">
  <name>Отчет</name><mainDataCompositionSchema/></mdclass:Report>"#
        ),
        empty
    );
}

#[test]
fn enum_values() {
    let values = structure(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<mdclass:Enum xmlns:mdclass="http://g5.1c.ru/v8/dt/metadata/mdclass" uuid="e">
  <name>ВидыЦен</name>
  <enumValues uuid="e1"><name>Оптовая</name><synonym><key>ru</key><value>Оптовая цена</value></synonym></enumValues>
  <enumValues uuid="e2"><name>Розничная</name></enumValues>
</mdclass:Enum>"#,
    );
    assert_eq!(values.enum_values, ["Оптовая", "Розничная"]);
    assert_eq!(
        values.enum_synonyms,
        [("Оптовая".to_string(), "Оптовая цена".to_string())]
    );
}

#[test]
fn task_addressing() {
    let xml = r#"<mdclass:Task xmlns:mdclass="http://g5.1c.ru/v8/dt/metadata/mdclass" uuid="t">
  <name>ЗадачаИсполнителя</name>
  <mainAddressingAttribute>Task.ЗадачаИсполнителя.AddressingAttribute.Исполнитель</mainAddressingAttribute>
  <attributes uuid="a">
    <name>Автор</name>
    <type><types>CatalogRef.Пользователи</types></type>
  </attributes>
  <addressingAttributes uuid="b">
    <name>Исполнитель</name>
    <synonym><key>ru</key><value>Кому поручено</value></synonym>
    <type><types>CatalogRef.Пользователи</types></type>
    <addressingDimension>InformationRegister.ИсполнителиЗадач.Dimension.Исполнитель</addressingDimension>
  </addressingAttributes>
</mdclass:Task>"#;
    assert_eq!(
        json(xml),
        concat!(
            r#"{"addressing_attributes":[{"name":"Исполнитель","synonym":"Кому поручено","#,
            r#""type":"СправочникСсылка.Пользователи"}],"#,
            r#""attributes":[{"name":"Автор","type":"СправочникСсылка.Пользователи"}],"#,
            r#""dimensions":[],"properties":{"MainAddressingAttribute":"#,
            r#""Task.ЗадачаИсполнителя.AddressingAttribute.Исполнитель"},"#,
            r#""resources":[],"tabular_sections":[]}"#
        )
    );
    assert_eq!(
        links(xml),
        [
            "Автор > Catalog.Пользователи : attr",
            "Исполнитель > Catalog.Пользователи : addressing_attr",
        ]
    );
}

#[test]
fn owners_predefined_and_value_types() {
    assert_eq!(
        json(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<mdclass:ChartOfCharacteristicTypes xmlns:mdclass="http://g5.1c.ru/v8/dt/metadata/mdclass">
  <name>ВидыСубконто</name>
  <owners>Catalog.Контрагенты</owners>
  <owners>Catalog.Организации</owners>
  <type>
    <types>CatalogRef.Склады</types>
    <types>DocumentRef.АвансовыйОтчет</types>
  </type>
  <attributes>
    <name>Комментарий</name>
    <type>
      <types>String</types>
    </type>
  </attributes>
  <predefined>
    <items id="a1">
      <name>ОсновнойВид</name>
      <description>Основной вид</description>
      <code xsi:type="core:NumberValue">
        <value>1</value>
      </code>
    </items>
    <items id="a2">
      <name>ПрочийВид</name>
      <description>Прочий вид</description>
      <type>
        <types>CatalogRef.Номенклатура</types>
      </type>
    </items>
  </predefined>
</mdclass:ChartOfCharacteristicTypes>"#
        ),
        concat!(
            r#"{"attributes":[{"name":"Комментарий","type":"Строка"}],"dimensions":[],"#,
            r#""owners":["Catalog.Контрагенты","Catalog.Организации"],"#,
            r#""predefined":["ОсновнойВид","ПрочийВид"],"resources":[],"tabular_sections":[],"#,
            r#""value_types":["СправочникСсылка.Склады","ДокументСсылка.АвансовыйОтчет"]}"#
        )
    );
}

#[test]
fn type_names() {
    for (name, expected) in [
        ("String", "xs:string"),
        ("Number", "xs:decimal"),
        ("CatalogRef.Товары", "cfg:CatalogRef.Товары"),
        ("DefinedType.Сумма", "cfg:DefinedType.Сумма"),
        ("AnyRef", "cfg:AnyRef"),
    ] {
        assert_eq!(mdo_xml::type_to_cfg(name), expected);
    }
}

#[test]
fn object_templates() {
    let found = templates(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<mdclass:Report xmlns:mdclass="http://g5.1c.ru/v8/dt/metadata/mdclass" uuid="r">
  <name>АнализНачисленийИУдержаний</name>
  <synonym><key>ru</key><value>Анализ начислений и удержаний</value></synonym>
  <mainDataCompositionSchema>Report.АнализНачисленийИУдержаний.Template.ОсновнаяСхемаКомпоновкиДанных</mainDataCompositionSchema>
  <templates uuid="t1">
    <name>ОсновнаяСхемаКомпоновкиДанных</name>
    <synonym><key>ru</key><value>Основная схема компоновки данных</value></synonym>
    <templateType>DataCompositionSchema</templateType>
  </templates>
  <templates uuid="t2">
    <name>ПФ_MXL_РасчетныйЛисток</name>
    <synonym><key>ru</key><value>Расчетный листок</value></synonym>
  </templates>
  <templates uuid="t3">
    <name>БезСинонима</name>
  </templates>
</mdclass:Report>"#,
    );
    let mut lines: Vec<String> = Vec::new();
    for item in &found {
        lines.push(format!(
            "{} | {} | {}",
            item.name,
            item.template_type,
            item.synonym.as_deref().unwrap_or("-")
        ));
    }
    assert_eq!(
        lines,
        [
            "ОсновнаяСхемаКомпоновкиДанных | DataCompositionSchema | Основная схема компоновки данных",
            "ПФ_MXL_РасчетныйЛисток | SpreadsheetDocument | Расчетный листок",
            "БезСинонима | SpreadsheetDocument | -",
        ]
    );
    assert!(
        templates(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<mdclass:Catalog xmlns:mdclass="http://g5.1c.ru/v8/dt/metadata/mdclass" uuid="c">
  <name>Товары</name>
  <synonym><key>ru</key><value>Товары</value></synonym>
</mdclass:Catalog>"#
        )
        .is_empty()
    );
}

#[test]
fn characteristic_value_types() {
    let root = "ChartOfCharacteristicTypes";
    let mut types: Vec<String> = Vec::new();
    for name in [
        "CatalogRef.Склады",
        "DocumentRef.АвансовыйОтчет",
        "CatalogRef.Склады",
        "String",
    ] {
        types.push(name.to_string());
    }
    let mut found = links(characteristic_types(root, &types).as_str());
    found.sort_by(|a: &String, b: &String| a.cmp(b));
    assert_eq!(
        found,
        [
            "Type > Catalog.Склады : value_type +",
            "Type > Document.АвансовыйОтчет : value_type +",
            "Владелец > Catalog.Склады : attr",
        ]
    );
    assert_eq!(
        links(characteristic_types("Constant", &types).as_str()),
        ["Владелец > Catalog.Склады : attr"]
    );
    let mut many: Vec<String> = Vec::new();
    for at in 0..31 {
        many.push(format!("CatalogRef.Спр{at}"));
    }
    assert_eq!(
        links(characteristic_types(root, &many[..30]).as_str()).len(),
        31
    );
    let over = links(characteristic_types(root, &many).as_str());
    assert_eq!(over.len(), 2);
    assert!(over.contains(&"Type > *Multiple : value_type + *".to_string()));
}

#[test]
fn field_synonyms_prefer_russian() {
    let label = "<synonym><key>en</key><value>Price</value></synonym>\
                 <synonym><key>ru</key><value>Цена продажи</value></synonym>\
                 <synonym><key>de</key><value>Preis</value></synonym>";
    let mdo = format!(
        r#"<mdclass:Catalog xmlns:mdclass="m"><name>Товары</name>
        <attributes><name>Цена</name>{label}<toolTip><key>ru</key><value>Подсказка</value></toolTip></attributes>
        <attributes><name>Код</name><synonym><key>en</key><value>Code</value></synonym></attributes>
        <tabularSections><name>Скидки</name>{label}</tabularSections>
        <enumValues><name>Оптовая</name>{label}</enumValues>
        <commands><name>Печать</name>{label}</commands>
        <templates><name>Ценник</name>{label}</templates>
        <templates><name>Этикетка</name><synonym><key>en</key><value>Label</value></synonym></templates>
        </mdclass:Catalog>"#
    );
    let found = ci_bsl_meta::mdo_xml::parse(&mdo).unwrap();
    let ru = Some("Цена продажи");
    assert_eq!(found.attributes[0].synonym.as_deref(), ru);
    assert_eq!(found.attributes[1].synonym.as_deref(), Some("Code"));
    assert_eq!(found.tabular_sections[0].synonym.as_deref(), ru);
    assert_eq!(found.enum_synonyms[0].1, "Цена продажи");
    assert_eq!(found.commands[0].1.as_deref(), ru);
    let templates = ci_bsl_meta::mdo_header::templates(&mdo);
    assert_eq!(templates[0].synonym.as_deref(), ru);
    assert_eq!(templates[1].synonym.as_deref(), Some("Label"));
}
