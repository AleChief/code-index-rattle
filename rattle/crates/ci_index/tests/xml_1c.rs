//! Тесты `parser/xml_1c.rs` оригинала и случаи, выверенные по его базе.

use ci_base::types::{ParseResult, empty_parse_result};

/// Не выгрузка 1С — пустой разбор, как у оригинала.
fn parse(source: &str) -> ParseResult {
    match ci_index::xml_1c::parse(source) {
        Some(result) => result,
        None => empty_parse_result(source),
    }
}

#[test]
fn test_parse_catalog_xml() {
    let source = r#"<?xml version="1.0" encoding="UTF-8"?>
<MetaDataObject xmlns="http://v8.1c.ru/8.3/MDClasses" xmlns:v8="http://v8.1c.ru/8.1/data/core">
<Catalog uuid="123">
    <Properties>
        <Name>Контрагенты</Name>
        <Synonym>
            <v8:item>
                <v8:lang>ru</v8:lang>
                <v8:content>Контрагенты</v8:content>
            </v8:item>
        </Synonym>
    </Properties>
    <ChildObjects>
        <Attribute uuid="a1">
            <Properties>
                <Name>ИНН</Name>
            </Properties>
        </Attribute>
        <Attribute uuid="a2">
            <Properties>
                <Name>КПП</Name>
            </Properties>
        </Attribute>
        <TabularSection uuid="t1">
            <Properties>
                <Name>КонтактнаяИнформация</Name>
            </Properties>
            <ChildObjects>
                <Attribute uuid="ta1">
                    <Properties>
                        <Name>Тип</Name>
                    </Properties>
                </Attribute>
            </ChildObjects>
        </TabularSection>
    </ChildObjects>
</Catalog>
</MetaDataObject>"#;
    let result = parse(source);

    // Объект метаданных
    assert!(
        result
            .classes
            .iter()
            .any(|c| c.name == "Контрагенты" && c.bases == Some("Catalog".to_string())),
        "Должен быть класс Контрагенты с базой Catalog, найдено: {:?}",
        result.classes
    );
    // Полнота списка типов: роль, определяемый тип, HTTP-сервис и общая
    // форма — такие же объекты конфигурации. До 0.51.0 их тип не значился
    // известным, файл оставался текстом и не имел ни символов, ни координат
    // (в УТ — 2 347 файлов ролей и 434 определяемых типа).
    for (kind, name) in [
        ("Role", "ЧтениеСделок"),
        ("DefinedType", "Адресат"),
        ("HTTPService", "ОбменДанными"),
        ("CommonForm", "ФормаНастроек"),
        ("StyleItem", "ЦветПросроченной"),
    ] {
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<MetaDataObject xmlns:v8="http://v8.1c.ru/8.1/data/core">
<{kind} uuid="u1">
    <Properties><Name>{name}</Name></Properties>
    <ChildObjects/>
</{kind}>
</MetaDataObject>"#
        );
        let res = parse(&xml);
        assert!(
            res.classes.iter().any(|c| c.name == name),
            "объект типа {} должен распознаваться, получено: {:?}",
            kind,
            res.classes
        );
    }

    // Реквизиты
    assert!(
        result.variables.iter().any(|v| v.name == "ИНН"),
        "Должен быть реквизит ИНН, найдено: {:?}",
        result.variables
    );
    assert!(
        result.variables.iter().any(|v| v.name == "КПП"),
        "Должен быть реквизит КПП, найдено: {:?}",
        result.variables
    );

    // Табличная часть
    assert!(
        result
            .classes
            .iter()
            .any(|c| c.name.contains("КонтактнаяИнформация")),
        "Должна быть табличная часть КонтактнаяИнформация, найдено: {:?}",
        result.classes
    );
}

