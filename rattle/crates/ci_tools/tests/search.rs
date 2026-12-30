//! Поиск по именам и словам: случаи из `storage/mod.rs` и `mcp/tools.rs` оригинала.

mod common;

use ci_base::index::{FileEntry, Index};
use ci_base::types::{ParsedFunction, ParsedVariable};
use common::*;

fn function(name: &str, docstring: Option<&str>, body: &str) -> ParsedFunction {
    ParsedFunction {
        name: name.to_string(),
        line_start: 1,
        line_end: 1,
        docstring: docstring.map(|text| text.to_string()),
        body: body.to_string(),
        ..ParsedFunction::default()
    }
}

fn file_of(path: &str, function: ParsedFunction) -> FileEntry {
    let mut file = code(path, "python", "");
    file.parsed.functions.push(function);
    file
}

/// 150 соседей, у которых `name` стоит в теле дважды, и `defs` определений самого
/// имени: по одной релевантности определения в первые места не попадают.
fn crowd(name: &str, defs: usize) -> Index {
    let mut files = Vec::new();
    for i in 0..150 {
        let body = format!(
            "Процедура {name}Обработчик{i}()\n    {name}();\n    {name}();\nКонецПроцедуры"
        );
        let neighbour = format!("{name}Обработчик{i}");
        let path = format!("src/{name}Соседи{i}.bsl");
        files.push(file_of(
            path.as_str(),
            function(neighbour.as_str(), None, body.as_str()),
        ));
    }
    for i in 0..defs {
        let body = format!("def {name}(x, y):\n    return x + y");
        let path = format!("src/я{name}{i}.bsl");
        files.push(file_of(path.as_str(), function(name, None, body.as_str())));
    }
    index(files)
}

fn names(index: &Index, tool: &str, args: &str) -> Vec<String> {
    column(&ask(index, tool, args), "result", "name")
}

