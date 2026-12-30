//! Связи данных из XML Конфигуратора. Образцы — из тестов `object_attributes.rs`.

use ci_bsl_meta::links::{Edge, classify_type};
use ci_bsl_meta::object_links::parse;

/// Связь строкой: `путь > цель : вид`, признаки `+` (составная) и `*` (обобщённая).
fn show(edge: &Edge) -> String {
    let mut text = format!(
        "{} > {} : {}",
        edge.from_path, edge.to_object, edge.link_kind
    );
    if edge.is_composite {
        text.push_str(" +");
    }
    if edge.is_universal {
        text.push_str(" *");
    }
    text
}

fn links(xml: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for edge in parse(xml).unwrap() {
        lines.push(show(&edge));
    }
    lines
}

fn value_types(count: usize) -> String {
    let mut text = String::new();
    for at in 0..count {
        text.push_str(format!("<v8:Type>cfg:CatalogRef.Спр{at}</v8:Type>").as_str());
    }
    text
}

fn characteristic_types(root: &str, types: &str) -> String {
    let sample = r#"<?xml version="1.0"?>
<MetaDataObject xmlns:v8="http://v8.1c.ru/8.3/data/core">
  <{root} uuid="root">
    <Properties>
      <Name>ВидыСубконто</Name>
      <Type>{value_types}</Type>
    </Properties>
    <ChildObjects>
      <Attribute uuid="a1"><Properties><Name>Владелец</Name>
        <Type><v8:Type>cfg:CatalogRef.Склады</v8:Type></Type>
      </Properties></Attribute>
      <TabularSection uuid="t1"><Properties><Name>Строки</Name></Properties>
        <ChildObjects><Attribute uuid="a2"><Properties><Name>Склад</Name>
          <Type><v8:Type>cfg:CatalogRef.Склады</v8:Type></Type>
        </Properties></Attribute></ChildObjects>
      </TabularSection>
    </ChildObjects>
  </{root}>
</MetaDataObject>"#;
    sample
        .replace("{root}", root)
        .replace("{value_types}", types)
}

#[test]
fn types_are_classified() {
    for (name, expected) in [
        ("cfg:CatalogRef.Контрагенты", "Catalog.Контрагенты"),
        ("cfg:DocumentRef.Реализация", "Document.Реализация"),
        ("cfg:EnumRef.СтавкиНДС", "Enum.СтавкиНДС"),
        (
            "cfg:ChartOfCharacteristicTypesRef.ВидыСубконто",
            "ChartOfCharacteristicTypes.ВидыСубконто",
        ),
        // Точка маршрута принадлежит бизнес-процессу.
        (
            "cfg:BusinessProcessRoutePointRef.Согласование",
            "BusinessProcess.Согласование",
        ),
    ] {
        assert_eq!(classify_type(name), Some((expected.to_string(), false)));
    }
    for (name, expected) in [
        ("cfg:AnyRef", "*AnyRef"),
        ("cfg:CatalogRef", "*CatalogRef"),
        ("cfg:DocumentRef", "*DocumentRef"),
        ("cfg:DefinedType.Организация", "*DefinedType.Организация"),
    ] {
        assert_eq!(classify_type(name), Some((expected.to_string(), true)));
    }
    for name in ["xs:string", "xs:decimal", "xs:boolean", "v8:StandardPeriod"] {
        assert_eq!(classify_type(name), None);
    }
}

#[test]
fn catalog_attributes_with_composite() {
    assert_eq!(
        links(
            r#"<?xml version="1.0"?>
<MetaDataObject xmlns:v8="http://v8.1c.ru/8.3/data/core">
  <Catalog uuid="root">
    <Properties><Name>КлючиАналитики</Name></Properties>
    <ChildObjects>
      <Attribute uuid="a1">
        <Properties>
          <Name>Поставщик</Name>
          <Type><v8:Type>cfg:CatalogRef.Партнеры</v8:Type></Type>
        </Properties>
      </Attribute>
      <Attribute uuid="a2">
        <Properties>
          <Name>Контрагент</Name>
          <Type>
            <v8:Type>cfg:CatalogRef.Организации</v8:Type>
            <v8:Type>cfg:CatalogRef.Контрагенты</v8:Type>
          </Type>
        </Properties>
      </Attribute>
      <Attribute uuid="a3">
        <Properties>
          <Name>КодСтроки</Name>
          <Type><v8:Type>xs:decimal</v8:Type></Type>
        </Properties>
      </Attribute>
    </ChildObjects>
  </Catalog>
</MetaDataObject>"#
        ),
        [
            "Поставщик > Catalog.Партнеры : attr",
            // Цели одного поля — по возрастанию, а не в порядке файла.
            "Контрагент > Catalog.Контрагенты : attr +",
            "Контрагент > Catalog.Организации : attr +",
        ]
    );
}

