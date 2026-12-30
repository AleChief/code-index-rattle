//! Язык из настроек репозитория главнее определённого по файлам.

mod common;

use ci_base::index::Index;
use ci_json::Json;
use ci_tools::bindings::NoBindings;
use ci_tools::{Limits, Source, call_sources};
use common::{at, code, column, index, json, str_at, with_functions};

fn ask(index: &Index, language: Option<&str>, tool: &str, args: &str) -> Json {
    let source = Source {
        alias: "repo",
        index,
        bindings: &NoBindings,
        language,
    };
    let reply = call_sources(&[source], tool, &json(args), &Limits::standard());
    assert!(!reply.is_error, "{tool} {args}: {}", reply.text);
    json(reply.text.as_str())
}

/// Папка, в которой файлов Python больше, чем файлов 1С.
fn mixed() -> Index {
    index(vec![
        code("a.py", "python", "pass\n"),
        code("b.py", "python", "pass\n"),
        with_functions(code("m.bsl", "bsl", "Провести()\n"), &[("Провести", 1)]),
    ])
}

#[test]
fn a_configured_language_turns_on_case_insensitive_lookup() {
    let index = mixed();
    let args = r#"{"repo":"repo","name":"ПРОВЕСТИ"}"#;
    let path = "result.functions";
    assert!(column(&ask(&index, None, "find_symbol", args), path, "name").is_empty());
    assert_eq!(
        column(&ask(&index, Some("bsl"), "find_symbol", args), path, "name"),
        ["Провести"]
    );
}

#[test]
fn a_configured_language_chooses_hints() {
    let index = mixed();
    for (tool, args) in [
        ("grep_body", r#"{"repo":"repo","pattern":"zzz"}"#),
        ("grep_code", r#"{"repo":"repo","regex":"zzz"}"#),
        ("search_function", r#"{"repo":"repo","query":"zzz"}"#),
        ("find_symbol", r#"{"repo":"repo","name":"zzz"}"#),
    ] {
        let detected = ask(&index, None, tool, args);
        let same = ask(&index, Some("python"), tool, args);
        let other = ask(&index, Some("bsl"), tool, args);
        assert_eq!(detected, same, "{tool}");
        assert_ne!(str_at(&detected, "hint"), "", "{tool}");
        assert_ne!(str_at(&detected, "hint"), str_at(&other, "hint"), "{tool}");
    }
}

#[test]
fn a_configured_language_can_switch_the_detected_one_off() {
    let index = index(vec![with_functions(
        code("m.bsl", "bsl", "Провести()\n"),
        &[("Провести", 1)],
    )]);
    let args = r#"{"repo":"repo","function_name":"провести"}"#;
    let detected = ask(&index, None, "get_callers", args);
    let other = ask(&index, Some("python"), "get_callers", args);
    assert_eq!(at(&detected, "found"), &Json::Bool(true));
    assert_eq!(at(&other, "found"), &Json::Bool(false));
}
