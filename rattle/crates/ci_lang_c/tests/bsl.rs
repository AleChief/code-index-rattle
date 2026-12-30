//! BSL. Ожидания в `cases/*.txt` напечатаны оригинальным парсером
//! (`rattle/compare/ci_lang_c/expected.py`).

mod common;

use ci_base::types::ParseResult;
use common::check;

fn parse(source: &str) -> ParseResult {
    ci_lang_c::parse("bsl", source, "Module.bsl").expect("BSL поддержан")
}

fn callees(result: &ParseResult) -> Vec<&str> {
    let mut names = Vec::new();
    for call in &result.calls {
        names.push(call.callee.as_str());
    }
    names
}

fn names(result: &ParseResult) -> Vec<&str> {
    let mut names = Vec::new();
    for function in &result.functions {
        names.push(function.name.as_str());
    }
    names
}

#[test]
fn modules_match_the_original() {
    check(
        "bsl",
        "modules.bsl",
        include_str!("cases/modules.bsl"),
        include_str!("cases/modules.bsl.txt"),
    );
    check(
        "bsl",
        "english.bsl",
        include_str!("cases/english.bsl"),
        include_str!("cases/english.bsl.txt"),
    );
    check(
        "bsl",
        "extension.bsl",
        include_str!("cases/extension.bsl"),
        include_str!("cases/extension.bsl.txt"),
    );
    check(
        "bsl",
        "factories.bsl",
        include_str!("cases/factories.bsl"),
        include_str!("cases/factories.bsl.txt"),
    );
    check(
        "bsl",
        "quirks.bsl",
        include_str!("cases/quirks.bsl"),
        include_str!("cases/quirks.bsl.txt"),
    );
    check(
        "bsl",
        "comments.bsl",
        include_str!("cases/comments.bsl"),
        include_str!("cases/comments.bsl.txt"),
    );
    check(
        "bsl",
        "crlf.bsl",
        include_str!("cases/crlf.bsl"),
        include_str!("cases/crlf.bsl.txt"),
    );
}

/// Имена, строки и вызывающие: `Метод 1-3`.
fn spans(result: &ParseResult) -> Vec<String> {
    let mut spans = Vec::new();
    for f in &result.functions {
        spans.push(format!("{} {}-{}", f.name, f.line_start, f.line_end));
    }
    spans
}

/// `Попытка` без `Исключение`: оригинал теряет второй метод и все следующие.
#[test]
fn try_without_except_loses_nothing() {
    let result = parse(include_str!("cases/lost.bsl"));
    assert_eq!(
        spans(&result),
        [
            "Первая 1-3",
            "Вторая 5-9",
            "Третья 11-13",
            "Четвёртая 15-17"
        ]
    );
    let mut calls = Vec::new();
    for call in &result.calls {
        calls.push((call.caller.as_str(), call.callee.as_str()));
    }
    assert_eq!(calls, [("Первая", "А"), ("Вторая", "Б"), ("Третья", "В")]);
    assert_eq!(result.incomplete, None);
}

/// Незаконченный код внутри метода не задевает соседние.
#[test]
fn unfinished_method_keeps_its_neighbours() {
    let broken = [
        "\tПопытка\n\t\tБ();",
        "\tПопытка\n\t\tБ();\n\tИсключение",
        "\tЕсли Б() Тогда",
        "\tЕсли А",
        "\tДля Каждого А Из",
        "\tА = Б(1, (2;",
        "\tА = \"текст;",
        "\tА.",
        "\tА = Новый",
        "\tКонецЕсли;",
        "\tИсключение",
        "\tА = );",
        "#Если Сервер Тогда",
        "#КонецОбласти",
    ];
    for body in broken {
        let source = format!(
            "Процедура Первая()\nКонецПроцедуры\n\nФункция Вторая()\n{body}\nКонецФункции\n\nПроцедура Третья()\nКонецПроцедуры\n"
        );
        let result = parse(source.as_str());
        let end = 5 + body.split('\n').count();
        assert_eq!(
            spans(&result),
            [
                String::from("Первая 1-2"),
                format!("Вторая 4-{end}"),
                format!("Третья {}-{}", end + 2, end + 3)
            ],
            "{body}"
        );
        assert_eq!(result.incomplete, None, "{body}");
    }
}

