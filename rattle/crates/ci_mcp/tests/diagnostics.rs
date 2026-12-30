//! Нераспознанные ключи и конфликт ключей поиска. Случаи — из модуля
//! `unknown_params_tests` оригинала.

#[path = "../src/diagnostics.rs"]
mod diagnostics;
#[path = "../src/fields.rs"]
#[allow(dead_code)]
mod fields;

use ci_json::Json;
use diagnostics::{Diagnostics, inspect};

fn json(text: &str) -> Json {
    Json::parse(text).unwrap()
}

fn check(tool: &str, allowed: &[&str], arguments: &str) -> Diagnostics {
    let allowed: Vec<String> = allowed.iter().map(|name: &&str| name.to_string()).collect();
    inspect(tool, Some(&allowed), Some(&json(arguments)))
}

const SEARCH: [&str; 4] = ["pattern", "query", "regex", "repo"];

fn conflict(tool: &str, arguments: &str) -> Option<Json> {
    check(tool, &SEARCH, arguments).conflict
}

fn text_at(value: &Json, path: &[&str]) -> String {
    let mut value = value;
    for name in path {
        value = value.get(name).unwrap();
    }
    value.as_str().unwrap().to_string()
}

#[test]
fn unknown_keys_are_named_in_the_answer() {
    let found = check(
        "get_function",
        &["name", "repo"],
        r#"{"яблоко":1,"bogus":2,"name":"a"}"#,
    );
    let mut payload = json(r#"{"result":[]}"#);
    found.annotate(&mut payload);
    let note = "Ключ(и) не распознаны сервером и не применены: bogus, яблоко. Ответ мог быть \
                построен без запрошенного отбора. Допустимые ключи этого инструмента: name, repo.";
    let expected = format!(
        r#"{{"result":[],"unknown_params":["bogus","яблоко"],"unknown_params_note":"{note}"}}"#
    );
    assert_eq!(payload.to_text(), expected);
    assert!(check("health", &[], "{}").is_empty());
    let found = check("health", &[], r#"{"a":1}"#);
    assert_eq!(found.allowed_note(), "Инструмент не принимает параметров.");
}

#[test]
fn a_missing_field_is_matched_with_a_similar_key() {
    let found = check(
        "read_file",
        &["path", "repo"],
        r#"{"repo":"cs","file_path":"README.md"}"#,
    );
    let error = "failed to deserialize parameters: missing field `path`";
    let (message, data) = found.explain(error).unwrap();
    assert_eq!(
        message,
        format!(
            "{error}. Ключ(и) не распознаны сервером: file_path. Допустимые ключи этого \
             инструмента: path, repo. Используйте `path` вместо `file_path`."
        )
    );
    assert_eq!(text_at(&data, &["error"]), message);
    assert_eq!(text_at(&data, &["did_you_mean", "file_path"]), "path");
    assert_eq!(
        data.get("unknown_params").unwrap().to_text(),
        r#"["file_path"]"#
    );
    assert_eq!(
        data.get("allowed_params").unwrap().to_text(),
        r#"["path","repo"]"#
    );

    let error = "failed to deserialize parameters: invalid type: integer `5`, expected a string";
    let (_, data) = found.explain(error).unwrap();
    assert!(data.get("did_you_mean").is_none());
    assert_eq!(found.explain("другая ошибка"), None);
    assert_eq!(check("read_file", &["path"], "{}").explain(error), None);
}

#[test]
fn a_search_conflict_reports_the_used_and_the_ignored_keys() {
    for tool in ["grep_code", "grep_text"] {
        for (arguments, used, ignored) in [
            (r#"{"pattern":"needle","regex":"true"}"#, "regex", 1),
            (r#"{"pattern":"needle","query":"true"}"#, "query", 1),
            (r#"{"regex":"true","query":"false"}"#, "regex", 1),
            (
                r#"{"pattern":"needle","regex":"true","query":"false"}"#,
                "regex",
                2,
            ),
            (r#"{"pattern":"needle","regex":"needle"}"#, "regex", 1),
        ] {
            let conflict = conflict(tool, arguments).unwrap();
            assert_eq!(text_at(&conflict, &["used", "key"]), used);
            assert_eq!(
                text_at(&conflict, &["used", "value"]),
                text_at(&json(arguments), &[used])
            );
            let items = conflict.get("ignored").unwrap().as_array().unwrap();
            assert_eq!(items.len(), ignored);
            for item in items {
                let key = text_at(item, &["key"]);
                assert_ne!(key, used);
                assert_eq!(
                    text_at(item, &["value"]),
                    text_at(&json(arguments), &[key.as_str()])
                );
            }
        }
    }
}

#[test]
fn empty_and_invalid_search_keys_do_not_conflict() {
    for arguments in [
        r#"{"pattern":"needle"}"#,
        r#"{"query":"true","regex":null}"#,
        "{}",
        r#"{"pattern":"needle","regex":true}"#,
        r#"{"pattern":"needle","regex":" \t","query":""}"#,
    ] {
        assert_eq!(conflict("grep_code", arguments), None, "{arguments}");
    }
    assert_eq!(
        conflict("list_files", r#"{"pattern":"needle","regex":"true"}"#),
        None
    );
}

/// У `grep_body` первым действует `pattern`; ответ называет, что не применено (#239).
#[test]
fn a_grep_body_conflict_names_the_ignored_criteria() {
    for (arguments, used, ignored) in [
        (r#"{"pattern":"a","regex":"b"}"#, "pattern", "regex"),
        (r#"{"pattern":"a","query":"b"}"#, "pattern", "query"),
        (r#"{"regex":"b","query":"c"}"#, "regex", "query"),
    ] {
        let conflict = conflict("grep_body", arguments).unwrap();
        assert_eq!(text_at(&conflict, &["used", "key"]), used, "{arguments}");
        let items = conflict.get("ignored").unwrap().as_array().unwrap();
        assert_eq!(items.len(), 1, "{arguments}");
        assert_eq!(text_at(&items[0], &["key"]), ignored, "{arguments}");
    }
    for arguments in [
        r#"{"pattern":"","regex":"b"}"#,
        r#"{"regex":" ","query":"c"}"#,
        r#"{"pattern":"a"}"#,
        r#"{"pattern":"  "}"#,
        "{}",
    ] {
        assert_eq!(conflict("grep_body", arguments), None, "{arguments}");
    }
}

#[test]
fn a_long_value_is_cut_by_characters() {
    let arguments = format!(
        r#"{{"pattern":"{}","regex":"{}"}}"#,
        "Ж".repeat(100_000),
        "🦀".repeat(257)
    );
    let conflict = conflict("grep_code", &arguments).unwrap();
    assert_eq!(text_at(&conflict, &["used", "value"]), "🦀".repeat(256));
    let used = conflict.get("used").unwrap();
    assert_eq!(used.get("value_truncated").unwrap().as_bool(), Some(true));
    let ignored = &conflict.get("ignored").unwrap().as_array().unwrap()[0];
    assert_eq!(text_at(ignored, &["value"]), "Ж".repeat(256));
    assert!(conflict.to_text().len() < 3000);
}
