//! `Form.xml` Конфигуратора. Разметка и ожидания — из тестов `xml/forms.rs`.

use ci_bsl_parts::events::form_event_to_russian;
use ci_bsl_parts::forms::{FormHandler, merge_handlers, parse_form_xml};

const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Form>
  <Properties>
    <Title><v8:item lang="ru"><v8:content>Форма документа</v8:content></v8:item></Title>
  </Properties>
  <Events>
    <Event name="ПриОткрытии">ПриОткрытии</Event>
    <Event name="ПередЗакрытием">ПередЗакрытиемОбработчик</Event>
    <Event name="ПриСозданииНаСервере">ПриСозданииНаСервере</Event>
  </Events>
</Form>
"#;

fn find<'a>(handlers: &'a [FormHandler], event: &str) -> &'a FormHandler {
    match handlers.iter().find(|handler| handler.event == event) {
        Some(handler) => handler,
        None => panic!("нет события {event}: {handlers:?}"),
    }
}

#[test]
fn handlers_of_the_form() {
    let handlers = parse_form_xml(SAMPLE).unwrap();
    // Текст заголовка (`<v8:content>`) обработчиком не становится.
    assert_eq!(handlers.len(), 3);
    assert_eq!(
        find(&handlers, "ПередЗакрытием").handler,
        "ПередЗакрытиемОбработчик"
    );
    assert!(
        !handlers
            .iter()
            .any(|handler| handler.handler.contains("Форма"))
    );
}

#[test]
fn entity_does_not_split_the_name() {
    let xml = r#"<Form><Events>
          <Event name="OnOpen">Открытие &amp; Проверка</Event>
        </Events></Form>"#;
    let handlers = parse_form_xml(xml).unwrap();
    assert_eq!(handlers.len(), 1);
    assert_eq!(handlers[0].handler, "Открытие & Проверка");
}

#[test]
fn owner_is_the_nearest_named_element() {
    let xml = r#"<?xml version="1.0"?>
<Form>
  <Events>
    <Event name="OnOpen">ПриОткрытии</Event>
  </Events>
  <ChildItems>
    <Page name="ГруппаТовары" id="18">
      <ChildItems>
        <InputField name="СуммаДокумента" id="1312">
          <ContextMenu name="СуммаДокументаКонтекстноеМеню" id="1313"/>
          <Events>
            <Event name="OnChange">СуммаДокументаПриИзменении</Event>
          </Events>
        </InputField>
      </ChildItems>
    </Page>
  </ChildItems>
</Form>
"#;
    let handlers = parse_form_xml(xml).unwrap();
    assert_eq!(handlers.len(), 2);
    assert_eq!(find(&handlers, "ПриОткрытии").element, None);
    // Само поле, а не страница-контейнер.
    assert_eq!(
        find(&handlers, "ПриИзменении").element.as_deref(),
        Some("СуммаДокумента")
    );
}

#[test]
fn form_commands() {
    let xml = r#"<?xml version="1.0"?>
<Form>
  <Commands>
    <Command name="ЗаполнитьПоШаблону" id="1">
      <Title><v8:item><v8:content>Заполнить по шаблону</v8:content></v8:item></Title>
      <Action>ЗаполнитьПоШаблонуОбработчик</Action>
      <CurrentRowUse>DontUse</CurrentRowUse>
    </Command>
    <Command name="Подтвердить" id="3">
      <Action>Подтвердить</Action>
    </Command>
  </Commands>
  <Events>
    <Event name="OnOpen">ПриОткрытии</Event>
  </Events>
</Form>"#;
    let handlers = parse_form_xml(xml).unwrap();
    assert_eq!(handlers.len(), 3);
    let command = find(&handlers, "ЗаполнитьПоШаблону");
    assert!(command.is_command);
    assert_eq!(command.handler, "ЗаполнитьПоШаблонуОбработчик");
    assert_eq!(command.element, None);
    assert!(
        !handlers
            .iter()
            .any(|handler| handler.handler == "Заполнить по шаблону")
    );
    let (json, _) = merge_handlers(vec![("f".to_string(), handlers)], false);
    assert_eq!(json.matches("\"kind\"").count(), 2);
    assert!(json.contains("\"kind\":\"command\""));
}

#[test]
fn events_are_translated() {
    let xml = r#"<?xml version="1.0"?>
<Form>
  <Events>
    <Event name="OnCreateAtServer">ПриСозданииНаСервере</Event>
    <Event name="БезымянноеСобытие">Обработчик</Event>
  </Events>
</Form>
"#;
    let handlers = parse_form_xml(xml).unwrap();
    assert_eq!(
        find(&handlers, "ПриСозданииНаСервере").handler,
        "ПриСозданииНаСервере"
    );
    // Неизвестное имя остаётся как есть.
    assert_eq!(find(&handlers, "БезымянноеСобытие").handler, "Обработчик");
    let component = "9cc34712-da5f-4faa-a653-343d2085fbe8";
    assert_eq!(form_event_to_russian(component), component);
    assert_eq!(
        form_event_to_russian("EditTextChange"),
        "ИзменениеТекстаРедактирования"
    );
    assert_eq!(
        form_event_to_russian("AdditionalDetailProcessing"),
        "ОбработкаДополнительнойРасшифровки"
    );
    assert_eq!(form_event_to_russian("Tuning"), "Регулирование");
}

