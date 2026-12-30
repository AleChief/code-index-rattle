//! Встроенный язык 1С регистр имён не различает, другие языки в той же базе различают.
//! Случаи из `storage/mod.rs` и `mcp/tools.rs` оригинала (#234, #241).

mod common;

use ci_base::index::Index;
use ci_json::Json;
use ci_tools::bindings::{Bindings, NoBindings};
use ci_tools::{Limits, Source, call_sources, store};
use common::*;
use std::collections::HashMap;

fn ask_1c(index: &Index, bindings: &dyn Bindings, tool: &str, args: &str) -> Json {
    let source = Source {
        alias: "repo",
        index,
        bindings,
        language: Some("bsl"),
    };
    let mut args = json(args);
    if let Json::Object(fields) = &mut args {
        fields.push(("repo".to_string(), Json::text("repo")));
    }
    let reply = call_sources(&[source], tool, &args, &Limits::standard());
    assert!(!reply.is_error, "{tool}: {}", reply.text);
    json(reply.text.as_str())
}

fn two_modules(language: &str) -> Index {
    let first = with_functions(code("a.bsl", language, ""), &[("Верх", 1), ("Низ", 2)]);
    let second = with_functions(code("b.bsl", language, ""), &[("ВЕРХ", 1), ("Иное", 2)]);
    index(vec![
        with_calls(first, &[("Верх", "Низ", 1)]),
        with_calls(second, &[("ВЕРХ", "Иное", 2)]),
    ])
}

