//! Выбор репозиториев: случаи из тестов `multi_repo.rs` оригинала.

#[path = "../src/fields.rs"]
#[allow(dead_code)]
mod fields;
#[path = "../src/schema.rs"]
#[allow(dead_code)]
mod schema;
#[path = "../src/selector.rs"]
mod selector;

use ci_json::Json;
use selector::{Selection, apply, check_limits, select};

fn names(list: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for name in list {
        out.push(name.to_string());
    }
    out
}

fn aliases() -> Vec<String> {
    names(&["bp", "ut", "ut-test", "zup"])
}

fn choose(arguments: &str) -> Result<Selection, String> {
    select(&Json::parse(arguments).unwrap(), &aliases())
}

#[test]
fn without_a_selector_nothing_is_chosen() {
    assert_eq!(choose("{}"), Ok(Selection::None));
}

#[test]
fn an_exact_alias_is_not_a_mask() {
    let one = Selection::One("ut-test".to_string());
    assert_eq!(choose(r#"{"repo":"ut-test"}"#), Ok(one.clone()));
    assert_eq!(choose(r#"{"repo":" ut-test "}"#), Ok(one));
}

#[test]
fn a_mask_is_expanded_in_order() {
    for (mask, expected) in [
        ("ut*", &["ut", "ut-test"][..]),
        ("*t", &["ut", "ut-test"]),
        ("?p", &["bp"]),
        ("*u*", &["ut", "ut-test", "zup"]),
        ("ut-test*", &["ut-test"]),
    ] {
        let found = choose(&format!(r#"{{"repo":"{mask}"}}"#));
        assert_eq!(found, Ok(Selection::Many(names(expected))), "{mask}");
    }
}

#[test]
fn a_list_drops_repeats_and_keeps_its_order() {
    let found = choose(r#"{"repos":["zup","bp"," zup "]}"#);
    assert_eq!(found, Ok(Selection::Many(names(&["zup", "bp"]))));
    let found = choose(r#"{"repos":["ut"]}"#);
    assert_eq!(found, Ok(Selection::Many(names(&["ut"]))));
}

#[test]
fn wrong_selectors_are_refused_with_the_list_of_aliases() {
    for arguments in [
        r#"{"repo":"ut","repos":["ut"]}"#,
        r#"{"repos":[]}"#,
        r#"{"repos":[""]}"#,
        r#"{"repos":[1]}"#,
        r#"{"repos":"ut"}"#,
        r#"{"repos":["нет-такого"]}"#,
        r#"{"repo":7}"#,
        r#"{"repo":null}"#,
        r#"{"repo":""}"#,
        r#"{"repo":"нет-такого"}"#,
        r#"{"repo":"*"}"#,
        r#"{"repo":"src/ut"}"#,
        r#"{"repo":"198.51.100.10:8080"}"#,
        r#"{"repo":"zz*"}"#,
        r#"{"repo":"u t*"}"#,
        r#"{"repo":"[ut*"}"#,
    ] {
        let message = choose(arguments).unwrap_err();
        assert!(message.contains("Available: "), "{arguments}: {message}");
    }
}

#[test]
fn nine_repositories_are_too_many() {
    let mut many = Vec::new();
    for number in 0..9 {
        many.push(format!("r{number}"));
    }
    let list = |count: usize| {
        let list = fields::texts(&many[..count]).to_text();
        select(
            &Json::parse(&format!(r#"{{"repos":{list}}}"#)).unwrap(),
            &many,
        )
    };
    assert!(list(9).is_err());
    assert_eq!(list(8), Ok(Selection::Many(many[..8].to_vec())));
    let mask = Json::parse(r#"{"repo":"r*"}"#).unwrap();
    assert!(select(&mask, &many).is_err());
}

#[test]
fn a_long_mask_does_not_hang() {
    let mask = "a*".repeat(100) + "b";
    let alias = "a".repeat(200);
    let arguments = Json::parse(&format!(r#"{{"repo":"{mask}"}}"#)).unwrap();
    assert!(select(&arguments, &[alias]).is_err());
}

#[test]
fn the_choice_replaces_the_selector() {
    for (before, after) in [
        (
            r#"{"name":"x","repo":" ut "}"#,
            r#"{"name":"x","repo":"ut"}"#,
        ),
        (r#"{"repo":"ut*"}"#, r#"{"repos":["ut","ut-test"]}"#),
        (r#"{"name":"x"}"#, r#"{"name":"x"}"#),
    ] {
        let mut arguments = Json::parse(before).unwrap();
        let selection = select(&arguments, &aliases()).unwrap();
        apply(&mut arguments, selection);
        assert_eq!(arguments.to_text(), after);
    }
}

#[test]
fn limits_of_a_set_are_checked_before_the_call() {
    let check = |tool: &str, text: &str| check_limits(tool, &Json::parse(text).unwrap());
    for value in ["0", "-1", "\"48000\"", "1.5"] {
        let arguments = format!(r#"{{"max_response_bytes":{value}}}"#);
        assert!(check("list_files", &arguments).is_err(), "{value}");
    }
    for value in ["0", "501", "-1", "\"1\""] {
        let arguments = format!(r#"{{"limit":{value}}}"#);
        assert!(check("list_files", &arguments).is_err(), "{value}");
    }
    assert!(check("list_files", r#"{"limit":500,"max_response_bytes":1}"#).is_ok());
    assert!(check("get_object_structure", r#"{"limit":51}"#).is_err());
}