/// Сущность внутри синонима приходит отдельным событием; docstring класса
/// должен содержать целую строку с сохранёнными пробелами.
#[test]
fn сущность_в_синониме_объекта_сохраняется() {
    let source = r#"<MetaDataObject xmlns:v8="v"><Catalog><Properties>
      <Name>Партнёры</Name><Synonym><v8:item><v8:lang>ru</v8:lang>
      <v8:content>Отдел &amp; Партнёры</v8:content></v8:item></Synonym>
    </Properties></Catalog></MetaDataObject>"#;
    let result = parse(source);
    assert_eq!(
        result.classes[0].docstring.as_deref(),
        Some("Отдел & Партнёры")
    );
}

/// Пустой синоним не занимает текст соседнего поля.
#[test]
fn empty_synonym_does_not_take_the_next_field() {
    let source = r#"<MetaDataObject xmlns:v8="v"><Catalog><Properties>
      <Name>Партнёры</Name><Synonym><v8:item><v8:lang>ru</v8:lang></v8:item></Synonym>
      <ObjectPresentation><v8:item><v8:lang>ru</v8:lang>
      <v8:content>Партнёр</v8:content></v8:item></ObjectPresentation>
    </Properties></Catalog></MetaDataObject>"#;
    assert_eq!(parse(source).classes[0].docstring, None);
}

#[test]
fn test_non_1c_xml_returns_empty() {
    let source = r#"<?xml version="1.0"?><root><item>test</item></root>"#;
    let result = parse(source);
    assert!(
        result.classes.is_empty(),
        "Обычный XML должен дать пустые классы"
    );
    assert!(
        result.variables.is_empty(),
        "Обычный XML должен дать пустые переменные"
    );
}

#[test]
fn test_parse_document_xml() {
    let source = r#"<?xml version="1.0" encoding="UTF-8"?>
<MetaDataObject xmlns="http://v8.1c.ru/8.3/MDClasses">
<Document uuid="d1">
    <Properties>
        <Name>РеализацияТоваров</Name>
    </Properties>
    <ChildObjects>
        <Attribute uuid="a1">
            <Properties><Name>Контрагент</Name></Properties>
        </Attribute>
    </ChildObjects>
</Document>
</MetaDataObject>"#;
    let result = parse(source);
    assert!(
        result
            .classes
            .iter()
            .any(|c| c.name == "РеализацияТоваров" && c.bases == Some("Document".to_string())),
        "Должен быть класс РеализацияТоваров с базой Document"
    );
    assert!(
        result.variables.iter().any(|v| v.name == "Контрагент"),
        "Должен быть реквизит Контрагент"
    );
}

#[test]
fn test_parse_information_register() {
    let source = r#"<?xml version="1.0" encoding="UTF-8"?>
<MetaDataObject xmlns="http://v8.1c.ru/8.3/MDClasses">
<InformationRegister uuid="ir1">
    <Properties>
        <Name>КурсыВалют</Name>
    </Properties>
    <ChildObjects>
        <Attribute uuid="a1">
            <Properties><Name>Курс</Name></Properties>
        </Attribute>
        <Attribute uuid="a2">
            <Properties><Name>Кратность</Name></Properties>
        </Attribute>
    </ChildObjects>
</InformationRegister>
</MetaDataObject>"#;
    let result = parse(source);
    assert!(
        result
            .classes
            .iter()
            .any(|c| c.name == "КурсыВалют" && c.bases == Some("InformationRegister".to_string())),
        "Должен быть класс КурсыВалют с базой InformationRegister"
    );
    assert!(result.variables.iter().any(|v| v.name == "Курс"));
    assert!(result.variables.iter().any(|v| v.name == "Кратность"));
}

#[test]
fn test_parse_common_module() {
    let source = r#"<?xml version="1.0" encoding="UTF-8"?>
<MetaDataObject xmlns="http://v8.1c.ru/8.3/MDClasses">
<CommonModule uuid="cm1">
    <Properties>
        <Name>ОбщегоНазначения</Name>
    </Properties>
</CommonModule>
</MetaDataObject>"#;
    let result = parse(source);
    assert!(
        result
            .classes
            .iter()
            .any(|c| c.name == "ОбщегоНазначения" && c.bases == Some("CommonModule".to_string())),
        "Должен быть класс ОбщегоНазначения с базой CommonModule"
    );
}

