//! Объекты метаданных, схемы компоновки и модули: внутренние тесты оригинала,
//! выраженные через ответ инструмента.

mod support;

use ci_bsl_tools::{call, execute};
use ci_json::Json;
use ci_tools::Limits;
use support::Loader;

/// Поле `result` ответа; инструменты разбора модулей отвечают без него.
fn ask(build: &dyn Fn() -> Loader, tool: &str, args: &str) -> Json {
    let tables = build().finish("");
    let answer = execute(
        &tables.repo(),
        tool,
        &support::adopted(tool, &Json::parse(args).unwrap()),
        &Limits::standard(),
    )
    .unwrap();
    answer.get("result").unwrap_or(&answer).clone()
}

fn at<'a>(value: &'a Json, path: &str) -> &'a Json {
    let mut value = value;
    for key in path.split('.') {
        let next = match key.parse::<usize>() {
            Ok(place) => value.as_array().and_then(|items| items.get(place)),
            Err(_) => value.get(key),
        };
        value = next.unwrap_or_else(|| panic!("нет {key} ({path}) в {}", value.to_text()));
    }
    value
}

fn text<'a>(value: &'a Json, path: &str) -> &'a str {
    at(value, path).as_str().unwrap()
}

fn size(value: &Json, path: &str) -> usize {
    at(value, path).as_array().unwrap().len()
}

fn quote(text: &str) -> String {
    Json::text(text).to_text()
}

const OBJECTS: &str = "full_name meta_type name synonym synonyms_json attributes_json";

fn object(
    loader: &mut Loader,
    kind: &str,
    name: &str,
    synonym: &str,
    synonyms: &str,
    structure: &str,
) {
    let synonym = if synonym.is_empty() {
        "null".to_string()
    } else {
        quote(synonym)
    };
    let row = format!(
        r#"[["{kind}.{name}","{kind}","{name}",{synonym},{},{}]]"#,
        quote(synonyms),
        quote(structure)
    );
    loader.rows("metadata_objects", OBJECTS, &row);
}

// ── Имена ─────────────────────────────────────────────────────────────────

fn labelled() -> Loader {
    let mut loader = Loader::default();
    let add = &mut loader;
    object(
        add,
        "CommonModule",
        "ПодключаемоеОборудованиеРМКПовтИсп",
        "Подключаемое оборудование РМК",
        r#"{"en":"TM peripherals","ru":"Подключаемое оборудование РМК"}"#,
        "",
    );
    let same = r#"{"en":"Peripherals","ru":"Peripherals"}"#;
    object(add, "Catalog", "Периферия", "Peripherals", same, "");
    let many = r#"{"de":"Peripherie peripherals","en":"Peripherals","ru":"Многоязычный"}"#;
    object(add, "Catalog", "Мультиязычный", "Многоязычный", many, "");
    object(
        add,
        "Catalog",
        "ПериферийныеУстройства",
        "Периферийные устройства",
        "не json",
        "",
    );
    object(add, "Catalog", "БезПодписей", "", "", "");
    loader
}