/// Нет закрывающего слова либо оно чужое: метод кончается у следующего.
#[test]
fn unclosed_method_ends_at_the_next_header() {
    let result = parse("Процедура А()\n\tБ();\n\nФункция В()\n\tГ();\nКонецФункции\n");
    assert_eq!(names(&result), ["А", "В"]);
    assert_eq!(result.calls[0].caller, "А");
    assert_eq!(result.calls[1].caller, "В");
    let result = parse(
        "Процедура А()\n\tБ();\nКонецФункции\n\nФункция В()\nКонецФункции\n\nПроцедура Г()\n\tД();",
    );
    assert_eq!(spans(&result), ["А 1-3", "В 5-6", "Г 8-9"]);
    assert_eq!(result.calls[1].caller, "Г");
}

/// Метод, имя которого прочитать нельзя, назван в `missing`, а `line` — его строка.
#[test]
fn lost_method_is_named_with_its_line() {
    let result = parse(
        "Процедура А()\nКонецПроцедуры\n\nПроцедура Если()\nКонецПроцедуры\n\nФункция В()\nКонецФункции\n",
    );
    assert_eq!(names(&result), ["А", "В"]);
    let incomplete = result.incomplete.expect("метод потерян");
    assert_eq!(incomplete.line, Some(4));
    assert_eq!(incomplete.missing, ["Если"]);
}

/// Имя метода — то, что стоит перед скобкой. Без имени метода нет: параметр или
/// вызов из тела его не заменяют.
#[test]
fn name_is_read_from_the_header() {
    let headers = [
        ("Процедура 𐐀𐐨3(А)", None),
        ("Функция 漢字(А, Знач Б = 1)", None),
        ("Процедура (А)", None),
        ("Процедура ()", None),
        ("Процедура ?(А)", None),
        ("Процедура Если(А)", None),
        ("Процедура", None),
        ("Процедура 3(А)", Some("3")),
        ("Процедура 3Имя(А)", Some("3Имя")),
        ("Процедура +Имя(А)", Some("Имя")),
        ("Процедура Имя.Вторая(А)", Some("Вторая")),
        ("Процедура Имя Вторая(А)", Some("Вторая")),
        ("Процедура Имя 3(А)", Some("Имя")),
        ("Процедура 𐐀Имя(А)", Some("Имя")),
        ("Процедура\nИмя(А)", Some("Имя")),
        ("Процедура Имя\n(А)", Some("Имя")),
        ("Процедура Имя\nВторая(А)", Some("Вторая")),
        ("Процедура Имя", Some("Имя")),
        ("Процедура Имя;", Some("Имя")),
    ];
    for (header, name) in headers {
        let source = format!(
            "Процедура До()\nКонецПроцедуры\n{header}\n\tБ(А);\nКонецПроцедуры\nПроцедура После()\nКонецПроцедуры\n"
        );
        let mut expected = vec!["До"];
        expected.extend(name);
        expected.push("После");
        assert_eq!(names(&parse(source.as_str())), expected, "{header}");
    }
    let lost = parse("Процедура 𐐀𐐨3(А)\n\tБ(А);\nКонецПроцедуры\n");
    assert_eq!(callees(&lost), ["Б"]);
    assert_eq!(
        lost.incomplete.map(|issue| issue.missing),
        Some(vec!["𐐀𐐨3".to_string()])
    );
}

/// После выражения имена через точку — свойства его значения. Оригинал пишет
/// `Мой.П` или `П` и находит чужой общий модуль либо местную процедуру.
#[test]
fn method_of_an_expression_is_not_a_local_call() {
    let receivers = [
        "?(Б, В, Г)",
        "(Б + В)",
        "(Б)",
        "Новый Структура()",
        "Новый Структура(\"а\")",
        "Новый Структура",
        "Новый(\"Структура\")",
        "Б[1]",
        "Б.В[1]",
        "(Ждать Б)",
        "\"а\"",
        "'20200101'",
        "1",
        "Неопределено",
        "?(Б, В, Г)[1]",
        "Новый Структура()[1]",
    ];
    for receiver in receivers {
        for path in ["П", "Мой.П", "Мой.Ваш.П"] {
            let source = format!("Процедура О()\n\tА = {receiver}.{path}();\nКонецПроцедуры");
            assert_eq!(callees(&parse(source.as_str())), ["().П"], "{source}");
            let source = format!("Процедура О()\n\t{receiver}.{path}();\nКонецПроцедуры");
            assert_eq!(callees(&parse(source.as_str())), ["().П"], "{source}");
        }
    }
    let result =
        parse("Процедура О()\n\tА = Ждать Б().Мой.П();\n\tВ = Ждать Мой.П();\nКонецПроцедуры");
    assert_eq!(callees(&result), ["Б", "().П", "Мой.П"]);
    let result = parse("Процедура О()\n\tА = Б().Мой().П();\nКонецПроцедуры");
    assert_eq!(callees(&result), ["Б", "().Мой", "().П"]);
}