#[test]
fn test_tabular_section_attributes() {
    // Реквизиты внутри табличной части должны попасть в variables
    let source = r#"<?xml version="1.0" encoding="UTF-8"?>
<MetaDataObject xmlns="http://v8.1c.ru/8.3/MDClasses">
<Document uuid="d1">
    <Properties>
        <Name>ПоступлениеТоваров</Name>
    </Properties>
    <ChildObjects>
        <TabularSection uuid="ts1">
            <Properties>
                <Name>Товары</Name>
            </Properties>
            <ChildObjects>
                <Attribute uuid="ta1">
                    <Properties><Name>Номенклатура</Name></Properties>
                </Attribute>
                <Attribute uuid="ta2">
                    <Properties><Name>Количество</Name></Properties>
                </Attribute>
            </ChildObjects>
        </TabularSection>
    </ChildObjects>
</Document>
</MetaDataObject>"#;
    let result = parse(source);

    // Документ
    assert!(
        result
            .classes
            .iter()
            .any(|c| c.name == "ПоступлениеТоваров")
    );
    // Табличная часть
    assert!(result.classes.iter().any(|c| c.name.contains("Товары")));
    // Реквизиты табличной части
    assert!(result.variables.iter().any(|v| v.name == "Номенклатура"));
    assert!(result.variables.iter().any(|v| v.name == "Количество"));
}

/// P-1: в `line` должен лежать НОМЕР СТРОКИ, а не смещение в байтах.
/// Раньше туда шёл `reader.buffer_position()`, и у реквизитов появлялись
/// «строки» в десятки тысяч при файле в несколько сотен строк.
#[test]
fn test_line_numbers_are_lines_not_byte_offsets() {
    // Строки пронумерованы: 1 — объявление XML, 8 — <Attribute>, 11 — <TabularSection>.
    let source = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<MetaDataObject xmlns=\"http://v8.1c.ru/8.3/MDClasses\">\n\
<Catalog uuid=\"c1\">\n\
    <Properties>\n\
        <Name>Контрагенты</Name>\n\
    </Properties>\n\
    <ChildObjects>\n\
        <Attribute uuid=\"a1\">\n\
            <Properties><Name>ИНН</Name></Properties>\n\
        </Attribute>\n\
        <TabularSection uuid=\"t1\">\n\
            <Properties><Name>Контакты</Name></Properties>\n\
        </TabularSection>\n\
    </ChildObjects>\n\
</Catalog>\n\
</MetaDataObject>";
    let result = parse(source);
    let total = source.lines().count();

    let inn = result
        .variables
        .iter()
        .find(|v| v.name == "ИНН")
        .unwrap_or_else(|| panic!("реквизит ИНН не найден: {:?}", result.variables));
    assert_eq!(
        inn.line, 8,
        "ИНН объявлен на строке 8, получено {}",
        inn.line
    );

    let ts = result
        .classes
        .iter()
        .find(|c| c.name == "ТабличнаяЧасть.Контакты")
        .unwrap_or_else(|| panic!("табличная часть не найдена: {:?}", result.classes));
    assert_eq!(
        ts.line_start, 11,
        "табличная часть открыта на строке 11, получено {}",
        ts.line_start
    );

    // Ни один номер строки не должен выходить за пределы файла
    for v in &result.variables {
        assert!(
            v.line >= 1 && v.line <= total,
            "переменная {} вне файла ({} строк): строка {}",
            v.name,
            total,
            v.line
        );
    }
    for c in &result.classes {
        assert!(
            c.line_start >= 1 && c.line_start <= total && c.line_end <= total,
            "класс {} вне файла ({} строк): {}..{}",
            c.name,
            total,
            c.line_start,
            c.line_end
        );
    }
}

fn named(name_xml: &str) -> Vec<String> {
    let source = format!(
        "<MetaDataObject><Role><Properties><Name>{name_xml}</Name></Properties></Role></MetaDataObject>"
    );
    let mut names = Vec::new();
    for class in parse(&source).classes {
        names.push(class.name);
    }
    names
}

