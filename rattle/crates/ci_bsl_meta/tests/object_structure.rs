//! Состав объекта из XML Конфигуратора. Образцы — из тестов `object_attributes.rs`.

use ci_bsl_meta::object_xml::parse;
use ci_bsl_meta::structure::{ObjectStructure, StructField, StructTabular, pretty_types};

fn json(xml: &str) -> String {
    let structure = parse(xml);
    assert_eq!(structure.incomplete, None);
    structure.to_json().to_text()
}

fn field(name: &str, type_str: &str) -> StructField {
    StructField {
        name: name.to_string(),
        type_str: type_str.to_string(),
        synonym: None,
        required: false,
        indexing: None,
    }
}

#[test]
fn indexing_is_kept_except_dont_index() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<MetaDataObject xmlns:v8="http://v8.1c.ru/8.1/data/core">
  <Document uuid="d1">
    <Properties><Name>ЗаказКлиента</Name></Properties>
    <ChildObjects>
      <Attribute><Properties>
        <Name>Партнер</Name>
        <Type><v8:Type>cfg:CatalogRef.Партнеры</v8:Type></Type>
        <Indexing>Index</Indexing>
      </Properties></Attribute>
      <Attribute><Properties>
        <Name>Комментарий</Name>
        <Type><v8:Type>xs:string</v8:Type></Type>
        <Indexing>DontIndex</Indexing>
      </Properties></Attribute>
      <Attribute><Properties>
        <Name>Сделка</Name>
        <Type><v8:Type>xs:string</v8:Type></Type>
        <Indexing>IndexWithAdditionalOrder</Indexing>
      </Properties></Attribute>
    </ChildObjects>
  </Document>
</MetaDataObject>"#;
    assert_eq!(
        json(xml),
        r#"{"attributes":[{"indexing":"Index","name":"Партнер","type":"СправочникСсылка.Партнеры"},{"name":"Комментарий","type":"Строка"},{"indexing":"IndexWithAdditionalOrder","name":"Сделка","type":"Строка"}],"dimensions":[],"resources":[],"tabular_sections":[]}"#
    );
}

#[test]
fn merge_keeps_base_and_adds_extension() {
    let mut base = ObjectStructure {
        attributes: vec![field("Контрагент", "СправочникСсылка.Контрагенты")],
        tabular_sections: vec![StructTabular {
            name: "Товары".to_string(),
            synonym: None,
            attributes: vec![field("Номенклатура", "СправочникСсылка.Номенклатура")],
        }],
        addressing_attributes: vec![field("Исполнитель", "Строка")],
        ..ObjectStructure::default()
    };
    let extension = ObjectStructure {
        attributes: vec![
            field("Контрагент", "ПроизвольнаяСсылка"),
            field("УОП_Поле", "Дата"),
        ],
        tabular_sections: vec![StructTabular {
            name: "Товары".to_string(),
            synonym: None,
            attributes: vec![field("УОП_ТЧПоле", "Число")],
        }],
        addressing_attributes: vec![field("Исполнитель", "Строка"), field("Роль", "Строка")],
        ..ObjectStructure::default()
    };
    base.merge_from(&extension);
    let expected = ObjectStructure {
        attributes: vec![
            field("Контрагент", "СправочникСсылка.Контрагенты"),
            field("УОП_Поле", "Дата"),
        ],
        tabular_sections: vec![StructTabular {
            name: "Товары".to_string(),
            synonym: None,
            attributes: vec![
                field("Номенклатура", "СправочникСсылка.Номенклатура"),
                field("УОП_ТЧПоле", "Число"),
            ],
        }],
        addressing_attributes: vec![field("Исполнитель", "Строка"), field("Роль", "Строка")],
        ..ObjectStructure::default()
    };
    assert_eq!(base, expected);
}