#[test]
fn register_dimensions() {
    assert_eq!(
        links(
            r#"<?xml version="1.0"?>
<MetaDataObject xmlns:v8="http://v8.1c.ru/8.3/data/core">
  <AccumulationRegister uuid="root">
    <Properties><Name>ТоварыНаСкладах</Name></Properties>
    <ChildObjects>
      <Resource uuid="r1">
        <Properties><Name>ВНаличии</Name>
          <Type><v8:Type>xs:decimal</v8:Type></Type>
        </Properties>
      </Resource>
      <Dimension uuid="d1">
        <Properties><Name>Номенклатура</Name>
          <Type><v8:Type>cfg:CatalogRef.Номенклатура</v8:Type></Type>
        </Properties>
      </Dimension>
      <Dimension uuid="d2">
        <Properties><Name>Склад</Name>
          <Type><v8:Type>cfg:CatalogRef.Склады</v8:Type></Type>
        </Properties>
      </Dimension>
    </ChildObjects>
  </AccumulationRegister>
</MetaDataObject>"#
        ),
        [
            "Номенклатура > Catalog.Номенклатура : register_dim",
            "Склад > Catalog.Склады : register_dim",
        ]
    );
}

#[test]
fn tabular_section() {
    assert_eq!(
        links(
            r#"<?xml version="1.0"?>
<MetaDataObject xmlns:v8="http://v8.1c.ru/8.3/data/core">
  <Document uuid="root">
    <Properties><Name>РеализацияТоваровУслуг</Name></Properties>
    <ChildObjects>
      <Attribute uuid="a1">
        <Properties><Name>Контрагент</Name>
          <Type><v8:Type>cfg:CatalogRef.Контрагенты</v8:Type></Type>
        </Properties>
      </Attribute>
      <TabularSection uuid="ts1">
        <Properties><Name>Товары</Name></Properties>
        <ChildObjects>
          <Attribute uuid="a2">
            <Properties><Name>Номенклатура</Name>
              <Type><v8:Type>cfg:CatalogRef.Номенклатура</v8:Type></Type>
            </Properties>
          </Attribute>
        </ChildObjects>
      </TabularSection>
    </ChildObjects>
  </Document>
</MetaDataObject>"#
        ),
        [
            "Контрагент > Catalog.Контрагенты : attr",
            "Товары.Номенклатура > Catalog.Номенклатура : tabular_attr",
        ]
    );
}

#[test]
fn register_records() {
    assert_eq!(
        links(
            r#"<?xml version="1.0"?>
<MetaDataObject xmlns:v8="http://v8.1c.ru/8.3/data/core"
                xmlns:xr="http://v8.1c.ru/8.3/xcf/readable"
                xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <Document uuid="root">
    <Properties>
      <Name>РеализацияТоваровУслуг</Name>
      <RegisterRecords>
        <xr:Item xsi:type="xr:MDObjectRef">AccumulationRegister.ТоварыНаСкладах</xr:Item>
        <xr:Item xsi:type="xr:MDObjectRef">AccumulationRegister.Продажи</xr:Item>
        <xr:Item xsi:type="xr:MDObjectRef">AccountingRegister.Хозрасчетный</xr:Item>
      </RegisterRecords>
    </Properties>
    <ChildObjects>
      <Attribute uuid="a1">
        <Properties><Name>Контрагент</Name>
          <Type><v8:Type>cfg:CatalogRef.Контрагенты</v8:Type></Type>
        </Properties>
      </Attribute>
    </ChildObjects>
  </Document>
</MetaDataObject>"#
        ),
        [
            " > AccumulationRegister.ТоварыНаСкладах : recorder",
            " > AccumulationRegister.Продажи : recorder",
            " > AccountingRegister.Хозрасчетный : recorder",
            "Контрагент > Catalog.Контрагенты : attr",
        ]
    );
}

#[test]
fn main_schema_property() {
    let xml = r#"<?xml version="1.0"?>
<MetaDataObject xmlns:v8="http://v8.1c.ru/8.3/data/core">
  <Report uuid="root">
    <Properties>
      <Name>АнализПравДоступа</Name>
      <DefaultForm/>
      <MainDataCompositionSchema>Report.АнализПравДоступа.Template.Макет</MainDataCompositionSchema>
      <VariantsStorage>SettingsStorage.ХранилищеВариантовОтчетов</VariantsStorage>
    </Properties>
    <ChildObjects>
      <Attribute uuid="a1">
        <Properties><Name>Организация</Name>
          <Type><v8:Type>cfg:CatalogRef.Организации</v8:Type></Type>
        </Properties>
      </Attribute>
    </ChildObjects>
  </Report>
</MetaDataObject>"#;
    assert_eq!(
        links(xml),
        [
            "MainDataCompositionSchema > Report.АнализПравДоступа.Template.Макет : metadata_property",
            "Организация > Catalog.Организации : attr",
        ]
    );
    for value in [
        "",
        "true",
        "SpreadsheetDocument",
        "ОсновнаяСхемаКомпоновкиДанных",
        "Unknown.Что-то",
    ] {
        let xml = xml.replace("Report.АнализПравДоступа.Template.Макет", value);
        assert_eq!(
            links(xml.as_str()),
            ["Организация > Catalog.Организации : attr"]
        );
    }
}

