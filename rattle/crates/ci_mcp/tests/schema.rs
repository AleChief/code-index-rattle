//! Правки схем и выбор репозиториев. `tools_one.json` и `tools_two.json` — ответы
//! `tools/list` живого оригинала с репозиторием `one` и с репозиториями `one` и `two`.

#[path = "../src/fields.rs"]
#[allow(dead_code)]
mod fields;
#[path = "../src/schema.rs"]
#[allow(dead_code)]
mod schema;
#[path = "../src/selector.rs"]
mod selector;

use ci_json::Json;
use ci_tools::ToolSpec;
use schema::{allowed_params, format_repo_list, listed, needs_repo};
use selector::{Selection, apply, check_limits, select};

const ONE: &str = include_str!("tools_one.json");
const TWO: &str = include_str!("tools_two.json");

fn names(items: &[&str]) -> Vec<String> {
    items.iter().map(|item: &&str| item.to_string()).collect()
}

/// Без репозитория по умолчанию оригинал оставляет `repo` в `required`, поэтому
/// список для двух репозиториев годится как исходное описание.
fn specs() -> Vec<ToolSpec> {
    let mut specs = Vec::new();
    for tool in Json::parse(TWO.trim()).unwrap().as_array().unwrap() {
        let name = tool.get("name").unwrap().as_str().unwrap().to_string();
        specs.push(ToolSpec {
            name: Box::leak(name.into_boxed_str()),
            description: tool
                .get("description")
                .unwrap()
                .as_str()
                .unwrap()
                .to_string(),
            input_schema: tool.get("inputSchema").unwrap().clone(),
        });
    }
    specs
}

#[test]
fn listed_tools_match_the_original() {
    for (expected, aliases, default) in [
        (ONE, names(&["one"]), Some("one")),
        (TWO, names(&["one", "two"]), None),
    ] {
        let expected = Json::parse(expected.trim()).unwrap();
        let expected = expected.as_array().unwrap();
        let specs = specs();
        assert_eq!(specs.len(), expected.len());
        for (spec, expected) in specs.iter().zip(expected) {
            assert_eq!(
                listed(spec, &aliases, default, false).to_text(),
                expected.to_text()
            );
        }
    }
}