#[test]
fn route_point_type_is_russian() {
    assert_eq!(
        pretty_types(&["cfg:BusinessProcessRoutePointRef.СогласованиеЗакупки".to_string()]),
        "ТочкаМаршрутаБизнесПроцессаСсылка.СогласованиеЗакупки"
    );
}

#[test]
fn owners_go_to_their_section() {
    let owned = parse(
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
</MetaDataObject>"#,
    );
    assert_eq!(
        owned.owners,
        ["Catalog.Претензии", "Catalog.СделкиСКлиентами"]
    );
    let free = json(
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
</MetaDataObject>"#,
    );
    assert!(!free.contains("owners"), "{free}");
}

#[test]
fn defined_type_is_read_from_type_set() {
    let structure = parse(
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
</MetaDataObject>"#,
    );
    assert_eq!(structure.attributes[0].type_str, "ОпределяемыйТип.ИНН");
}

#[test]
fn header_properties_required_synonyms_and_value_types() {
    let xml = r#"<?xml version="1.0"?>
<MetaDataObject xmlns:v8="http://v8.1c.ru/8.3/data/core"
                xmlns:xr="http://v8.1c.ru/8.3/xcf/readable">
  <InformationRegister uuid="root">
    <Properties>
      <Name>ЦеныНоменклатуры25</Name>
      <Type>
        <v8:Type>cfg:CatalogRef.Организации</v8:Type>
        <v8:TypeSet>cfg:DefinedType.ИНН</v8:TypeSet>
      </Type>
      <InformationRegisterPeriodicity>Second</InformationRegisterPeriodicity>
      <WriteMode>RecorderSubordinate</WriteMode>
      <StandardAttributes>
        <xr:StandardAttribute name="Active">
          <xr:FillChecking>ShowError</xr:FillChecking>
          <xr:Synonym>
            <v8:item><v8:lang>ru</v8:lang><v8:content>Активность</v8:content></v8:item>
          </xr:Synonym>
        </xr:StandardAttribute>
      </StandardAttributes>
    </Properties>
    <ChildObjects>
      <Dimension uuid="d1">
        <Properties><Name>Номенклатура</Name>
          <Synonym>
            <v8:item><v8:lang>en</v8:lang><v8:content>Product</v8:content></v8:item>
            <v8:item><v8:lang>ru</v8:lang><v8:content>Товар</v8:content></v8:item>
          </Synonym>
          <Type><v8:Type>cfg:CatalogRef.Номенклатура</v8:Type></Type>
          <FillChecking>ShowError</FillChecking>
        </Properties>
      </Dimension>
      <Resource uuid="r1">
        <Properties><Name>Цена</Name>
          <Type><v8:Type>xs:decimal</v8:Type></Type>
          <FillChecking>DontCheck</FillChecking>
        </Properties>
      </Resource>
      <EnumValue uuid="e1">
        <Properties><Name>ЗакупкаПоИмпорту</Name>
          <Synonym>
            <v8:item><v8:lang>ru</v8:lang><v8:content>Ввоз из ЕАЭС</v8:content></v8:item>
          </Synonym>
        </Properties>
      </EnumValue>
    </ChildObjects>
  </InformationRegister>
</MetaDataObject>"#;
    assert_eq!(
        json(xml),
        concat!(
            r#"{"attributes":[],"dimensions":[{"name":"Номенклатура","required":true,"#,
            r#""synonym":"Товар","type":"СправочникСсылка.Номенклатура"}],"#,
            r#""enum_synonyms":{"ЗакупкаПоИмпорту":"Ввоз из ЕАЭС"},"#,
            r#""enum_values":["ЗакупкаПоИмпорту"],"#,
            r#""properties":{"InformationRegisterPeriodicity":"Second","#,
            r#""WriteMode":"RecorderSubordinate"},"#,
            r#""resources":[{"name":"Цена","type":"Число"}],"tabular_sections":[],"#,
            r#""value_types":["СправочникСсылка.Организации","ОпределяемыйТип.ИНН"]}"#
        )
    );
}

