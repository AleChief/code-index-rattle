//! Схемы компоновки. Разметка и ожидания — из тестов `xml/dcs.rs`.

use ci_bsl_parts::dcs::{Schema, is_schema, parse};

const FULL: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<DataCompositionSchema xmlns="http://v8.1c.ru/8.1/data-composition-system/schema"
    xmlns:dcsset="http://v8.1c.ru/8.1/data-composition-system/settings"
    xmlns:v8="http://v8.1c.ru/8.1/data/core"
    xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <dataSources>
    <name>ИсточникДанных1</name>
    <dataSourceType>Local</dataSourceType>
  </dataSources>
  <dataSets>
    <name>НаборДанных1</name>
    <field xsi:type="DataSetFieldField">
      <dataPath>Организация</dataPath>
      <title xsi:type="v8:LocalStringType">
        <v8:item><v8:lang>ru</v8:lang><v8:content>Организация</v8:content></v8:item>
      </title>
      <role><dimension>true</dimension></role>
      <valueType><v8:Type>cfg:CatalogRef.Организации</v8:Type></valueType>
    </field>
    <field xsi:type="DataSetFieldFolder">
      <dataPath>Папка</dataPath>
    </field>
    <field xsi:type="DataSetFieldField">
      <dataPath>Сумма</dataPath>
      <valueType><v8:Type>xs:decimal</v8:Type></valueType>
    </field>
    <dataSource>ИсточникДанных1</dataSource>
    <query>ВЫБРАТЬ
	Организация,
	Сумма
ИЗ
	РегистрНакопления.Выручка.Остатки</query>
  </dataSets>
  <dataSets>
    <name>НаборДанных2</name>
    <field xsi:type="DataSetFieldField">
      <dataPath>Дата</dataPath>
    </field>
  </dataSets>
  <dataSetLinks>
    <sourceDataSet>НаборДанных1</sourceDataSet>
    <destinationDataSet>НаборДанных2</destinationDataSet>
    <sourceExpression>Организация</sourceExpression>
    <destinationExpression>Организация</destinationExpression>
  </dataSetLinks>
  <calculatedFields>
    <dataPath>Поле1</dataPath>
    <expression>Организация.Наименование</expression>
  </calculatedFields>
  <totalFields>
    <dataPath>Сумма</dataPath>
    <expression>Сумма(Сумма)</expression>
  </totalFields>
  <parameters>
    <name>НачалоПериода</name>
    <valueType><v8:Type>xs:dateTime</v8:Type></valueType>
  </parameters>
  <settingsVariants>
    <dcsset:name>Основной</dcsset:name>
    <dcsset:presentation xsi:type="v8:LocalStringType">
      <v8:item><v8:lang>ru</v8:lang><v8:content>Основной вариант</v8:content></v8:item>
    </dcsset:presentation>
    <dcsset:settings>что-то очень тяжёлое, внутрь не ходим</dcsset:settings>
  </settingsVariants>
  <templates>
    <name>Макет1</name>
  </templates>
</DataCompositionSchema>"#;