#[test]
fn the_mass_mode_is_removed_from_schema_and_description() {
    for (name, param) in [
        ("get_function", "names"),
        ("get_class", "names"),
        ("get_object_structure", "full_names"),
    ] {
        let text = format!(
            r#"{{"properties":{{"{param}":{{"type":"array"}},"path":{{"type":"string"}}}},"required":["{param}","path"]}}"#
        );
        let spec = ToolSpec {
            name,
            description: "Тело функции.  МАССОВЫЙ РЕЖИМ (names): пачка.".to_string(),
            input_schema: Json::parse(&text).unwrap(),
        };
        let tool = listed(&spec, &names(&["a"]), Some("a"), false);
        assert_eq!(
            tool.get("description").unwrap().as_str(),
            Some("Тело функции.")
        );
        let schema = tool.get("inputSchema").unwrap();
        assert!(schema.get("properties").unwrap().get(param).is_none());
        assert_eq!(schema.get("required").unwrap().to_text(), r#"["path"]"#);
        // В перечне допустимых ключей оригинал параметр оставляет.
        assert!(allowed_params(&spec).unwrap().contains(&param.to_string()));
    }
}

#[test]
fn only_a_required_repo_gets_the_default() {
    for spec in specs() {
        let expected =
            !matches!(spec.name, "get_stats" | "health") && !schema::is_multi_repo(spec.name);
        assert_eq!(needs_repo(&spec.input_schema), expected, "{}", spec.name);
    }
}

#[test]
fn a_long_list_of_aliases_is_cut() {
    let aliases: Vec<String> = (0..25).map(|i: usize| format!("r{i:02}")).collect();
    assert_eq!(format_repo_list(&aliases[..20]), aliases[..20].join(", "));
    let expected = format!(
        "{} … и ещё 5 (полный список — get_stats)",
        aliases[..20].join(", ")
    );
    assert_eq!(format_repo_list(&aliases), expected);
}

fn selection(arguments: &str, aliases: &[String]) -> Result<Selection, String> {
    select(&Json::parse(arguments).unwrap(), aliases)
}

// Случаи из тестов `multi_repo.rs` оригинала.
#[test]
fn a_selection_is_one_alias_a_mask_or_a_list() {
    let aliases = names(&["bp", "ut", "ut-test", "zup"]);
    let many = |items: &[&str]| Ok(Selection::Many(names(items)));
    for (arguments, expected) in [
        ("{}", Ok(Selection::None)),
        (
            r#"{"repo":"ut-test"}"#,
            Ok(Selection::One("ut-test".to_string())),
        ),
        (r#"{"repo":" ut "}"#, Ok(Selection::One("ut".to_string()))),
        (r#"{"repo":"ut*"}"#, many(&["ut", "ut-test"])),
        (r#"{"repo":"*u?"}"#, many(&["ut", "zup"])),
        (r#"{"repo":"?p"}"#, many(&["bp"])),
        (r#"{"repo":"*t*t"}"#, many(&["ut-test"])),
        (r#"{"repos":["zup","bp","zup"]}"#, many(&["zup", "bp"])),
        (r#"{"repos":["ut"]}"#, many(&["ut"])),
    ] {
        assert_eq!(selection(arguments, &aliases), expected, "{arguments}");
    }
    for arguments in [
        r#"{"repo":"ut","repos":["ut"]}"#,
        r#"{"repos":[]}"#,
        r#"{"repos":[""]}"#,
        r#"{"repos":[1]}"#,
        r#"{"repos":["нет-такого"]}"#,
        r#"{"repo":7}"#,
        r#"{"repo":""}"#,
        r#"{"repo":"нет-такого"}"#,
        r#"{"repo":"*"}"#,
        r#"{"repo":"src/ut"}"#,
        r#"{"repo":"198.51.100.10:8080"}"#,
        r#"{"repo":"zz*"}"#,
    ] {
        let message = selection(arguments, &aliases).unwrap_err();
        assert!(
            message.ends_with(" Available: bp, ut, ut-test, zup"),
            "{message}"
        );
    }
}

#[test]
fn more_than_eight_repositories_are_refused() {
    let aliases: Vec<String> = (0..9).map(|i: usize| format!("r{i}")).collect();
    let list = |count: usize| format!(r#"{{"repos":["{}"]}}"#, aliases[..count].join("\",\""));
    assert!(selection(&list(8), &aliases).is_ok());
    assert!(selection(&list(9), &aliases).is_err());
    assert!(selection(r#"{"repo":"r*"}"#, &aliases[..8]).is_ok());
    let message = selection(r#"{"repo":"r*"}"#, &aliases).unwrap_err();
    assert!(message.starts_with("маска 'r*' покрывает больше 8 репозиториев — сузьте её."));
}

#[test]
fn an_applied_selection_leaves_exact_aliases() {
    let text = r#"{"repo":"u*","regex":"x"}"#;
    for (selection, expected) in [
        (Selection::None, text),
        (
            Selection::One("ut".to_string()),
            r#"{"repo":"ut","regex":"x"}"#,
        ),
        (
            Selection::Many(names(&["ut"])),
            r#"{"regex":"x","repos":["ut"]}"#,
        ),
    ] {
        let mut arguments = Json::parse(text).unwrap();
        apply(&mut arguments, selection);
        assert_eq!(arguments.to_text(), expected);
    }
}

#[test]
fn limits_of_a_set_are_checked() {
    let check = |tool: &str, text: &str| check_limits(tool, &Json::parse(text).unwrap());
    for limit in ["1", "500"] {
        assert_eq!(
            check("list_files", &format!(r#"{{"limit":{limit}}}"#)),
            Ok(())
        );
    }
    for limit in ["0", "501", "-1", "\"1\"", "null", "1.5"] {
        let expected = Err("limit: допустимо 1–500".to_string());
        assert_eq!(
            check("list_files", &format!(r#"{{"limit":{limit}}}"#)),
            expected
        );
    }
    assert!(check("get_object_structure", r#"{"limit":50}"#).is_ok());
    assert!(check("get_object_structure", r#"{"limit":51}"#).is_err());
    for bytes in ["0", "-1", "\"48000\"", "1.5"] {
        assert!(check("grep_code", &format!(r#"{{"max_response_bytes":{bytes}}}"#)).is_err());
    }
}