#[test]
fn commands_have_names_and_synonyms() {
    let xml = r#"<?xml version="1.0"?>
<MetaDataObject xmlns:v8="http://v8.1c.ru/8.3/data/core">
  <Document uuid="root">
    <Properties>
      <Name>ЗаказКлиента</Name>
    </Properties>
    <ChildObjects>
      <Attribute uuid="a1">
        <Properties><Name>Контрагент</Name>
          <Type><v8:Type>cfg:CatalogRef.Контрагенты</v8:Type></Type>
        </Properties>
      </Attribute>
      <Command uuid="c1">
        <Properties>
          <Name>СчетаПокупателям</Name>
          <Synonym>
            <v8:item>
              <v8:lang>ru</v8:lang>
              <v8:content>Счета покупателям (заказ)</v8:content>
            </v8:item>
          </Synonym>
          <Group>NavigationPanelSeeAlso</Group>
          <CommandParameterType/>
          <ModifiesData>false</ModifiesData>
        </Properties>
      </Command>
      <Command uuid="c2">
        <Properties>
          <Name>ОткрытьШтрихкоды</Name>
          <Synonym/>
        </Properties>
      </Command>
    </ChildObjects>
  </Document>
</MetaDataObject>"#;
    assert_eq!(
        json(xml),
        concat!(
            r#"{"attributes":[{"name":"Контрагент","type":"СправочникСсылка.Контрагенты"}],"#,
            r#""commands":[{"name":"СчетаПокупателям","synonym":"Счета покупателям (заказ)"},"#,
            r#"{"name":"ОткрытьШтрихкоды"}],"dimensions":[],"resources":[],"tabular_sections":[]}"#
        )
    );
}

#[test]
fn enum_values_without_synonyms() {
    let xml = r#"<?xml version="1.0"?>
<MetaDataObject xmlns:v8="http://v8.1c.ru/8.3/data/core">
  <Enum uuid="root">
    <Properties><Name>ВедениеВзаиморасчетовПоДоговорам</Name></Properties>
    <ChildObjects>
      <EnumValue uuid="e1"><Properties><Name>ПоДоговоруВЦелом</Name></Properties></EnumValue>
      <EnumValue uuid="e2"><Properties><Name>ПоЗаказам</Name></Properties></EnumValue>
      <EnumValue uuid="e3"><Properties><Name>ПоСчетам</Name></Properties></EnumValue>
    </ChildObjects>
  </Enum>
</MetaDataObject>"#;
    assert_eq!(
        json(xml),
        concat!(
            r#"{"attributes":[],"dimensions":[],"#,
            r#""enum_values":["ПоДоговоруВЦелом","ПоЗаказам","ПоСчетам"],"#,
            r#""resources":[],"tabular_sections":[]}"#
        )
    );
    assert!(!parse(xml).is_empty());
}

#[test]
fn base_sections_are_always_present() {
    let xml = r#"<?xml version="1.0"?>
<MetaDataObject xmlns:v8="http://v8.1c.ru/8.3/data/core">
  <Catalog uuid="root">
    <Properties><Name>Контрагенты</Name></Properties>
    <ChildObjects>
      <Attribute uuid="a1"><Properties><Name>ИНН</Name>
        <Type><v8:Type>xs:string</v8:Type></Type>
      </Properties></Attribute>
    </ChildObjects>
  </Catalog>
</MetaDataObject>"#;
    assert_eq!(
        json(xml),
        concat!(
            r#"{"attributes":[{"name":"ИНН","type":"Строка"}],"#,
            r#""dimensions":[],"resources":[],"tabular_sections":[]}"#
        )
    );
    assert!(parse("<MetaDataObject/>").is_empty());
}