#[test]
fn all_sections() {
    let schema = parse(FULL).unwrap();
    assert_eq!(schema.data_sets.len(), 2);
    let set = &schema.data_sets[0];
    assert_eq!(
        (set.name.as_str(), set.kind.as_str()),
        ("НаборДанных1", "query")
    );
    assert_eq!(set.data_source.as_deref(), Some("ИсточникДанных1"));
    assert_eq!(set.fields.len(), 3);
    let field = &set.fields[0];
    assert_eq!(field.name, "Организация");
    assert_eq!(field.title.as_deref(), Some("Организация"));
    assert_eq!(field.role.as_deref(), Some("dimension"));
    assert_eq!(
        field.value_type.as_deref(),
        Some("СправочникСсылка.Организации")
    );
    assert!(set.fields[1].is_folder);
    assert_eq!(set.fields[1].value_type, None);
    assert_eq!(set.fields[2].value_type.as_deref(), Some("Число"));
    let query = set.query.clone().unwrap_or_default();
    assert!(
        query.starts_with("ВЫБРАТЬ") && query.contains('\n'),
        "{query}"
    );
    assert_eq!(schema.links.len(), 1);
    assert_eq!(schema.links[0].source, "НаборДанных1");
    assert_eq!(schema.links[0].destination, "НаборДанных2");
    assert_eq!(schema.calculated_fields.len(), 1);
    assert_eq!(schema.calculated_fields[0].name, "Поле1");
    assert_eq!(schema.totals.len(), 1);
    assert_eq!(schema.totals[0].expression.as_deref(), Some("Сумма(Сумма)"));
    assert_eq!(schema.parameters.len(), 1);
    assert_eq!(schema.parameters[0].name, "НачалоПериода");
    assert_eq!(schema.variants.len(), 1);
    assert_eq!(schema.variants[0].name, "Основной");
    assert_eq!(
        schema.variants[0].presentation.as_deref(),
        Some("Основной вариант")
    );
    assert_eq!(schema.templates_count, 1);
}

#[test]
fn entities_and_plain_presentation() {
    let schema = parse(
        r#"<?xml version="1.0"?>
<DataCompositionSchema xmlns="http://v8.1c.ru/8.1/data-composition-system/schema"
    xmlns:dcsset="http://v8.1c.ru/8.1/data-composition-system/settings"
    xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <calculatedField>
    <dataPath>Выбран</dataPath>
    <expression>Код в (&amp;ВыбранныеОКВЭД) и Код &lt;&gt; &quot;&quot;</expression>
  </calculatedField>
  <parameter>
    <name>КонецПериода</name>
    <expression>&amp;Период.ДатаОкончания</expression>
  </parameter>
  <settingsVariant>
    <dcsset:name>Основной</dcsset:name>
    <dcsset:presentation xsi:type="xs:string">Основной вариант</dcsset:presentation>
  </settingsVariant>
</DataCompositionSchema>"#,
    )
    .unwrap();
    assert_eq!(
        schema.calculated_fields[0].expression.as_deref(),
        Some("Код в (&ВыбранныеОКВЭД) и Код <> \"\"")
    );
    assert_eq!(
        schema.parameters[0].expression.as_deref(),
        Some("&Период.ДатаОкончания")
    );
    assert_eq!(
        schema.variants[0].presentation.as_deref(),
        Some("Основной вариант")
    );
}

/// EDT объявляет пространство текущей конфигурации под случайным именем.
#[test]
fn local_alias_of_the_configuration_namespace() {
    for (name, want) in [
        (
            "d4p1:CatalogRef.Организации",
            "СправочникСсылка.Организации",
        ),
        ("CatalogRef.Организации", "СправочникСсылка.Организации"),
        ("xs:decimal", "Число"),
        ("v8:ValueListType", "ValueListType"),
    ] {
        let xml = format!(
            "<DataCompositionSchema><parameter><name>П</name><valueType><Type>{name}</Type>\
             </valueType></parameter></DataCompositionSchema>"
        );
        let schema = parse(&xml).unwrap();
        assert_eq!(schema.parameters[0].value_type.as_deref(), Some(want));
    }
}

/// Действует последний атрибут `type`, даже если его значение не раскрыть.
#[test]
fn last_type_attribute_wins() {
    for (attributes, kind) in [
        ("a:type=\"DataSetObject\"", "object"),
        ("a:type=\"DataSetObject\" b:type=\"DataSetUnion\"", "union"),
        ("a:type=\"DataSetObject\" b:type=\"&нет;\"", "query"),
        ("a:type=\"DataSetObject\" a:type=\"DataSetUnion\"", "object"),
    ] {
        let xml = format!(
            "<DataCompositionSchema><dataSet {attributes}><name>Н</name></dataSet>\
             </DataCompositionSchema>"
        );
        assert_eq!(parse(&xml).unwrap().data_sets[0].kind, kind, "{attributes}");
    }
}