#[test]
fn owners() {
    assert_eq!(
        links(
            r#"<?xml version="1.0"?>
<MetaDataObject xmlns:v8="http://v8.1c.ru/8.3/data/core"
                xmlns:xr="http://v8.1c.ru/8.3/xcf/readable"
                xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <Catalog uuid="root">
    <Properties>
      <Name>ЗадачиПроектов</Name>
      <Owners>
        <xr:Item xsi:type="xr:MDObjectRef">Catalog.Претензии</xr:Item>
        <xr:Item xsi:type="xr:MDObjectRef">Catalog.СделкиСКлиентами</xr:Item>
      </Owners>
    </Properties>
    <ChildObjects>
      <Attribute uuid="a1">
        <Properties><Name>Исполнитель</Name>
          <Type><v8:Type>cfg:CatalogRef.Пользователи</v8:Type></Type>
        </Properties>
      </Attribute>
    </ChildObjects>
  </Catalog>
</MetaDataObject>"#
        ),
        [
            " > Catalog.Претензии : owner",
            " > Catalog.СделкиСКлиентами : owner",
            "Исполнитель > Catalog.Пользователи : attr",
        ]
    );
    assert_eq!(
        links(
            r#"<?xml version="1.0"?>
<MetaDataObject xmlns:v8="http://v8.1c.ru/8.3/data/core">
  <Catalog uuid="root">
    <Properties>
      <Name>Партнеры</Name>
      <Owners/>
    </Properties>
    <ChildObjects>
      <Attribute uuid="a1">
        <Properties><Name>Менеджер</Name>
          <Type><v8:Type>cfg:CatalogRef.Пользователи</v8:Type></Type>
        </Properties>
      </Attribute>
    </ChildObjects>
  </Catalog>
</MetaDataObject>"#
        ),
        ["Менеджер > Catalog.Пользователи : attr"]
    );
}

#[test]
fn defined_types_from_type_set() {
    assert_eq!(
        links(
            r#"<?xml version="1.0"?>
<MetaDataObject xmlns:v8="http://v8.1c.ru/8.3/data/core">
  <Catalog uuid="root">
    <Properties><Name>Организации</Name></Properties>
    <ChildObjects>
      <Attribute uuid="a1">
        <Properties><Name>ИНН</Name>
          <Type><v8:TypeSet>cfg:DefinedType.ИНН</v8:TypeSet></Type>
        </Properties>
      </Attribute>
      <Attribute uuid="a2">
        <Properties><Name>ДокументОснование</Name>
          <Type><v8:TypeSet>cfg:DefinedType.ОснованиеСчетФактураВыданный</v8:TypeSet></Type>
        </Properties>
      </Attribute>
    </ChildObjects>
  </Catalog>
</MetaDataObject>"#
        ),
        [
            "ИНН > *DefinedType.ИНН : attr *",
            "ДокументОснование > *DefinedType.ОснованиеСчетФактураВыданный : attr *",
        ]
    );
}

#[test]
fn addressing_attribute() {
    assert_eq!(
        links(
            r#"<?xml version="1.0"?>
<MetaDataObject xmlns:v8="http://v8.1c.ru/8.1/data/core">
  <Task uuid="t1">
    <Properties>
      <Name>ЗадачаИсполнителя</Name>
      <Addressing>InformationRegister.ИсполнителиЗадач</Addressing>
      <MainAddressingAttribute>Task.ЗадачаИсполнителя.AddressingAttribute.Исполнитель</MainAddressingAttribute>
      <CurrentPerformer>SessionParameter.АвторизованныйПользователь</CurrentPerformer>
    </Properties>
    <ChildObjects>
      <AddressingAttribute uuid="a1">
        <Properties>
          <Name>Исполнитель</Name>
          <Type><v8:Type>cfg:CatalogRef.Пользователи</v8:Type></Type>
          <AddressingDimension>InformationRegister.ИсполнителиЗадач.Dimension.Исполнитель</AddressingDimension>
        </Properties>
      </AddressingAttribute>
    </ChildObjects>
  </Task>
</MetaDataObject>"#
        ),
        ["Исполнитель > Catalog.Пользователи : addressing_attr"]
    );
}