#[test]
fn posting_properties_of_document() {
    let xml = r#"<?xml version="1.0"?>
<MetaDataObject xmlns:v8="http://v8.1c.ru/8.3/data/core">
  <Document uuid="root">
    <Properties>
      <Name>РеализацияТоваровУслуг</Name>
      <Posting>Allow</Posting>
      <RealTimePosting>Deny</RealTimePosting>
      <RegisterRecordsDeletion>AutoDeleteOff</RegisterRecordsDeletion>
      <RegisterRecordsWritingOnPost>WriteSelected</RegisterRecordsWritingOnPost>
    </Properties>
    <ChildObjects>
      <Attribute uuid="a1"><Properties><Name>Контрагент</Name>
        <Type><v8:Type>cfg:CatalogRef.Контрагенты</v8:Type></Type>
      </Properties></Attribute>
    </ChildObjects>
  </Document>
</MetaDataObject>"#;
    assert_eq!(
        json(xml),
        concat!(
            r#"{"attributes":[{"name":"Контрагент","type":"СправочникСсылка.Контрагенты"}],"#,
            r#""dimensions":[],"posting":{"Posting":"Allow","RealTimePosting":"Deny","#,
            r#""RegisterRecordsDeletion":"AutoDeleteOff","#,
            r#""RegisterRecordsWritingOnPost":"WriteSelected"},"#,
            r#""resources":[],"tabular_sections":[]}"#
        )
    );
}

#[test]
fn chart_of_accounts_value_types_are_ext_dimensions() {
    let structure = parse(
        r#"<?xml version="1.0"?>
<MetaDataObject xmlns:v8="http://v8.1c.ru/8.1/data/core">
  <ChartOfAccounts uuid="c1">
    <Properties>
      <Name>Хозрасчетный</Name>
      <ExtDimensionTypes>ChartOfCharacteristicTypes.ВидыСубконтоХозрасчетные</ExtDimensionTypes>
      <MaxExtDimensionCount>3</MaxExtDimensionCount>
    </Properties>
    <ChildObjects>
      <AccountingFlag uuid="f1">
        <Properties>
          <Name>Количественный</Name>
          <Type><v8:Type>xs:boolean</v8:Type></Type>
        </Properties>
      </AccountingFlag>
      <AccountingFlag uuid="f2">
        <Properties>
          <Name>Валютный</Name>
          <Type><v8:Type>xs:boolean</v8:Type></Type>
        </Properties>
      </AccountingFlag>
    </ChildObjects>
  </ChartOfAccounts>
</MetaDataObject>"#,
    );
    assert_eq!(
        structure.value_types,
        ["ChartOfCharacteristicTypes.ВидыСубконтоХозрасчетные"]
    );
}

#[test]
fn task_addressing_has_its_own_section() {
    let xml = r#"<?xml version="1.0"?>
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
</MetaDataObject>"#;
    assert_eq!(
        json(xml),
        concat!(
            r#"{"addressing_attributes":[{"name":"Исполнитель","#,
            r#""type":"СправочникСсылка.Пользователи"}],"attributes":[],"dimensions":[],"#,
            r#""properties":{"Addressing":"InformationRegister.ИсполнителиЗадач","#,
            r#""CurrentPerformer":"SessionParameter.АвторизованныйПользователь","#,
            r#""MainAddressingAttribute":"Task.ЗадачаИсполнителя.AddressingAttribute.Исполнитель"},"#,
            r#""resources":[],"tabular_sections":[]}"#
        )
    );
}