#[test]
fn entities_and_whitespace() {
    assert_eq!(named(" a\r\nb\rc "), ["a\nb\nc"]);
    assert_eq!(named("&#65;&#x42;&lt;&quot;"), ["AB<\""]);
    assert_eq!(named("&foo;&#0;&#x;&#X41;&;"), ["&foo;&#0;&#x;&#X41;&;"]);
    assert_eq!(
        named("&#1114112;&#99999999999;"),
        ["&#1114112;&#99999999999;"]
    );
    // CDATA и комментарий текста не дают, незакрытая ссылка обрывает разбор.
    assert_eq!(named("<![CDATA[x]]>y<!-- z -->"), ["y"]);
    assert_eq!(named("a & b").len(), 0);
}

/// Подпись объекта русская, даже если первой записана другая. Подпись
/// стандартного реквизита ей не достаётся.
#[test]
fn test_object_synonym_prefers_russian() {
    let label = |lang: &str, text: &str| {
        format!("<v8:item><v8:lang>{lang}</v8:lang><v8:content>{text}</v8:content></v8:item>")
    };
    let docstring = |labels: &str| {
        let source = format!(
            r#"<MetaDataObject xmlns:v8="v" xmlns:xr="x"><Catalog><Properties>
            <Name>Товары</Name><Synonym>{labels}</Synonym><StandardAttributes>
            <xr:StandardAttribute name="Code"><xr:Synonym>{}</xr:Synonym></xr:StandardAttribute>
            </StandardAttributes></Properties></Catalog></MetaDataObject>"#,
            label("ru", "Код"),
        );
        let result = parse(source.as_str());
        let object = &result.classes[0];
        (object.docstring.clone(), object.body.clone())
    };
    let found = |text: &str, other: &str| (Some(text.to_string()), other.to_string());
    let (en, ru, de) = (
        label("en", "Goods"),
        label("ru", "Товары и услуги"),
        label("de", "Waren"),
    );
    assert_eq!(
        docstring(&format!("{en}{ru}{de}")),
        found("Товары и услуги", "Goods\nWaren")
    );
    assert_eq!(docstring(&en), found("Goods", ""));
    assert_eq!(docstring(""), (None, String::new()));
}

/// Испорченная разметка обрывает разбор, но найденное до неё остаётся.
#[test]
fn broken_markup_keeps_what_was_found() {
    let start = "<MetaDataObject><Catalog><Properties><Name>А</Name></Properties>";
    for tail in [
        "</Properties>",
        "<a",
        "<!-- ",
        "<![CDATA[",
        "<?x",
        "<!x>",
        "<",
        "&",
        "<a b='>",
    ] {
        let result = parse(format!("{start}{tail}").as_str());
        assert_eq!(result.classes.len(), 1, "{tail}");
        assert_eq!(result.classes[0].name, "А");
    }
}

#[test]
fn random_damage_never_panics() {
    let mut random = common::Random(5);
    let source = "<?xml version=\"1.0\"?><!DOCTYPE a [<!ENTITY x \"]>\">]>\r\n<MetaDataObject><Catalog a='>'>\
<Properties><Name>Склад &amp; &#1055;</Name></Properties><Attribute><Properties><Name>ИНН</Name>\
</Properties></Attribute><Form/></Catalog></MetaDataObject>";
    let chars: Vec<char> = source.chars().collect();
    let marks = [
        '<', '>', '/', '&', ';', '!', '?', '-', '[', ']', '"', '\'', '#', 'x', ' ', 'Ж',
    ];
    for _ in 0..30_000 {
        let mut text = chars.clone();
        for _ in 0..1 + random.below(4) {
            let at = random.below(text.len());
            match random.below(3) {
                0 => text[at] = marks[random.below(marks.len())],
                1 => text.insert(at, marks[random.below(marks.len())]),
                _ => text.truncate(at + 1),
            }
        }
        let text: String = text.into_iter().collect();
        ci_index::xml_1c::parse(&text);
    }
}

mod common;