fn handler(event: &str, handler: &str, element: Option<&str>) -> FormHandler {
    FormHandler {
        event: event.to_string(),
        handler: handler.to_string(),
        element: element.map(|name| name.to_string()),
        is_command: false,
    }
}

#[test]
fn columns_keep_the_original_key_order() {
    let list = vec![
        handler("OnOpen", "ПриОткрытии", None),
        handler("OnChange", "СуммаПриИзменении", Some("Сумма")),
    ];
    let (json, origins) = merge_handlers(vec![("a/Form.xml".to_string(), list)], false);
    assert_eq!(
        json,
        "[{\"event\":\"OnOpen\",\"handler\":\"ПриОткрытии\"},\
         {\"element\":\"Сумма\",\"event\":\"OnChange\",\"handler\":\"СуммаПриИзменении\"}]"
    );
    assert_eq!(origins, "[\"a/Form.xml\"]");
}

#[test]
fn empty_events_block() {
    let xml = r#"<?xml version="1.0"?>
<Form>
  <Events />
</Form>
"#;
    assert!(parse_form_xml(xml).unwrap().is_empty());
}

/// Тексты сняты с оригинала: `bsl-indexer index` на испорченных формах.
#[test]
fn errors_name_the_line() {
    for (xml, want) in [
        (
            "<Form>\n<Event name=\"OnOpen\">Open</Event>\n<ChildItems>",
            "Form XML, строка 3: missing closing tag for <ChildItems>",
        ),
        (
            "<Form>\n<<<<<<< HEAD\n</Form>",
            "Form XML, строка 2: invalid XML tag name",
        ),
        (
            "<Form>\n<A>\n</B>\n</Form>",
            "Form XML, строка 3: ill-formed document: expected `</A>`, but `</B>` was found",
        ),
        (
            "<Form>\n\n<Event name=\"x\"",
            "Form XML, строка 3: syntax error: tag not closed: `>` not found before end of input",
        ),
        (
            "<Form>\n<BaseForm>\n<A></A>\n",
            "Form XML, строка 1: ill-formed document: start tag not closed: `</BaseForm>` not found before end of input",
        ),
    ] {
        assert_eq!(parse_form_xml(xml).unwrap_err(), want, "{xml}");
    }
}

/// Разметка обычной формы: вложенные скобки, событие формы и событие элемента.
#[test]
fn ordinary_form_handlers_are_read_from_the_layout() {
    const HANDLER: &str = "e1692cc2-605b-4535-84dd-28440238746c";
    let one = |code: &str, name: &str| {
        format!("{{{code},{HANDLER},\r\n{{3,\"{name}\",\r\n{{1,\"{name}\",\r\n{{1,1}}}}}}}}")
    };
    let layout = format!(
        "{{27,{{1,{}}},{{2,{},{}}}}},{{0,{HANDLER}}}",
        one("70001", "ПриОткрытии"),
        one("47", "СписокПриВыводеСтроки"),
        one("70000", "ПроверитьПрава"),
    );
    let mut got = Vec::new();
    for handler in ci_bsl_parts::forms::parse_ordinary_form(&layout) {
        got.push(format!("{}: {}", handler.event, handler.handler));
    }
    assert_eq!(
        got,
        [
            "ПриОткрытии: ПриОткрытии",
            "событие элемента, код 47: СписокПриВыводеСтроки",
            "ПередОткрытием: ПроверитьПрава",
        ]
    );
}

/// Кнопки командной панели обычной формы: на месте кода события — идентификатор кнопки.
/// Запись взята из формы `bddRunner` проекта Vanessa-ADD.
#[test]
fn panel_buttons_of_an_ordinary_form_have_handlers() {
    const HANDLER: &str = "e1692cc2-605b-4535-84dd-28440238746c";
    const ID: &str = "d4472289-3ce7-43d3-a718-3c9c4c0d2a59";
    let entry = |code: &str, handler: &str, action: &str| {
        format!(
            "{{{code},{HANDLER},\r\n{{3,\"{handler}\",\r\n{{1,\"{action}\",\r\n{{1,1,\r\n\
             {{\"ru\",\"Начать запись\"}}\r\n}}}}}}}}"
        )
    };
    let button = format!("6,{ID},1");
    let layout = [
        entry(&button, "НачатьЗапись", "ДействиеЗаписи"),
        entry("0", "КнопкаНажатие", "КнопкаНажатие"),
        // Не запись о кнопке: короткий идентификатор, лишнее поле, не число.
        entry("6,d4472289,1", "Чужая", "Чужая"),
        entry(&format!("6,{ID},1,1"), "Чужая", "Чужая"),
        entry(&format!("a,{ID},1"), "Чужая", "Чужая"),
        // Имени нет: имя следующей записи к этой не относится.
        format!("{{0,{HANDLER}}}"),
        entry("70001", "ПриОткрытии", "ПриОткрытии"),
    ]
    .join(",");
    let mut got = Vec::new();
    for handler in ci_bsl_parts::forms::parse_ordinary_form(&layout) {
        got.push((handler.event, handler.handler, handler.is_command));
    }
    let want = [
        ("ДействиеЗаписи", "НачатьЗапись", true),
        ("событие элемента, код 0", "КнопкаНажатие", false),
        ("ПриОткрытии", "ПриОткрытии", false),
    ];
    assert_eq!(
        got,
        want.map(|row| (row.0.to_string(), row.1.to_string(), row.2))
    );
}
