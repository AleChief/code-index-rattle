//! Описания `.mdo` и `Form.form`. Разметка и ожидания — из тестов `xml/edt_mdo.rs`.

use ci_bsl_parts::edt::{parse_form_handlers, parse_meta_type, parse_templates};

#[test]
fn form_handlers() {
    let handlers = parse_form_handlers(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<form:Form xmlns:form="http://g5.1c.ru/v8/dt/form" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <handlers><event>OnCreateAtServer</event><name>ПриСозданииНаСервере</name></handlers>
  <handlers><event>Selection</event><name>СписокВыбор</name></handlers>
  <action xsi:type="form:FormCommandHandlerContainer"><handler>НеБрать</handler></action>
</form:Form>"#,
    );
    let names: Vec<&str> = handlers.iter().map(|row| row.handler.as_str()).collect();
    // `<action><handler>` — привязка команды, а не событие.
    assert_eq!(names, ["ПриСозданииНаСервере", "СписокВыбор"]);
    assert!(handlers.iter().all(|row| row.element.is_none()));
}

#[test]
fn form_commands() {
    let handlers = parse_form_handlers(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<form:Form xmlns:form="http://g5.1c.ru/v8/dt/form" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <handlers><event>OnCreateAtServer</event><name>ПриСозданииНаСервере</name></handlers>
  <formCommands>
    <name>ЗаполнитьПоШаблону</name>
    <id>1</id>
    <use><common>true</common></use>
    <action xsi:type="form:FormCommandHandlerContainer">
      <handler><name>ЗаполнитьПоШаблонуОбработчик</name></handler>
    </action>
    <currentRowUse>DontUse</currentRowUse>
  </formCommands>
  <formCommands>
    <name>ПоказатьСводку</name>
    <id>2</id>
  </formCommands>
  <items xsi:type="form:Button">
    <name>КнопкаШаблон</name>
    <id>5</id>
    <commandName>Form.Command.ЗаполнитьПоШаблону</commandName>
  </items>
</form:Form>"#,
    );
    let command = handlers.iter().find(|row| row.is_command).unwrap();
    assert_eq!(command.event, "ЗаполнитьПоШаблону");
    assert_eq!(command.handler, "ЗаполнитьПоШаблонуОбработчик");
    assert_eq!(command.element, None);
    assert!(
        handlers
            .iter()
            .any(|row| !row.is_command && row.handler == "ПриСозданииНаСервере")
    );
    // Команда без процедуры привязки не даёт, имя кнопки командой не становится.
    assert_eq!(handlers.len(), 2);
}

#[test]
fn form_handlers_carry_the_owner() {
    let handlers = parse_form_handlers(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<form:Form xmlns:form="http://g5.1c.ru/v8/dt/form" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <items xsi:type="form:FormGroup">
    <name>ГруппаШапка</name>
    <items xsi:type="form:FormField">
      <name>Дата</name>
      <handlers><event>OnChange</event><name>ДатаПриИзменении</name></handlers>
      <extendedTooltip><name>ДатаПодсказка</name></extendedTooltip>
    </items>
  </items>
  <handlers><event>OnOpen</event><name>ПриОткрытии</name></handlers>
</form:Form>"#,
    );
    let owners: Vec<(&str, Option<&str>)> = handlers
        .iter()
        .map(|row| (row.handler.as_str(), row.element.as_deref()))
        .collect();
    assert_eq!(
        owners,
        [("ДатаПриИзменении", Some("Дата")), ("ПриОткрытии", None)]
    );
}

#[test]
fn templates() {
    let mdo = r#"<?xml version="1.0" encoding="UTF-8"?>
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
</mdclass:Report>"#;
    let found = parse_templates(mdo);
    let rows: Vec<(&str, &str, Option<&str>)> = found
        .iter()
        .map(|row| {
            (
                row.name.as_str(),
                row.template_type.as_str(),
                row.synonym.as_deref(),
            )
        })
        .collect();
    // Вид по умолчанию EDT не пишет: это табличный документ.
    assert_eq!(
        rows,
        [
            (
                "ОсновнаяСхемаКомпоновкиДанных",
                "DataCompositionSchema",
                Some("Основная схема компоновки данных")
            ),
            (
                "ПФ_MXL_РасчетныйЛисток",
                "SpreadsheetDocument",
                Some("Расчетный листок")
            ),
            ("БезСинонима", "SpreadsheetDocument", None),
        ]
    );
    assert_eq!(parse_meta_type(mdo).as_deref(), Some("Report"));
    let catalog = r#"<?xml version="1.0" encoding="UTF-8"?>
<mdclass:Catalog xmlns:mdclass="http://g5.1c.ru/v8/dt/metadata/mdclass" uuid="c">
  <name>Товары</name>
  <synonym><key>ru</key><value>Товары</value></synonym>
</mdclass:Catalog>"#;
    assert!(parse_templates(catalog).is_empty());
    assert_eq!(parse_meta_type(catalog).as_deref(), Some("Catalog"));
    assert_eq!(
        parse_meta_type("<a><attributes><name>x</name></attributes></a>"),
        None
    );
    // Вид берётся по последнему тегу верхнего уровня: так ведёт себя оригинал.
    assert_eq!(
        parse_meta_type("<Role><name>x</name></Role><y>").as_deref(),
        Some("y")
    );
}