#[test]
fn union_parts() {
    let schema = parse(
        r#"<DataCompositionSchema xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <dataSets xsi:type="DataSetUnion">
    <name>Объединение</name>
    <items xsi:type="DataSetQuery">
      <name>Часть1</name>
      <query>ВЫБРАТЬ * ИЗ Справочник.Организации</query>
    </items>
    <items xsi:type="DataSetQuery">
      <name>Часть2</name>
      <query>ВЫБРАТЬ * ИЗ Справочник.Контрагенты</query>
    </items>
  </dataSets>
</DataCompositionSchema>"#,
    )
    .unwrap();
    assert_eq!(schema.data_sets.len(), 1);
    assert_eq!(schema.data_sets[0].kind, "union");
    let parts = &schema.data_sets[0].items;
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0].name, "Часть1");
    assert_eq!(
        parts[1].query.as_deref(),
        Some("ВЫБРАТЬ * ИЗ Справочник.Контрагенты")
    );
}

#[test]
fn nested_schemas_stay_apart() {
    let schema = parse(r#"<DataCompositionSchema xmlns="http://v8.1c.ru/8.1/data-composition-system/schema"
    xmlns:v8="http://v8.1c.ru/8.1/data/core"
    xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <dataSet xsi:type="DataSetQuery">
    <name>Корень</name>
    <query>ВЫБРАТЬ 1 ИЗ Справочник.Организации</query>
  </dataSet>
  <parameter><name>ПараметрКорня</name></parameter>
  <nestedSchema>
    <name>Первая</name>
    <title xsi:type="v8:LocalStringType"><v8:item><v8:lang>ru</v8:lang><v8:content>Первая схема</v8:content></v8:item></title>
    <schema>
      <dataSource><name>ИсточникДанных1</name><dataSourceType>Local</dataSourceType></dataSource>
      <dataSet xsi:type="DataSetQuery">
        <name>НаборДанных1</name>
        <field xsi:type="DataSetFieldField"><dataPath>Поле1</dataPath><field>Поле1</field></field>
        <dataSource>ИсточникДанных1</dataSource>
        <query>ВЫБРАТЬ 1 ИЗ Справочник.Контрагенты</query>
      </dataSet>
      <dataSetLink><sourceDataSet>НаборДанных1</sourceDataSet><destinationDataSet>НаборДанных1</destinationDataSet></dataSetLink>
      <parameter><name>ПараметрПервой</name></parameter>
      <settingsVariant><name>ВариантПервой</name></settingsVariant>
      <nestedSchema>
        <name>Глубокая</name>
        <schema>
          <dataSet xsi:type="DataSetQuery">
            <name>НаборДанных1</name>
            <query>ВЫБРАТЬ 1 ИЗ Документ.Заказ</query>
          </dataSet>
        </schema>
      </nestedSchema>
    </schema>
    <settings/>
  </nestedSchema>
  <nestedSchema>
    <name>Вторая</name>
    <schema>
      <dataSet xsi:type="DataSetQuery">
        <name>НаборДанных1</name>
        <query>ВЫБРАТЬ 1 ИЗ Справочник.Номенклатура</query>
      </dataSet>
    </schema>
  </nestedSchema>
  <settingsVariant><name>ВариантКорня</name></settingsVariant>
</DataCompositionSchema>"#).unwrap();
    assert_eq!(schema.data_sets.len(), 1);
    assert_eq!(schema.data_sets[0].name, "Корень");
    assert_eq!(schema.parameters.len(), 1);
    assert_eq!(schema.parameters[0].name, "ПараметрКорня");
    assert_eq!(schema.variants.len(), 1);
    assert!(schema.links.is_empty());
    assert_eq!(schema.nested_schemas.len(), 2);
    let first = &schema.nested_schemas[0];
    assert_eq!(first.name, "Первая");
    assert_eq!(first.title.as_deref(), Some("Первая схема"));
    assert_eq!(first.schema.data_sets.len(), 1);
    assert_eq!(first.schema.data_sets[0].name, "НаборДанных1");
    assert_eq!(first.schema.data_sets[0].fields.len(), 1);
    assert_eq!(
        first.schema.data_sets[0].query.as_deref(),
        Some("ВЫБРАТЬ 1 ИЗ Справочник.Контрагенты")
    );
    assert_eq!(first.schema.links.len(), 1);
    assert_eq!(first.schema.parameters[0].name, "ПараметрПервой");
    assert_eq!(first.schema.variants[0].name, "ВариантПервой");
    assert_eq!(first.schema.nested_schemas.len(), 1);
    let deep = &first.schema.nested_schemas[0];
    assert_eq!(deep.name, "Глубокая");
    assert_eq!(
        deep.schema.data_sets[0].query.as_deref(),
        Some("ВЫБРАТЬ 1 ИЗ Документ.Заказ")
    );
    let second = &schema.nested_schemas[1];
    assert_eq!(second.name, "Вторая");
    assert_eq!(second.schema.data_sets[0].name, "НаборДанных1");
    assert!(second.schema.parameters.is_empty());
}

#[test]
fn partial_schemas() {
    let schema = parse(
        r#"<DataCompositionSchema>
  <settingsVariants>
    <name>Вариант</name>
  </settingsVariants>
</DataCompositionSchema>"#,
    )
    .unwrap();
    assert!(schema.data_sets.is_empty());
    assert_eq!(schema.variants.len(), 1);
    let schema = parse(
        r#"<DataCompositionSchema>
  <какойтоНезнакомыйТег><внутри><ещё>текст</ещё></внутри></какойтоНезнакомыйТег>
  <dataSets><name>Н</name></dataSets>
  <что-тоДругое/>
  <parameters><name>П</name></parameters>
</DataCompositionSchema>"#,
    )
    .unwrap();
    assert_eq!(schema.data_sets.len(), 1);
    assert_eq!(schema.data_sets[0].name, "Н");
    assert_eq!(schema.parameters.len(), 1);
    assert_eq!(schema.parameters[0].name, "П");
    let schema = parse(
        r#"<DataCompositionSchema>
  <title><v8:item xmlns:v8="http://v8.1c.ru/8.1/data/core">
    <v8:lang>en</v8:lang><v8:content>Report</v8:content></v8:item></title>
  <dataSets><name>Н</name></dataSets>
</DataCompositionSchema>"#,
    )
    .unwrap();
    assert_eq!(schema.title.as_deref(), Some("Report"));
}

#[test]
fn other_documents() {
    let xml = r#"<MetaDataObject><Template><Properties/></Template></MetaDataObject>"#;
    assert_eq!(parse(xml), Ok(Schema::default()));
    assert!(parse("<DataCompositionSchema><dataSets>").is_err());
    assert!(is_schema(FULL));
    let spreadsheet = r#"<?xml version="1.0"?><document xmlns="http://v8.1c.ru/8.2/data/spreadsheet">
  <rowsItem/><format/></document>"#;
    assert!(!is_schema(spreadsheet));
    assert!(!is_schema(""));
}

fn nested(depth: usize) -> String {
    let mut xml = String::from("<DataCompositionSchema><title>Отчёт</title><dataSet>");
    xml.push_str("<item>".repeat(depth).as_str());
    xml.push_str("</item>".repeat(depth).as_str());
    xml.push_str("</dataSet></DataCompositionSchema>");
    xml
}

/// Объединения и вложенные схемы читаются до своей глубины, остальные наборы отбрасываются.
/// Файл с вложенностью элементов больше 500 — отказ, а не переполнение стека.
#[test]
fn deep_nesting_does_not_overflow() {
    let schema = parse(&nested(498)).unwrap();
    assert_eq!(schema.title.as_deref(), Some("Отчёт"));
    let mut sets = &schema.data_sets;
    let mut levels = 0;
    while let Some(set) = sets.first() {
        sets = &set.items;
        levels += 1;
    }
    assert_eq!(levels, 64);
    for depth in [499, 200_000] {
        let error = parse(&nested(depth)).unwrap_err();
        assert_eq!(error, "DCS XML: вложенность элементов больше 500");
    }
}