#[test]
fn find_path_ignores_case_of_bsl_names() {
    let modules = two_modules("bsl");
    for (from, to, found) in [
        ("Верх", "Низ", true),
        ("верх", "низ", true),
        ("a.bsl::верх", "a.bsl::НИЗ", true),
        // Написания `Верх` и `ВЕРХ` из разных модулей — одно имя.
        ("верх", "иное", true),
        ("Верх", "Иное", true),
        ("b.bsl::верх", "низ", false),
        ("верх", "ВЕРХ", true),
    ] {
        let args = format!(r#"{{"from":"{from}","to":"{to}"}}"#);
        let answer = ask(&modules, "find_path", args.as_str());
        let flag = |name: &str| at(&answer, &format!("result.{name}")).as_bool();
        assert_eq!(flag("found"), Some(found), "{from} -> {to}");
        assert_eq!(flag("from_found"), Some(true), "{from} -> {to}");
        assert_eq!(flag("to_found"), Some(true), "{from} -> {to}");
        // Концы пути ответ называет так, как их спросили.
        assert_eq!(str_at(&answer, "result.from"), from);
        assert_eq!(str_at(&answer, "result.to"), to);
    }
    let typo = ask(&modules, "find_path", r#"{"from":"верхх","to":"низ"}"#);
    assert_eq!(at(&typo, "result.from_found"), &Json::Bool(false));

    let python = two_modules("python");
    let args = r#"{"from":"верх","to":"Низ"}"#;
    let answer = ask(&python, "find_path", args);
    assert_eq!(at(&answer, "result.from_found"), &Json::Bool(false));
}

/// Адрес есть только у вызова из объявленного имени `Средняя`.
struct Bound;

impl Bindings for Bound {
    fn bound_callees(
        &self,
        _index: &Index,
        _path: &str,
        caller: &str,
    ) -> HashMap<String, (String, String)> {
        let mut out = HashMap::new();
        if caller == "Средняя" {
            let target = ("m.bsl".to_string(), "Цель".to_string());
            out.insert("Модуль.ЦЕЛЬ".to_string(), target);
        }
        if caller == "Начать" {
            let target = ("a.bsl".to_string(), "Средняя".to_string());
            out.insert("СРЕДНЯЯ".to_string(), target);
        }
        out
    }
}

/// Модуль 1С и страница на JavaScript с функцией, чьё имя отличается регистром.
fn mixed() -> Index {
    let module = with_functions(
        code("a.bsl", "bsl", ""),
        &[("Начать", 1), ("Средняя", 3), ("Load", 5)],
    );
    let page = with_functions(code("c.js", "javascript", ""), &[("run", 1)]);
    index(vec![
        with_calls(
            module,
            &[("Начать", "СРЕДНЯЯ", 1), ("Средняя", "Модуль.ЦЕЛЬ", 3)],
        ),
        with_calls(page, &[("run", "load", 1)]),
        with_functions(code("m.bsl", "bsl", ""), &[("Цель", 1)]),
    ])
}

#[test]
fn call_path_and_tree_fold_case_only_for_bsl() {
    let index = mixed();
    for (asked, declared) in [
        ("НАЧАТЬ", "Начать"),
        ("СРЕДНЯЯ", "Средняя"),
        ("модуль.цель", "Модуль.ЦЕЛЬ"),
        // Имя из JavaScript не подменяется.
        ("load", "load"),
        ("LOAD", "Load"),
        ("Нет", "Нет"),
        ("", ""),
    ] {
        assert_eq!(store::declared_name(&index, asked), declared, "{asked}");
    }
    let in_file = |file: usize, name: &str| store::declared_in_file(&index, file, name);
    assert_eq!(in_file(0, "начать").as_deref(), Some("Начать"));
    assert_eq!(in_file(1, "RUN"), None);
    assert_eq!(in_file(1, "run").as_deref(), Some("run"));

    for (from, to, links) in [
        ("начать", "средняя", 1),
        ("Начать", "МОДУЛЬ.цель", 2),
        ("начать", "ЦЕЛЬ", 2),
        ("run", "Load", 0),
        ("run", "load", 1),
    ] {
        let args = format!(r#"{{"from":"{from}","to":"{to}"}}"#);
        let answer = ask_1c(&index, &Bound, "find_path", args.as_str());
        assert_eq!(len_at(&answer, "result.path"), links, "{from} -> {to}");
    }

    // Адрес вызова ищется по объявленному имени вызывающей, а не по запросу.
    for root in ["СРЕДНЯЯ", "Средняя", "средняя"] {
        let args = format!(r#"{{"root":"{root}","max_depth":1}}"#);
        let tree = ask_1c(&index, &Bound, "get_call_tree", args.as_str());
        assert_eq!(str_at(&tree, "result.root"), "Средняя", "{root}");
        assert_eq!(len_at(&tree, "result.edges"), 1, "{root}");
        assert_eq!(str_at(&tree, "result.edges.0.callee"), "Цель", "{root}");
        assert_eq!(str_at(&tree, "result.edges.0.callee_path"), "m.bsl");
    }
    let up = r#"{"root":"средняя","direction":"callers"}"#;
    let tree = ask_1c(&index, &Bound, "get_call_tree", up);
    assert_eq!(str_at(&tree, "result.edges.0.caller"), "Начать");
}

#[test]
fn definition_places_fold_case_only_for_bsl() {
    let index = index(vec![
        with_functions(code("a.bsl", "bsl", ""), &[("Delete", 1)]),
        with_functions(code("b.bsl", "bsl", ""), &[("DELETE", 3)]),
        with_functions(code("c.js", "javascript", ""), &[("delete", 5)]),
    ]);
    let files = |name: &str| {
        let mut out = Vec::new();
        for at in store::definition_places(&index, name) {
            out.push(at.file);
        }
        out
    };
    assert_eq!(files("Delete"), [0, 1]);
    assert_eq!(files("delete"), [2, 1, 0]);
    assert!(files("Нет").is_empty());
    // Пометка о неоднозначном имени считает оба написания модулей 1С.
    let args = r#"{"function_name":"Delete"}"#;
    let answer = ask_1c(&index, &NoBindings, "get_callers", args);
    assert_eq!(int_at(&answer, "ambiguous_name.definitions_total"), 2);
}

/// Объект конфигурации описан в XML и находится в любом регистре. Класс другого языка
/// сравнивается точно, `language = "bsl"` оставляет только модули.
#[test]
fn find_symbol_finds_configuration_objects_in_any_case() {
    let class = [("ЧтениеЗаказов", 1)];
    let index = index(vec![
        with_classes(code("Roles/Ч.xml", "xml_1c", ""), &class),
        with_classes(code("web/r.js", "javascript", ""), &class),
    ]);
    for (args, found) in [
        (r#"{"name":"ЧтениеЗаказов"}"#, 2),
        (r#"{"name":"чтениезаказов"}"#, 1),
        (r#"{"name":"чтениезаказов","language":"bsl"}"#, 0),
    ] {
        let answer = ask_1c(&index, &NoBindings, "find_symbol", args);
        assert_eq!(len_at(&answer, "result.classes"), found, "{args}");
    }
}