/// Найденные объекты строками «имя: чем совпал».
fn matches(pattern: &str) -> Vec<String> {
    let args = format!(r#"{{"name_like":"{pattern}","names_only":true}}"#);
    let result = ask(&labelled, "get_object_structure", &args);
    let mut out = Vec::new();
    for row in at(&result, "results").as_array().unwrap() {
        out.push(format!(
            "{}: {}",
            text(row, "name"),
            at(row, "matched_by").to_text()
        ));
    }
    out.sort();
    out
}

#[test]
fn name_pattern_tells_what_matched() {
    let module = "ПодключаемоеОборудованиеРМКПовтИсп";
    assert_eq!(
        matches("TM peripherals"),
        [format!(r#"{module}: ["synonym:en"]"#)]
    );
    assert_eq!(
        matches("peripheral"),
        [
            r#"Мультиязычный: ["synonym:de","synonym:en"]"#.to_string(),
            // Подпись, равная основному синониму, второй метки не даёт.
            r#"Периферия: ["synonym"]"#.to_string(),
            format!(r#"{module}: ["synonym:en"]"#),
        ]
    );
    assert_eq!(
        matches("периферийн"),
        [r#"ПериферийныеУстройства: ["name","synonym"]"#]
    );
    assert!(matches("НетТакого").is_empty());
}

/// Набор репозиториев ограничивает числом объектов и поиск, и список; одиночный вызов —
/// только поиск.
#[test]
fn limit_works_only_for_a_set() {
    for (criterion, all) in [
        (r#""name_like":"периф""#, 2),
        (
            r#""full_names":["Catalog.Периферия",5,"Catalog.НетТакого"]"#,
            3,
        ),
    ] {
        for limit in 1..=4 {
            let args = format!(r#"{{{criterion},"names_only":true,"repo":"r","limit":{limit}"#);
            let alone = ask(&labelled, "get_object_structure", &format!("{args}}}"));
            let is_search = criterion.contains("name_like");
            let expected = if is_search { all.min(limit) } else { all };
            assert_eq!(size(&alone, "results"), expected, "{args}}}");
            let args = format!(r#"{args},"repos":["r"]}}"#);
            let in_set = ask(&labelled, "get_object_structure", &args);
            assert_eq!(size(&in_set, "results"), all.min(limit), "{args}");
            assert_eq!(at(&in_set, "truncated"), &Json::Bool(limit < all), "{args}");
        }
    }
    let args = r#"{"full_names":["Catalog.Периферия"],"limit":1}"#;
    let alone = ask(&labelled, "get_object_structure", args);
    assert!(alone.get("truncated").is_none());
}

/// Служебные поля нужны набору, чтобы поделить предел ответа; клиент их не видит.
#[test]
fn only_a_set_gets_service_fields() {
    let tables = labelled().finish("");
    for (repos, expected) in [("", false), (r#","repos":["r"]"#, true)] {
        let args = format!(r#"{{"full_name":"Catalog.Периферия"{repos}}}"#);
        let args = Json::parse(&args).unwrap();
        let limits = Limits::standard();
        let reply = call(&tables.repo(), "get_object_structure", &args, &limits).unwrap();
        let answer = Json::parse(&reply.text).unwrap();
        assert_eq!(answer.get("_meta").is_some(), expected, "{}", reply.text);
    }
}

#[test]
fn object_is_found_in_any_case_and_language() {
    for name in [
        "Catalog.Периферия",
        "catalog.ПЕРИФЕРИЯ",
        "Справочник.периферия",
        "Периферия",
    ] {
        let args = format!(r#"{{"full_name":"{name}"}}"#);
        let result = ask(&labelled, "get_object_structure", &args);
        assert_eq!(text(&result, "full_name"), "Catalog.Периферия", "{name}");
    }
    let result = ask(
        &labelled,
        "get_object_structure",
        r#"{"full_name":"Catalog.НетТакого"}"#,
    );
    assert!(result.get("error").is_some());
}

/// `_` в `LIKE` совпал бы с любым символом: чужие имена, стоящие раньше по алфавиту,
/// заняли бы все места подсказки.
#[test]
fn similar_names_take_the_underscore_literally() {
    let build = || {
        let mut loader = Loader::default();
        for n in 0..8 {
            object(&mut loader, "Document", &format!("АБ{n}Заказ"), "", "", "");
        }
        object(&mut loader, "Document", "АБ_Заказы", "", "", "");
        loader
    };
    for typo in ["Document.АБ_Заказ", "Catalog.АБ_Заказ"] {
        let result = ask(
            &build,
            "get_object_structure",
            &format!(r#"{{"full_name":"{typo}"}}"#),
        );
        let shown = result.to_text();
        assert!(shown.contains("АБ_Заказы"), "{shown}");
        assert!(!shown.contains("АБ0Заказ"), "{shown}");
    }
}

// ── get_object_structure ──────────────────────────────────────────────────

fn enumeration() -> Loader {
    let mut values = Vec::new();
    for n in 0..100 {
        values.push(format!(
            r#"{{"name":"Значение{n}","synonym":"Подпись {n}"}}"#
        ));
    }
    let structure = format!(
        r#"{{"enum_values":[{}],"attributes":[],"posting":{{"Posting":"Allow"}}}}"#,
        values.join(",")
    );
    let mut loader = Loader::default();
    object(&mut loader, "Enum", "Операции", "Операции", "", &structure);
    loader
}

#[test]
fn single_section_is_paged_by_bytes() {
    let ask = |offset: usize| {
        let args = format!(
            r#"{{"full_name":"Enum.Операции","sections":["enum_values"],"offset":{offset},"max_response_bytes":3000}}"#
        );
        ask(&enumeration, "get_object_structure", &args)
    };
    let first = ask(0);
    let shown = size(&first, "attributes.enum_values");
    assert!(shown > 0 && shown < 100);
    assert_eq!(at(&first, "enum_values_total").as_i64(), Some(100));
    assert_eq!(at(&first, "enum_values_has_more").as_bool(), Some(true));
    assert!(text(&first, "hint").contains(&format!("offset={shown}")));
    let last = ask(90);
    assert_eq!(size(&last, "attributes.enum_values"), 10);
    assert_eq!(at(&last, "enum_values_has_more").as_bool(), Some(false));
    assert!(last.get("hint").is_none());
}

#[test]
fn sections_and_names_only_narrow_the_answer() {
    let ask = |args: &str| ask(&enumeration, "get_object_structure", args);
    let one = ask(r#"{"full_name":"Enum.Операции","sections":["posting"]}"#);
    assert_eq!(at(&one, "attributes").as_object().unwrap().len(), 1);
    assert_eq!(text(&one, "attributes.posting.Posting"), "Allow");
    // Пустой список — все секции.
    let all = ask(r#"{"full_name":"Enum.Операции","sections":[]}"#);
    assert_eq!(size(&all, "attributes.enum_values"), 100);
    let names = ask(r#"{"full_name":"Enum.Операции","names_only":true}"#);
    assert_eq!(text(&names, "synonym"), "Операции");
    assert!(names.get("attributes").is_none() && names.get("counts").is_none());
}

// ── Формы ─────────────────────────────────────────────────────────────────

fn handlers(count: usize, element: &str) -> String {
    let mut out = Vec::new();
    for n in 0..count {
        out.push(format!(
            r#"{{"event":"Событие{n}","handler":"Обработчик{n}","element":"{element}"}}"#
        ));
    }
    out.join(",")
}

fn forms(first: usize, second: usize) -> Loader {
    let mut loader = Loader::default();
    let rows = format!(
        r#"[["Documents.Реализация","ФормаСписка",{}],["Documents.Реализация","ФормаДокумента",{}]]"#,
        quote(&format!("[{}]", handlers(first, "Список"))),
        quote(&format!(
            "[{},{}]",
            handlers(second, "Товары"),
            handlers(3, "Итог")
        ))
    );
    loader.rows(
        "metadata_forms",
        "owner_full_name form_name handlers_json",
        &rows,
    );
    loader
}

#[test]
fn handlers_fold_to_counts_when_they_do_not_fit() {
    let whole = ask(
        &|| forms(2, 5),
        "get_form_handlers",
        r#"{"owner_full_name":"Documents.Реализация"}"#,
    );
    assert_eq!(at(&whole, "handlers_included").as_bool(), Some(true));
    assert_eq!(at(&whole, "handlers_total").as_i64(), Some(10));
    assert!(whole.get("hint").is_none());

    let args = r#"{"owner_full_name":"Documents.Реализация","max_response_bytes":900}"#;
    let folded = ask(&|| forms(2, 40), "get_form_handlers", args);
    assert_eq!(at(&folded, "handlers_included").as_bool(), Some(false));
    let counts: Vec<i64> = at(&folded, "forms")
        .as_array()
        .unwrap()
        .iter()
        .map(|form| at(form, "handlers_count").as_i64().unwrap())
        .collect();
    assert!(counts.contains(&43) && counts.contains(&2));
    // Подсказка ведёт к самой крупной форме.
    assert!(text(&folded, "hint").contains("form_name='ФормаДокумента'"));

    let args = r#"{"owner_full_name":"Documents.Реализация","form_name":"ФормаДокумента","max_response_bytes":900}"#;
    let one = ask(&|| forms(2, 40), "get_form_handlers", args);
    assert_eq!(at(&one, "handlers_by_element.Товары").as_i64(), Some(40));
    assert!(one.get("handlers").is_none());
    assert!(text(&one, "hint").contains("element='Товары'"));

    let args = r#"{"owner_full_name":"Documents.Реализация","form_name":"ФормаДокумента","element":"Итог"}"#;
    let filtered = ask(&|| forms(2, 5), "get_form_handlers", args);
    assert_eq!(at(&filtered, "handlers_total").as_i64(), Some(8));
    assert_eq!(size(&filtered, "handlers"), 3);
}

// ── get_dcs_schema ────────────────────────────────────────────────────────

const TEMPLATE: &str = "Report.Запасы.Template.Схема";

/// Схема с наборами «имя|вид|номер родителя|вложенная схема».
fn schema(nested: &str, sets: &[(&str, &str, usize, &str)]) -> Loader {
    let mut loader = Loader::default();
    let row = format!(
        r#"[["{TEMPLATE}","Report.Запасы","Схема","[{{\"name\":\"П\"}}]",1,{},{}]]"#,
        sets.len(),
        quote(nested)
    );
    let columns = "template_full_name owner_full_name title parameters_json parameters_count data_sets_count nested_schemas_json";
    loader.rows("dcs_schemas", columns, &row);
    let mut id = 0;
    for (name, kind, parent, inner) in sets {
        id += 1;
        let parent_id = if *parent == 0 {
            "null".to_string()
        } else {
            parent.to_string()
        };
        let parent_set = if *parent == 0 {
            ""
        } else {
            sets[*parent - 1].0
        };
        let row = format!(
            r#"[[{id},"{TEMPLATE}","{name}","{kind}","ВЫБРАТЬ {id}","[{{\"name\":\"Поле\"}}]","{parent_set}",{parent_id},"{inner}"]]"#
        );
        let columns = "id template_full_name data_set_name kind query_text fields_json parent_set parent_id nested_schema";
        loader.rows("dcs_datasets", columns, &row);
    }
    loader
}

/// Наборы с вложенными: `имя(…)`.
fn outline(sets: &Json) -> String {
    let mut out = Vec::new();
    for set in sets.as_array().unwrap() {
        let name = text(set, "name").to_string();
        out.push(match set.get("items") {
            Some(items) => format!("{name}({})", outline(items)),
            None => name,
        });
    }
    out.join(" ")
}

#[test]
fn unions_keep_their_own_sets() {
    for (sets, expected) in [
        // Объединения с одним именем.
        (
            vec![
                ("Общий", "union", 0, ""),
                ("Первый", "query", 1, ""),
                ("Общий", "union", 0, ""),
                ("Второй", "query", 3, ""),
            ],
            "Общий(Первый) Общий(Второй)",
        ),
        // Вложенный набор назван как само объединение (типовой Report.Запасы).
        (
            vec![
                ("Н3", "union", 0, ""),
                ("Н1", "query", 1, ""),
                ("Н3", "query", 1, ""),
                ("Н2", "query", 0, ""),
            ],
            "Н3(Н1 Н3) Н2",
        ),
        (
            vec![
                ("О", "union", 0, ""),
                ("Вн", "union", 1, ""),
                ("А", "query", 2, ""),
                ("Б", "query", 1, ""),
            ],
            "О(Вн(А) Б)",
        ),
    ] {
        let build = || schema("", &sets);
        let result = ask(
            &build,
            "get_dcs_schema",
            &format!(r#"{{"full_name":"{TEMPLATE}"}}"#),
        );
        assert_eq!(outline(at(&result, "schemas.0.data_sets")), expected);
    }
}

#[test]
fn nested_schemas_keep_their_own_sets() {
    let nested = r#"[{"name":"Первая","title":"Первая схема","schema":{"templates_count":0,
        "parameters":[{"name":"П1"}],"nested_schemas":[{"name":"Глубокая","schema":{"templates_count":0}}]}},
        {"name":"Вторая","schema":{"templates_count":0}}]"#;
    let sets = [
        ("Корень", "query", 0, ""),
        ("Н", "query", 0, "Первая"),
        ("Н", "query", 0, "Первая.Глубокая"),
        ("Н", "query", 0, "Вторая"),
    ];
    let build = || schema(nested, &sets);
    let result = ask(
        &build,
        "get_dcs_schema",
        &format!(r#"{{"full_name":"{TEMPLATE}"}}"#),
    );
    assert_eq!(outline(at(&result, "schemas.0.data_sets")), "Корень");
    let inner = at(&result, "schemas.0.nested_schemas");
    assert_eq!(text(inner, "0.path"), "Первая");
    assert_eq!(text(inner, "0.data_sets.0.query"), "ВЫБРАТЬ 2");
    assert_eq!(text(inner, "0.parameters.0.name"), "П1");
    assert_eq!(text(inner, "0.nested_schemas.0.path"), "Первая.Глубокая");
    assert_eq!(
        text(inner, "0.nested_schemas.0.data_sets.0.query"),
        "ВЫБРАТЬ 3"
    );
    assert_eq!(text(inner, "1.data_sets.0.query"), "ВЫБРАТЬ 4");
    // Отбор секций действует и внутри.
    let args = format!(r#"{{"full_name":"{TEMPLATE}","sections":["variants","nested_schemas"]}}"#);
    let result = ask(&build, "get_dcs_schema", &args);
    let first = at(&result, "schemas.0.nested_schemas.0");
    assert!(first.get("data_sets").is_none() && first.get("parameters").is_none());
    assert_eq!(at(first, "data_sets_count").as_i64(), Some(1));
}

#[test]
fn schema_name_is_accepted_under_every_key() {
    let build = || schema("", &[("Н", "query", 0, "")]);
    for key in ["full_name", "object", "name", "template"] {
        let result = ask(
            &build,
            "get_dcs_schema",
            &format!(r#"{{"{key}":"{TEMPLATE}"}}"#),
        );
        assert_eq!(
            text(&result, "schemas.0.template_full_name"),
            TEMPLATE,
            "{key}"
        );
    }
    for args in ["{}", r#"{"object":"   "}"#] {
        assert!(ask(&build, "get_dcs_schema", args).get("error").is_some());
    }
}

/// Урезание бережёт имена и счётчики.
#[test]
fn shrunk_schema_keeps_its_identity() {
    let build = || schema("", &[("Н", "query", 0, "")]);
    let args = format!(r#"{{"full_name":"{TEMPLATE}","max_response_bytes":1}}"#);
    let result = ask(&build, "get_dcs_schema", &args);
    assert_eq!(text(&result, "schemas.0.template_full_name"), TEMPLATE);
    assert_eq!(text(&result, "schemas.0.owner"), "Report.Запасы");
    assert_eq!(at(&result, "schemas.0.parameters_count").as_i64(), Some(1));
    assert_eq!(
        at(&result, "schemas.0.parameters_omitted").as_bool(),
        Some(true)
    );
    assert!(result.to_text().contains("max_response_bytes="));
}

// ── Модули ────────────────────────────────────────────────────────────────

const MODULE: &str = "base/Documents/X/Ext/ObjectModule.bsl";

fn module() -> Loader {
    let mut loader = Loader::default();
    let source = "Процедура Тест()\n\tВызываемая();\nКонецПроцедуры\n";
    loader.rows(
        "files",
        "id path language lines_total",
        &format!(r#"[[1,"{MODULE}","bsl",3]]"#),
    );
    loader.rows(
        "file_contents",
        "file_id content_blob",
        &format!("[[1,{}]]", quote(source)),
    );
    loader.rows(
        "functions",
        "file_id name line_start line_end",
        r#"[[1,"Тест",1,3]]"#,
    );
    loader.rows(
        "calls",
        "file_id caller callee line",
        r#"[[1,"Тест","Вызываемая",2]]"#,
    );
    loader
}

#[test]
fn line_outside_of_the_module_is_reported() {
    for line in [0, 1, 3, 4, 500] {
        let args = format!(r#"{{"path":"{MODULE}","line":{line}}}"#);
        let result = ask(&module, "get_line_context", &args);
        let is_inside = line == 1 || line == 3;
        assert_eq!(at(&result, "line_found").as_bool(), Some(is_inside));
        if is_inside {
            assert_eq!(text(&result, "procedure.name"), "Тест");
        } else {
            assert_eq!(at(&result, "lines_total").as_i64(), Some(3));
            assert!(text(&result, "hint").contains("всего их 3"));
        }
    }
}

#[test]
fn call_sites_come_from_the_recorded_calls() {
    let result = ask(&module, "query_call_sites", r#"{"callee":"Вызываемая"}"#);
    let sites = result.to_text();
    assert!(sites.contains(MODULE) && sites.contains("Тест"), "{sites}");
    let result = ask(
        &module,
        "query_call_sites",
        r#"{"callee":"НетТакогоВызова"}"#,
    );
    assert!(!result.to_text().contains(MODULE));
}

/// За концом списка файлов вызовов нет, но сколько всего кандидатов, ответ говорит.
#[test]
fn candidates_are_counted_past_their_end() {
    for (skip, scanned) in [(0, 1), (1, 0), (1000, 0)] {
        let args = format!(r#"{{"callee":"Вызываемая","files_offset":{skip}}}"#);
        let result = ask(&module, "query_call_sites", &args);
        assert_eq!(at(&result, "files_candidates").as_i64(), Some(1), "{skip}");
        assert_eq!(at(&result, "files_scanned").as_i64(), Some(scanned));
        assert_eq!(at(&result, "count").as_i64(), Some(scanned), "{skip}");
    }
}

/// Ни один аргумент не роняет ни один инструмент, и ответ — всегда разбираемый JSON.
#[test]
fn odd_arguments_never_panic() {
    let values = [
        "null",
        "true",
        "0",
        "-1",
        "1.5",
        "1e300",
        "9223372036854775807",
        "-9223372036854775808",
        "18446744073709551615",
        r#""""#,
        r#"" ""#,
        "[]",
        "{}",
        r#"[1,null,"a",[]]"#,
        r#""%""#,
        r#"".""#,
        r#""Catalog.""#,
        r#""ё\u0301\u0000""#,
        r#""𝟘.𝟙""#,
        r#""::""#,
    ];
    let keys = [
        "object",
        "full_name",
        "full_names",
        "name_like",
        "from",
        "to",
        "max_depth",
        "depth",
        "limit",
        "offset",
        "max_response_bytes",
        "sections",
        "section",
        "role",
        "query",
        "callee",
        "caller",
        "path",
        "line",
        "name",
        "writes_offset",
        "direction",
        "event",
        "source",
        "owner_full_name",
        "form_name",
        "element",
        "min_depth",
        "expand",
        "handler_module",
        "through_defined_types",
    ];
    let mut loader = module();
    object(
        &mut loader,
        "Catalog",
        "Периферия",
        "",
        "",
        r#"{"attributes":[{"name":"А"}]}"#,
    );
    let tables = loader.finish("");
    for spec in ci_bsl_tools::specs() {
        for value in values {
            // Все параметры разом и каждый поодиночке рядом с настоящим именем.
            let all: Vec<String> = keys
                .iter()
                .map(|key| format!(r#""{key}":{value}"#))
                .collect();
            let mut requests = vec![format!("{{{}}}", all.join(",")), value.to_string()];
            for key in keys {
                requests.push(format!(
                    r#"{{"object":"Catalog.Периферия","full_name":"Catalog.Периферия","from":"Catalog.Периферия","to":"Catalog.Б","query":"а","callee":"Вызываемая","path":"{MODULE}","name":"Тест","line":2,"owner_full_name":"Catalogs.П","{key}":{value}}}"#
                ));
            }
            for request in requests {
                let answer = execute(
                    &tables.repo(),
                    spec.name,
                    &Json::parse(&request).unwrap(),
                    &Limits::standard(),
                )
                .unwrap();
                assert!(
                    Json::parse(&answer.to_text()).is_ok(),
                    "{} {request}",
                    spec.name
                );
            }
        }
    }
}

/// Индекс разбирает модуль вместе с меткой порядка байт и не узнаёт `#Удаление` в первой
/// строке; место вызова ищется уже в тексте без метки, где удалённого кода нет.
#[test]
fn deleted_first_lines_have_no_call_sites() {
    for (source, expected) in [
        (
            "\u{feff}#Удаление\nА();\n#КонецУдаления\nБ();\n",
            r#"["Б"]"#,
        ),
        (
            "\u{feff}#Удаление\nА();\n#КонецУдаления\nПроцедура П()\nБ();\nКонецПроцедуры\n",
            r#"["Б"]"#,
        ),
        (
            "\u{feff}#Если Сервер Тогда\nА();\n#КонецЕсли\nБ();\n",
            r#"["А","Б"]"#,
        ),
        ("\u{feff}А();\nБ();\n", r#"["А","Б"]"#),
    ] {
        let build = || {
            let mut loader = Loader::default();
            let files = format!(r#"[[1,"{MODULE}","bsl"]]"#);
            loader.rows("files", "id path language", &files);
            let contents = format!("[[1,{}]]", quote(source));
            loader.rows("file_contents", "file_id content_blob", &contents);
            // Вызовы записаны такими, какими их видит индексатор.
            for call in ci_lang_c::parse("bsl", source, MODULE).unwrap().calls {
                let (caller, callee) = (quote(&call.caller), quote(&call.callee));
                let row = format!("[[1,{caller},{callee},{}]]", call.line);
                loader.rows("calls", "file_id caller callee line", &row);
            }
            loader
        };
        let args = format!(r#"{{"path":"{MODULE}"}}"#);
        let sites = ask(&build, "query_call_sites", &args);
        let mut found = Vec::new();
        for site in at(&sites, "calls").as_array().unwrap() {
            found.push(Json::text(text(site, "callee")));
        }
        assert_eq!(Json::Array(found).to_text(), expected, "{source}");
    }
}