#[test]
fn scheduled_job_keeps_method_and_restart() {
    let xml = r#"<?xml version="1.0"?>
<MetaDataObject>
  <ScheduledJob uuid="s1">
    <Properties>
      <Name>АвтоматическоеЗакрытиеМесяца</Name>
      <MethodName>CommonModule.ЗакрытиеМесяца.АвтоматическоеЗакрытиеМесяцаРегламентноеЗадание</MethodName>
      <Use>false</Use>
      <Predefined>false</Predefined>
      <RestartCountOnFailure>3</RestartCountOnFailure>
      <RestartIntervalOnFailure>10</RestartIntervalOnFailure>
    </Properties>
  </ScheduledJob>
</MetaDataObject>"#;
    assert_eq!(
        json(xml),
        concat!(
            r#"{"attributes":[],"dimensions":[],"properties":{"#,
            r#""MethodName":"CommonModule.ЗакрытиеМесяца.АвтоматическоеЗакрытиеМесяцаРегламентноеЗадание","#,
            r#""Predefined":"false","RestartCountOnFailure":"3","#,
            r#""RestartIntervalOnFailure":"10","Use":"false"},"resources":[],"tabular_sections":[]}"#
        )
    );
}

#[test]
fn constant_has_value_type() {
    let structure = parse(
        r#"<?xml version="1.0"?>
<MetaDataObject xmlns:v8="http://v8.1c.ru/8.1/data/core">
  <Constant uuid="c1">
    <Properties>
      <Name>ОсновнойТипЦеныПокупки</Name>
      <Type><v8:Type>cfg:CatalogRef.ТипыЦенНоменклатуры</v8:Type></Type>
    </Properties>
  </Constant>
</MetaDataObject>"#,
    );
    assert_eq!(
        structure.value_types,
        ["СправочникСсылка.ТипыЦенНоменклатуры"]
    );
}

#[test]
fn broken_file_keeps_what_was_read() {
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
    // Обрыв после первого реквизита.
    let end = full.find("</Attribute>").unwrap() + "</Attribute>".len();
    let cut = parse(&full[..end]);
    assert_eq!(
        cut.attributes,
        [field("Контрагент", "СправочникСсылка.Контрагенты")]
    );
    assert_eq!(
        cut.incomplete.as_deref(),
        Some("файл объекта оборван: не закрыто элементов — 3, поля после обрыва не прочитаны")
    );
    let wrong = parse(full.replace("</TabularSection>", "</Table>").as_str());
    assert_eq!(wrong.tabular_sections.len(), 1);
    let reason = wrong.incomplete.unwrap_or_default();
    assert!(
        reason.starts_with("ошибка разметки на позиции "),
        "{reason}"
    );
}

#[test]
fn tabular_section_keeps_its_own_synonym() {
    let label = |lang: &str, text: &str| {
        format!("<v8:item><v8:lang>{lang}</v8:lang><v8:content>{text}</v8:content></v8:item>")
    };
    let xml = format!(
        r#"<MetaDataObject xmlns:v8="v" xmlns:xr="x"><Document><Properties><Name>Заказ</Name>
        <Synonym>{}</Synonym></Properties><ChildObjects>
        <TabularSection><Properties><Name>Товары</Name><Synonym>{}{}</Synonym>
        <StandardAttributes><xr:StandardAttribute name="LineNumber"><xr:Synonym>{}</xr:Synonym>
        </xr:StandardAttribute></StandardAttributes></Properties><ChildObjects>
        <Attribute><Properties><Name>Цена</Name><Synonym>{}</Synonym></Properties></Attribute>
        </ChildObjects></TabularSection>
        <TabularSection><Properties><Name>Услуги</Name><Synonym/></Properties></TabularSection>
        </ChildObjects></Document></MetaDataObject>"#,
        label("ru", "Заказ клиента"),
        label("en", "Goods"),
        label("ru", "Товары и услуги"),
        label("ru", "Номер"),
        label("ru", "Цена продажи"),
    );
    let found = ci_bsl_meta::object_xml::parse(&xml);
    let tables = &found.tabular_sections;
    assert_eq!(tables[0].synonym.as_deref(), Some("Товары и услуги"));
    let price = tables[0].attributes[0].synonym.as_deref();
    assert_eq!(price, Some("Цена продажи"));
    assert_eq!(tables[1].synonym, None);
    let shown = found.to_json().to_text();
    assert_eq!(shown.matches("Товары и услуги").count(), 1);
}