// Дальше — тесты из parser/bsl.rs оригинала.

#[test]
fn async_declarations() {
    let source = "&AtClient\nAsync Procedure AskUser() Export\n    Answer = Await DoQueryBoxAsync(\"Go?\");\nEndProcedure\n\nАсинх Функция ПолучитьДанные()\n    Возврат Ждать ЗагрузитьДанные();\nКонецФункции\n\nProcedure Sync()\n    Message(\"async\");\nEndProcedure";
    let result = parse(source);
    let mut methods = Vec::new();
    for f in &result.functions {
        methods.push((f.name.as_str(), f.is_async, f.docstring.as_deref()));
    }
    assert_eq!(
        methods,
        [
            ("AskUser", true, Some("procedure &AtClient export")),
            ("ПолучитьДанные", true, Some("function")),
            ("Sync", false, Some("procedure")),
        ]
    );
}

#[test]
fn calls_on_expressions_and_factories() {
    let result =
        parse("Процедура Тест()\n    Ф(1).Метод();\n    Массив[0].Другой();\nКонецПроцедуры");
    assert_eq!(callees(&result), ["Ф", "().Метод", "().Другой"]);
    let result = parse(
        "Процедура Тест()\n    Возврат Основные.ОбщийМодуль(\"Справка\").Открыть();\n    CommonModule(\"Help\").Open();\n    Query.Execute().Unload();\n    Основные.ОбщийМодуль(Имя).Другой();\nКонецПроцедуры",
    );
    assert_eq!(
        callees(&result),
        [
            "Основные.ОбщийМодуль",
            "().Основные.ОбщийМодуль(\"Справка\").Открыть",
            "CommonModule",
            "().CommonModule(\"Help\").Open",
            "Query.Execute",
            "().Unload",
            "Основные.ОбщийМодуль",
            "().Другой",
        ]
    );
}

#[test]
fn module_variables() {
    let result = parse("Перем А, Б;");
    assert_eq!(
        (
            result.variables[0].name.as_str(),
            result.variables[1].name.as_str()
        ),
        ("А", "Б")
    );
    let result = parse("Перем Г Экспорт;");
    assert_eq!(result.variables[0].value.as_deref(), Some("Экспорт"));
}

#[test]
fn directives_and_overrides() {
    let cases = [
        (
            "&Перед(\"ПриОткрытии\")\nПроцедура Х()\nКонецПроцедуры",
            Some("Перед"),
            Some("ПриОткрытии"),
            "procedure &Перед override:Перед(ПриОткрытии)",
        ),
        (
            "&Вместо(\"Данные\")\nФункция Х()\nКонецФункции",
            Some("Вместо"),
            Some("Данные"),
            "function &Вместо override:Вместо(Данные)",
        ),
        (
            "&НаСервере\nПроцедура Тест()\nКонецПроцедуры",
            None,
            None,
            "procedure &НаСервере",
        ),
        (
            "&НаКлиенте\r\n&НаКлиенте\r\nПроцедура А()\r\nКонецПроцедуры",
            None,
            None,
            "procedure &НаКлиенте",
        ),
        (
            "&AtServer\n\n// note\n&ATSERVER\nProcedure A() Export\nEndProcedure",
            None,
            None,
            "procedure &AtServer export",
        ),
        (
            "&НаКлиенте\n&Перед(\"ПриОткрытии\")\nПроцедура А()\nКонецПроцедуры",
            Some("Перед"),
            Some("ПриОткрытии"),
            "procedure &НаКлиенте &Перед override:Перед(ПриОткрытии)",
        ),
        (
            "&НаКлиенте\nПроцедура НаКлиенте()\nКонецПроцедуры",
            None,
            None,
            "procedure &НаКлиенте",
        ),
    ];
    for (source, kind, target, docstring) in cases {
        let result = parse(source);
        assert_eq!(result.functions.len(), 1, "{source}");
        let f = &result.functions[0];
        assert_eq!(f.override_type.as_deref(), kind, "{source}");
        assert_eq!(f.override_target.as_deref(), target, "{source}");
        assert_eq!(f.docstring.as_deref(), Some(docstring), "{source}");
        assert_eq!(f.return_type, None);
    }
}