#[test]
fn root_value_type_is_not_a_field_link() {
    for kind in [
        "Constant",
        "CommonAttribute",
        "FilterCriterion",
        "SessionParameter",
    ] {
        let xml = format!(
            r#"<MetaDataObject xmlns:v8="v"><{kind}><Properties><Name>DefaultGoods</Name>
            <Type><v8:Type>cfg:CatalogRef.Goods</v8:Type></Type>
            </Properties></{kind}></MetaDataObject>"#
        );
        assert!(links(xml.as_str()).is_empty());
    }
}

#[test]
fn long_composite_collapses() {
    let sample = r#"<?xml version="1.0"?>
<MetaDataObject xmlns:v8="http://v8.1c.ru/8.3/data/core">
  <Catalog uuid="root"><ChildObjects>
    <Attribute uuid="a1"><Properties><Name>МногоТипов</Name>
      <Type>{}</Type>
    </Properties></Attribute>
  </ChildObjects></Catalog>
</MetaDataObject>"#;
    let of = |types: &str| -> Vec<String> { links(sample.replace("{}", types).as_str()) };
    assert_eq!(
        of(value_types(31).as_str()),
        ["МногоТипов > *Multiple : attr + *"]
    );
    // Повтор цели в счёт не идёт.
    let repeated = value_types(31).replace("Спр30<", "Спр0<");
    assert_eq!(of(repeated.as_str()).len(), 30);
}

#[test]
fn characteristic_value_types() {
    let xml = characteristic_types(
        "ChartOfCharacteristicTypes",
        "<v8:Type>cfg:CatalogRef.Склады</v8:Type>\
         <v8:Type>cfg:DocumentRef.АвансовыйОтчет</v8:Type>\
         <v8:Type>cfg:CatalogRef.Склады</v8:Type>\
         <v8:Type>cfg:AnyRef</v8:Type>\
         <v8:Type>xs:string</v8:Type>\
         <v8:Type>xs:decimal</v8:Type>",
    );
    let mut found = links(xml.as_str());
    found.sort_by(|a: &String, b: &String| a.cmp(b));
    assert_eq!(
        found,
        [
            "Type > *AnyRef : value_type + *",
            "Type > Catalog.Склады : value_type +",
            "Type > Document.АвансовыйОтчет : value_type +",
            "Владелец > Catalog.Склады : attr",
            "Строки.Склад > Catalog.Склады : tabular_attr",
        ]
    );
    let single = characteristic_types(
        "ChartOfCharacteristicTypes",
        "<v8:Type>cfg:CatalogRef.Организации</v8:Type><v8:Type>xs:boolean</v8:Type>",
    );
    let found = links(single.as_str());
    assert!(found.contains(&"Type > Catalog.Организации : value_type".to_string()));
    for (root, types) in [
        ("ChartOfCharacteristicTypes", "<v8:Type>xs:string</v8:Type>"),
        ("Constant", "<v8:Type>cfg:CatalogRef.Организации</v8:Type>"),
    ] {
        let found = links(characteristic_types(root, types).as_str());
        assert_eq!(found.len(), 2, "{found:?}");
    }
}

#[test]
fn characteristic_value_types_collapse_too() {
    let root = "ChartOfCharacteristicTypes";
    let thirty = links(characteristic_types(root, value_types(30).as_str()).as_str());
    assert_eq!(thirty.len(), 32);
    let over = links(characteristic_types(root, value_types(31).as_str()).as_str());
    assert_eq!(over.len(), 3);
    assert!(over.contains(&"Type > *Multiple : value_type + *".to_string()));
}

#[test]
fn broken_file_is_an_error() {
    let full = r#"<?xml version="1.0"?>
<MetaDataObject xmlns:v8="http://v8.1c.ru/8.3/data/core">
  <Document uuid="root">
    <Properties><Name>РеализацияТоваровУслуг</Name></Properties>
    <ChildObjects>
      <Attribute uuid="a1">
        <Properties><Name>Контрагент</Name>
          <Type><v8:Type>cfg:CatalogRef.Контрагенты</v8:Type></Type>
        </Properties>
      </Attribute>
      <TabularSection uuid="ts1">
        <Properties><Name>Товары</Name></Properties>
        <ChildObjects>
          <Attribute uuid="a2">
            <Properties><Name>Номенклатура</Name>
              <Type><v8:Type>cfg:CatalogRef.Номенклатура</v8:Type></Type>
            </Properties>
          </Attribute>
        </ChildObjects>
      </TabularSection>
    </ChildObjects>
  </Document>
</MetaDataObject>"#;
    assert!(parse(full.replace("</TabularSection>", "</Table>").as_str()).is_err());
}
