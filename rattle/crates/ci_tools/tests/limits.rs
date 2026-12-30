//! Пределы: глубина и размер графа вызовов, обрезка тел, дележ ответа набора.
//! Случаи из `storage/mod.rs`, `mcp/tools.rs` и `mcp/multi_repo.rs` оригинала.

mod common;

use ci_base::index::Index;
use ci_json::Json;
use ci_tools::bindings::NoBindings;
use ci_tools::{Limits, Reply, Source, call_bound, call_sources, fit_many};
use common::*;
use std::time::Instant;

/// `a` вызывает `b`, `b` — внешнюю функцию, `leaf` не вызывает никого.
fn chain(language: &str) -> Index {
    let file = code("m", language, "");
    let file = with_functions(file, &[("a", 1), ("b", 2), ("leaf", 3)]);
    index(vec![with_calls(
        file,
        &[("a", "b", 1), ("b", "external_call", 2)],
    )])
}

#[test]
fn find_path_tells_unknown_ends_from_a_short_walk() {
    for language in ["rust", "bsl"] {
        let index = chain(language);
        let ask_path = |from: &str, to: &str, depth: i64| {
            let args = format!(r#"{{"from":"{from}","to":"{to}","max_depth":{depth}}}"#);
            ask(&index, "find_path", args.as_str())
        };
        let flag = |answer: &Json, name: &str| at(answer, &format!("result.{name}")).as_bool();

        let whole = ask_path("a", "external_call", 3);
        assert_eq!(flag(&whole, "found"), Some(true), "{language}");
        assert_eq!(flag(&whole, "to_found"), Some(true));
        assert_eq!(len_at(&whole, "result.path"), 2);

        let short = ask_path("a", "external_call", 1);
        assert_eq!(flag(&short, "found"), Some(false), "{language}");
        assert_eq!(flag(&short, "walk_depth_exhausted"), Some(true));

        let typo = ask_path("a", "opechatka", 3);
        assert_eq!(flag(&typo, "from_found"), Some(true), "{language}");
        assert_eq!(flag(&typo, "to_found"), Some(false));
        assert_eq!(flag(&typo, "walk_depth_exhausted"), None);
        assert!(str_at(&typo, "hint").contains("ни при какой"));

        let leaf = ask_path("leaf", "a", 3);
        assert_eq!(flag(&leaf, "found"), Some(false), "{language}");
        assert_eq!(flag(&leaf, "from_found"), Some(true));
        // Подграф исчерпан целиком: обход не обрывался.
        assert_eq!(flag(&leaf, "walk_depth_exhausted"), Some(false));

        let nowhere = ask_path("nope", "b", 3);
        assert_eq!(flag(&nowhere, "from_found"), Some(false), "{language}");
    }
}

#[test]
fn callers_are_filtered_by_path_and_language() {
    let index = index(vec![
        with_calls(
            code("src/a.py", "python", ""),
            &[("RunAsync", "Dispose", 1)],
        ),
        with_calls(
            code("src/nested/b.py", "python", ""),
            &[("RunAsync", "Dispose", 1)],
        ),
    ]);
    for (extra, total) in [
        ("", 2),
        (r#","path_glob":"src/a.py""#, 1),
        (r#","path_glob":"**/b.py""#, 1),
        (r#","path_glob":"*нет*""#, 0),
        (r#","language":"rust","path_glob":"**/a.py""#, 0),
        (r#","language":"python","path_glob":"**/a.py""#, 1),
    ] {
        for (tool, name) in [("get_callers", "Dispose"), ("get_callees", "RunAsync")] {
            let args = format!(r#"{{"function_name":"{name}"{extra}}}"#);
            let answer = ask(&index, tool, args.as_str());
            assert_eq!(len_at(&answer, "result"), total, "{tool} {args}");
        }
    }
}

/// 30 детей корня и по 30 внуков у каждого: 930 рёбер.
fn wide_tree() -> Index {
    let mut calls = Vec::new();
    for i in 0..30 {
        calls.push(("Корень".to_string(), format!("Ребёнок{i}")));
        for j in 0..30 {
            calls.push((format!("Ребёнок{i}"), format!("Внук{i}_{j}")));
        }
    }
    let mut file = with_functions(code("m.rs", "rust", ""), &[("Корень", 1)]);
    let mut line = 0;
    for (caller, callee) in &calls {
        line += 1;
        file = with_calls(file, &[(caller, callee, line)]);
    }
    index(vec![file])
}

#[test]
fn a_big_call_tree_loses_the_tree_first_and_far_edges_next() {
    let index = wide_tree();
    let ask_tree = |bytes: usize| {
        let args = format!(
            r#"{{"root":"Корень","direction":"down","max_nodes":1000,"max_response_bytes":{bytes}}}"#
        );
        reply(&index, &NoBindings, "get_call_tree", args.as_str()).text
    };
    let mut seen = (false, false);
    let mut last = 0;
    for bytes in (2_000..190_000).step_by(3_000) {
        let text = ask_tree(bytes);
        assert!(text.len() <= bytes, "{} из {bytes}", text.len());
        let answer = json(text.as_str());
        let edges = len_at(&answer, "result.edges");
        assert!(edges >= last, "{bytes}: рёбер {edges}, было {last}");
        assert!(edges > 0, "пустой ответ читался бы как «рёбер нет»");
        last = edges;
        let has_tree = !at(&answer, "result.tree").is_null();
        if edges < 930 {
            assert!(!has_tree, "{bytes}: сокращённый ответ отдаётся без дерева");
            let mut near = 0;
            for number in 0..edges {
                let depth = int_at(&answer, &format!("result.edges.{number}.depth"));
                if depth == 1 {
                    near += 1;
                }
            }
            assert!(near == edges || near == 30, "{bytes}: ближних {near}");
        } else if has_tree {
            seen.1 = true;
        } else {
            seen.0 = true;
        }
    }
    assert!(seen.0, "был ответ со всеми рёбрами без дерева");
    assert!(seen.1, "был ответ с деревом");
}

#[test]
fn long_bodies_keep_their_ends() {
    let mut body = String::new();
    for number in 0..300 {
        body.push_str(format!("строка_{number}: {}\n", "ж".repeat(60)).as_str());
    }
    let mut file = with_functions(code("base/X/Module.bsl", "bsl", ""), &[("Длинная", 1)]);
    file.parsed.functions[0].body = body.clone();
    file.parsed.functions[0].line_end = 300;
    let index = index(vec![file]);
    let ask_body = |body_chars: usize| {
        let limits = Limits {
            body_chars,
            ..Limits::standard()
        };
        let args = json(r#"{"name":"Длинная"}"#);
        let reply = call_bound("repo", &index, "get_function", &args, &limits, &NoBindings);
        json(reply.text.as_str())
    };
    let cut = ask_body(15_000);
    let shown = str_at(&cut, "result.0.body");
    assert_eq!(at(&cut, "result.0.body_truncated"), &Json::Bool(true));
    assert!(shown.contains("строка_0:") && shown.contains("строка_299:"));
    assert!(!shown.contains("строка_150:"), "середина выкинута");
    assert!(shown.contains("ТЕЛО УСЕЧЕНО") && shown.contains("base/X/Module.bsl"));
    assert!(shown.len() < body.len());
    let whole = ask_body(0);
    assert_eq!(str_at(&whole, "result.0.body"), body);
    assert!(at(&whole, "result.0.body_truncated").is_null());
}

fn set_payload(first: &str, second: &str) -> Json {
    let group = |alias: &str, status: &str, payload: Json| {
        Json::Object(vec![
            ("repo".to_string(), Json::text(alias)),
            ("status".to_string(), Json::text(status)),
            ("payload".to_string(), payload),
        ])
    };
    let rows = |row: &str| ("result".to_string(), Json::Array(vec![Json::text(row)]));
    let warning = Json::text("Не \"редактировать\" \\ исходник");
    let groups = Json::Array(vec![
        group("first", "ok", Json::Object(vec![rows(first)])),
        group(
            "second",
            "partial",
            Json::Object(vec![
                rows(second),
                ("reason".to_string(), Json::text("scan_budget")),
                ("file_annotations_hint".to_string(), warning),
            ]),
        ),
    ]);
    let result = Json::Object(vec![
        ("repos".to_string(), groups),
        ("shown".to_string(), Json::Int(2)),
        ("complete".to_string(), Json::Bool(true)),
        ("truncated".to_string(), Json::Bool(false)),
    ]);
    Json::Object(vec![("result".to_string(), result)])
}

#[test]
fn a_set_loses_rows_from_the_end_but_keeps_warnings() {
    let name = "/α/\"quoted\"\\full-path.rs | rust | 1 lines | 1B";
    let mut value = set_payload(name, "Я\"\\".repeat(10_000).as_str());
    fit_many(&mut value, "list_files", &Json::Null, 5_000).unwrap();
    assert!(value.to_text().len() <= 5_000);
    assert_eq!(column(&value, "result.repos", "repo"), ["first", "second"]);
    assert_eq!(str_at(&value, "result.repos.0.payload.result.0"), name);
    let warnings = at(&value, "result.repos.1.warnings");
    assert_eq!(str_at(warnings, "reason"), "scan_budget");
    assert_eq!(
        str_at(warnings, "file_annotations_hint"),
        "Не \"редактировать\" \\ исходник"
    );
    assert_eq!(int_at(&value, "result.shown"), 1);
    assert_eq!(at(&value, "result.complete"), &Json::Bool(false));
    assert_eq!(at(&value, "result.truncated"), &Json::Bool(true));
}

/// Пометки о файлах убранных строк не занимают ответ вместо данных и продолжения.
#[test]
fn long_annotations_leave_with_their_rows() {
    let answer = |files: usize| {
        let mut notes = Vec::new();
        for i in 0..files {
            notes.push(format!(r#""Catalogs/О{i}/Module.bsl":{{"derived":false}}"#));
        }
        let notes = format!("{{{}}}", notes.join(","));
        let rows = "y".repeat(9000);
        let mut value = json(&format!(
            r#"{{"result":{{"repos":[
                {{"repo":"a","status":"ok","payload":{{"result":["x"]}}}},
                {{"repo":"b","status":"ok","payload":{{
                    "result":{{"functions":["{rows}"],"file_annotations":{notes}}},
                    "file_annotations":{notes}}}}}
            ],"shown":2,"complete":true}}}}"#
        ));
        let args = json(r#"{"repos":["a","b"],"name":"Имя"}"#);
        fit_many(&mut value, "find_symbol", &args, 9_000).unwrap();
        (at(&value, "result.repos.1").clone(), json(notes.as_str()))
    };
    let (long, _) = answer(100);
    assert_eq!(
        str_at(&long, "next_call"),
        "find_symbol(repo='b', name='Имя')"
    );
    assert!(!long.to_text().contains("file_annotations"), "{long:?}");
    let (short, notes) = answer(2);
    assert_eq!(at(&short, "warnings.file_annotations"), &notes);
    assert_eq!(at(&short, "warnings.result.file_annotations"), &notes);
}

#[test]
fn a_set_that_cannot_fit_is_refused() {
    let mut value = set_payload("a", "b");
    let message = fit_many(&mut value, "list_files", &Json::Null, 1).unwrap_err();
    assert!(message.contains("диагностики неизвестных параметров"));
    assert!(message.len() < 1_000);
}

#[test]
fn a_set_checks_its_limits() {
    let index = chain("rust");
    let source = Source {
        alias: "repo",
        index: &index,
        bindings: &NoBindings,
        language: None,
    };
    let limits = Limits::standard();
    for (key, value) in [
        ("max_response_bytes", "0"),
        ("max_response_bytes", "-1"),
        ("max_response_bytes", "\"48000\""),
        ("max_response_bytes", "1.5"),
        ("limit", "0"),
        ("limit", "501"),
        ("limit", "-1"),
        ("limit", "\"1\""),
    ] {
        let args = format!(r#"{{"repos":["repo"],"{key}":{value}}}"#);
        let reply = call_sources(&[source], "list_files", &json(args.as_str()), &limits);
        assert!(reply.is_error, "{args}: {}", reply.text);
    }
}

/// Ответ, срок которого кончился до начала.
fn late(index: &Index, name: &str, args: &str) -> Reply {
    let limits = Limits::standard().until(Some(Instant::now()));
    call_bound("repo", index, name, &json(args), &limits, &NoBindings)
}

#[test]
fn a_late_search_returns_what_it_has_and_says_so() {
    let index = index(vec![code("a.rs", "rust", "one\n"), text("b.md", "two\n")]);
    for (name, args) in [
        ("grep_code", r#"{"regex":"one|two"}"#),
        ("grep_text", r#"{"regex":"one|two"}"#),
    ] {
        let reply = late(&index, name, args);
        assert!(!reply.is_error, "{name}: {}", reply.text);
        let answer = json(reply.text.as_str());
        let usage = at(&answer, "result.search_usage");
        assert_eq!(str_at(usage, "stop_reason"), "cancelled", "{name}");
        assert_eq!(at(&answer, "result.complete"), &Json::Bool(false));
        assert_eq!(at(&answer, "result.truncated"), &Json::Bool(true));
    }
    let answer = json(
        late(&index, "list_files", r#"{"repos":["repo"]}"#)
            .text
            .as_str(),
    );
    let payload = at(&answer, "result.repos.0.payload");
    assert_eq!(at(payload, "complete"), &Json::Bool(false));
    assert_eq!(str_at(payload, "search_usage.stop_reason"), "cancelled");
}

/// В ответе этих инструментов негде сказать, что он неполный.
#[test]
fn other_late_searches_are_refused() {
    let index = index(vec![with_functions(
        code("a.rs", "rust", "one\n"),
        &[("one", 1)],
    )]);
    for (name, args) in [
        ("grep_body", r#"{"regex":"one"}"#),
        ("search_function", r#"{"query":"one"}"#),
        ("search_class", r#"{"query":"one"}"#),
        ("search_text", r#"{"query":"one"}"#),
        ("get_function", r#"{"name":"two"}"#),
    ] {
        let reply = late(&index, name, args);
        assert!(reply.is_error, "{name}: {}", reply.text);
        assert!(reply.text.contains("прерван по сроку"), "{}", reply.text);
    }
}