#[test]
fn adjacent_literals_keep_method_spans() {
    let argument = "Функция Тест() Экспорт\n\tВозврат Ф(\"А,\"\n\"Б,\");\nКонецФункции\n\nФункция Следующая() Экспорт\n\tВозврат 1;\nКонецФункции";
    let conditional = "#Если Сервер Тогда\nФункция Тест()\n\tВозврат\n\"A\"\n\"B:All functions\"\n\"C:All windows\";\nКонецФункции\n\nФункция Следующая() Экспорт\n\tВозврат 1;\nКонецФункции\n#КонецЕсли";
    for (original, expected) in [
        (argument, [("Тест", 1, 4), ("Следующая", 6, 8)]),
        (conditional, [("Тест", 2, 7), ("Следующая", 9, 11)]),
    ] {
        for content in [original.to_string(), original.replace('\n', "\r\n")] {
            let result = parse(format!("\u{feff}{content}").as_str());
            let mut spans = Vec::new();
            for f in &result.functions {
                spans.push((f.name.as_str(), f.line_start, f.line_end));
            }
            assert_eq!(spans, expected);
        }
    }
}

#[test]
fn known_grammar_workarounds_are_not_incomplete() {
    for source in [
        "Процедура СчётаУчёта()\nКонецПроцедуры",
        "Процедура П()\n Попытка\n  А();\n Исключение\n  Если Б Тогда\n   ВызватьИсключение;\n  КонецЕсли;\n КонецПопытки;\nКонецПроцедуры",
        "Функция Ф(А)\n Возврат ?(А, 1, 2);\nКонецФункции",
        "Процедура П()\n С = \"Процедура Х()\";\n // Функция Y()\nКонецПроцедуры",
        "",
    ] {
        assert_eq!(parse(source).incomplete, None, "{source}");
    }
    assert_eq!(
        names(&parse("Процедура СчётаУчёта()\nКонецПроцедуры")),
        ["СчётаУчёта"]
    );
}

#[test]
fn extension_markers_inside_multiline_string() {
    let source = include_str!("cases/extension.bsl");
    let method = &source[source.find("&ИзменениеИКонтроль").expect("метод есть")..];
    for text in [
        method.to_string(),
        format!("#Если Сервер Тогда\r\n{method}\r\n#КонецЕсли"),
    ] {
        let result = parse(text.as_str());
        assert_eq!(result.functions.len(), 1);
        assert_eq!(
            result.functions[0].override_type.as_deref(),
            Some("ИзменениеИКонтроль")
        );
        assert_eq!(callees(&result), ["После"]);
    }
}

#[test]
fn binary_module_is_empty() {
    let result = parse("\u{0}\u{2}binary\u{0}image content");
    assert!(result.functions.is_empty() && result.calls.is_empty());
}

/// Расхождение с оригиналом (DIFFERENCES.md): грамматика не знает `#Использовать`
/// и аннотаций OneScript, порт их пропускает и разбирает остальное.
#[test]
fn onescript_directives_and_annotations() {
    let source = "#!/usr/bin/oscript\n#Использовать \"../lib\"\n#Использовать cmdline\n\n&Пластилин(\"Лог\")\nПерем Лог;\n\n&Завязь(\"А\") &НаборОпций(Имя = \"Б\")\nПроцедура ПриСозданииОбъекта(&Пластилин(\"А\") А, Б = 1) Экспорт\n  Лог.Записать(А);\nКонецПроцедуры\n";
    let result = parse(source);
    assert_eq!(names(&result), ["ПриСозданииОбъекта"]);
    assert_eq!(
        result.functions[0].args.as_deref(),
        Some("(&Пластилин(\"А\") А, Б = 1) Экспорт")
    );
    assert_eq!(callees(&result), ["Лог.Записать"]);
    assert_eq!(result.variables[0].name, "Лог");
    assert_eq!(result.incomplete, None);
}