#[test]
fn exact_function_name_goes_first() {
    let index = crowd("Отключить", 3);
    for query in ["Отключить", "отключить", "ОТКЛЮЧИТЬ"] {
        let args = format!(r#"{{"query":"{query}","limit":5}}"#);
        let found = names(&index, "search_function", args.as_str());
        assert_eq!(found.len(), 5, "{query}");
        assert_eq!(found[..3], ["Отключить"; 3], "{query}: {found:?}");
        assert!(!found[3..].contains(&"Отключить".to_string()), "{query}");
    }
    // Предел больше числа совпадений: каждая функция ровно раз.
    let all = ask(
        &index,
        "search_function",
        r#"{"query":"отключить","limit":500}"#,
    );
    let mut paths = column(&all, "result", "file_path");
    assert_eq!(paths.len(), 153);
    paths.sort();
    paths.dedup();
    assert_eq!(paths.len(), 153);
    let args = r#"{"query":"Отключить","limit":5,"language":"bsl"}"#;
    assert!(names(&index, "search_function", args).is_empty());
}

#[test]
fn exact_name_is_found_beyond_the_prefetch() {
    let index = crowd("Отключить", 1);
    let args = r#"{"query":"Отключить","limit":1,"path_glob":"src/я*"}"#;
    let answer = ask(&index, "search_function", args);
    assert_eq!(column(&answer, "result", "name"), ["Отключить"]);
}

#[test]
fn exact_name_with_underscore_and_combining_marks() {
    // Разбор на слова режет имя с `_` на два слова, а запрос — всё равно одно имя.
    let index = crowd("Получить_Данные", 1);
    let args = r#"{"query":"получить_данные","limit":5}"#;
    let found = names(&index, "search_function", args);
    assert_eq!(found[0], "Получить_Данные");
    for (stored, query) in [
        ("Cafe\u{301}", "café"),
        ("Настрои\u{306}ка", "НАСТРОИ\u{306}КА"),
    ] {
        let index = crowd(stored, 1);
        let args = format!(r#"{{"query":"{query}","limit":5}}"#);
        let found = names(&index, "search_function", args.as_str());
        assert_eq!(found[0], stored, "{query}: {found:?}");
    }
}

#[test]
fn exact_class_name_goes_first() {
    let classes = [
        ("SectionCatalogs", 1),
        ("SectionProduction", 2),
        ("SectionWarehouse", 3),
        ("Section", 4),
    ];
    let mut file = with_classes(code("src/types.py", "python", ""), &classes);
    for class in &mut file.parsed.classes {
        class.docstring = Some("Master data panel".to_string());
        class.body = String::new();
    }
    let index = index(vec![file]);
    for args in [
        r#"{"query":"section","limit":3}"#,
        r#"{"query":"section","limit":3,"language":"python"}"#,
    ] {
        let found = names(&index, "search_class", args);
        assert_eq!(found[0], "Section", "{found:?}");
        assert_eq!(found.len(), 3);
    }
}

#[test]
fn words_are_joined_by_or() {
    let price = function(
        "РассчитатьЦенуПродажи",
        Some("Расчёт цены продажи для реализации товаров"),
        "// цены продажи\nПроцедура РассчитатьЦенуПродажи() КонецПроцедуры",
    );
    let cache = function(
        "ОчиститьКэш",
        Some("Очистка кэша"),
        "Процедура ОчиститьКэш() КонецПроцедуры",
    );
    let dashes = function(
        "use_tree_sitter",
        Some("Использует tree-sitter-python для разбора"),
        "def use_tree_sitter(): pass",
    );
    let index = index(vec![
        file_of("a.bsl", price),
        file_of("b.bsl", cache),
        file_of("c.py", dashes),
    ]);
    let args = r#"{"query":"цены продажи реализация"}"#;
    assert_eq!(
        names(&index, "search_function", args),
        ["РассчитатьЦенуПродажи"]
    );
    // Дефис — разделитель слов, а не оператор запроса.
    let args = r#"{"query":"tree-sitter-python"}"#;
    assert_eq!(names(&index, "search_function", args), ["use_tree_sitter"]);
}

#[test]
fn get_function_ignores_case_and_normal_form() {
    let mut files = vec![with_functions(
        code("src/Module.bsl", "bsl", ""),
        &[
            ("ПолучитьОперацииWS_IBS_MATRECTRANS", 1),
            ("Первый", 2),
            ("Второи\u{306}", 3),
        ],
    )];
    for i in 0..5 {
        let path = format!("src/Модуль{i}.bsl");
        files.push(with_functions(
            code(path.as_str(), "bsl", ""),
            &[("Отключить", 1)],
        ));
    }
    let index = index(files);
    for (query, wanted, total) in [
        (
            "получитьоперацииws_ibs_matrectrans",
            "ПолучитьОперацииWS_IBS_MATRECTRANS",
            1,
        ),
        ("отключить", "Отключить", 5),
        ("Первыи\u{306}", "Первый", 1),
        ("Второй", "Второи\u{306}", 1),
    ] {
        let args = format!(r#"{{"name":"{query}"}}"#);
        let found = names(&index, "get_function", args.as_str());
        assert_eq!(found, vec![wanted.to_string(); total], "{query}");
    }
}

#[test]
fn typos_are_answered_with_similar_names() {
    let functions = [
        ("ЗаполнитьЖурналОперацийМаксимо", 1),
        ("УстановитьФлагПодтверждения", 2),
    ];
    let file = with_functions(code("src/Module.bsl", "bsl", ""), &functions);
    let index = index(vec![with_classes(file, &[("ОписаниеОперации", 5)])]);
    for query in ["ЗаполнитьЖурналОперации", "заполнитьжурналоперации"]
    {
        let args = format!(r#"{{"name":"{query}"}}"#);
        let answer = ask(&index, "get_function", args.as_str());
        let similar = at(&answer, "did_you_mean").to_text();
        assert_eq!(similar, r#"["ЗаполнитьЖурналОперацийМаксимо"]"#, "{query}");
    }
    let answer = ask(&index, "get_class", r#"{"name":"ОписаниеОперацци"}"#);
    let similar = at(&answer, "did_you_mean").to_text();
    assert_eq!(similar, r#"["ОписаниеОперации"]"#);
    let answer = ask(&index, "get_function", r#"{"name":"qqqzzzневедомое"}"#);
    assert!(answer.get("did_you_mean").is_none());
}

/// Оригинал подбирает имена образцом `LIKE`, где `_` и `%` - любые знаки: пропущенное или
/// лишнее подчёркивание похожего имени не прячет.
#[test]
fn similar_names_are_found_through_an_underscore() {
    let functions = [
        ("getXuser_total", 1),
        ("get_user_total", 2),
        ("xprivate_helper", 3),
    ];
    let file = with_functions(code("src/a.py", "python", ""), &functions);
    let index = index(vec![with_classes(file, &[("MyxClass_Name", 5)])]);
    for (tool, name, wanted) in [
        (
            "get_function",
            "get_usre_total",
            r#"["get_user_total","getXuser_total"]"#,
        ),
        ("get_function", "_private_helpre", r#"["xprivate_helper"]"#),
        (
            "get_function",
            "%_user_total",
            r#"["get_user_total","getXuser_total"]"#,
        ),
        ("get_class", "My_Class_Nmae", r#"["MyxClass_Name"]"#),
    ] {
        let answer = ask(&index, tool, format!(r#"{{"name":"{name}"}}"#).as_str());
        let similar = answer.get("did_you_mean").map(|names| names.to_text());
        assert_eq!(similar.as_deref(), Some(wanted), "{name}");
    }
}

#[test]
fn variables_match_in_any_case() {
    let mut file = code("Module.bsl", "bsl", "");
    for (name, line) in [
        ("КэшЗначений", 1),
        ("кэшзначений", 2),
        ("КэшЗначенийФормы", 3),
        ("[Кэш", 7),
    ] {
        file.parsed.variables.push(ParsedVariable {
            name: name.to_string(),
            value: None,
            line,
        });
    }
    let index = index(vec![file]);
    let lines = |name: &str| {
        let args = format!(r#"{{"name":"{name}"}}"#);
        let answer = ask(&index, "find_symbol", args.as_str());
        let mut out = Vec::new();
        for number in 0..len_at(&answer, "result.variables") {
            out.push(int_at(&answer, &format!("result.variables.{number}.line")));
        }
        out.sort();
        out
    };
    assert_eq!(lines("КЭШЗНАЧЕНИЙ"), [1, 2]);
    assert_eq!(lines("КэшЗначений"), [1, 2]);
    assert_eq!(lines("[кэш"), [7]);
}

/// Отбор по пути видит все совпадения, а не первые из них: искомое стоит за 150 соседями,
/// которые упоминают имя чаще.
#[test]
fn a_filter_sees_every_match() {
    let index = crowd("Отключить", 1);
    let args = r#"{"query":"Отключить","limit":1,"path_glob":"**/я*"}"#;
    let answer = ask(&index, "search_function", args);
    assert_eq!(len_at(&answer, "result"), 1);
    assert_eq!(str_at(&answer, "result.0.name"), "Отключить");
    let args = r#"{"query":"Отключить","limit":1,"path_glob":"docs/**"}"#;
    let answer = ask(&index, "search_function", args);
    assert_eq!(len_at(&answer, "result"), 0);
    assert!(answer.get("truncated").is_none());
}

/// Одинокий знак запроса FTS — не ошибка: искать по нему нечего.
#[test]
fn signs_without_words_find_nothing() {
    let index = crowd("Знак", 1);
    for tool in ["search_function", "search_class", "search_text"] {
        for query in ["+", "*", "+(", "*)", "^*"] {
            let args = format!(r#"{{"query":"{query}"}}"#);
            let answer = ask(&index, tool, args.as_str());
            assert_eq!(answer.get("error"), None, "{tool} {query}");
            assert_eq!(len_at(&answer, "result"), 0, "{tool} {query}");
        }
    }
}

#[test]
fn empty_index_is_named_in_hints() {
    let empty = index(Vec::new());
    let hint = "В индексе этого репозитория 0 файлов.";
    for (tool, args) in [
        ("search_function", r#"{"query":"x"}"#),
        ("search_class", r#"{"query":"x"}"#),
        ("search_text", r#"{"query":"x"}"#),
        ("get_function", r#"{"name":"x"}"#),
        ("find_symbol", r#"{"name":"x"}"#),
        ("list_files", r#"{"pattern":"**/missing/**"}"#),
        ("grep_body", r#"{"pattern":"x"}"#),
        ("grep_code", r#"{"regex":"x"}"#),
        ("grep_text", r#"{"regex":"x"}"#),
    ] {
        let answer = ask(&empty, tool, args);
        assert_eq!(str_at(&answer, "hint"), hint, "{tool}");
    }
}

/// Запрос, на который заведомо нечего ответить, оригинал не разбирает.
#[test]
fn a_wrong_query_is_not_an_error_when_no_rows_are_wanted() {
    let index = crowd("Отключить", 1);
    let empty = common::index(Vec::new());
    let is_error = |index: &Index, tool: &str, args: &str| {
        let bindings = ci_tools::bindings::NoBindings;
        let text = common::reply(index, &bindings, tool, args).text;
        text.contains("syntax error")
    };
    for tool in ["search_function", "search_class", "search_text"] {
        assert!(is_error(&index, tool, r#"{"query":"(","limit":1}"#));
        assert!(is_error(&empty, tool, r#"{"query":"("}"#));
        assert_eq!(
            is_error(&empty, tool, r#"{"query":"(","language":"rust"}"#),
            tool == "search_text",
            "{tool}"
        );
    }
}

#[test]
fn words_repeated_in_a_query_do_not_change_the_order() {
    let index = crowd("Отключить", 3);
    let once = names(
        &index,
        "search_function",
        r#"{"query":"соседи Отключить 14"}"#,
    );
    let twice = names(
        &index,
        "search_function",
        r#"{"query":"соседи Отключить 14 соседи Отключить 14"}"#,
    );
    assert_eq!(once.len(), 20);
    assert_eq!(once, twice);
}
