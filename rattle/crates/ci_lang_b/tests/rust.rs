//! Rust. Ожидания в `cases/rust.txt.expected` напечатаны оригинальным парсером
//! (`rattle/compare/ci_lang_b/expected.py`).

mod common;

use ci_base::types::ParseResult;

fn parse(source: &str) -> ParseResult {
    ci_lang_b::parse("rust", source, "test.rs").expect("язык поддержан")
}

#[test]
fn matches_the_original() {
    let count = common::check(
        "rust",
        "a.rs",
        include_str!("cases/rust.txt"),
        include_str!("cases/rust.txt.expected"),
    );
    assert!(count >= 20);
}

// Дальше — тесты из parser/rust_lang.rs оригинала.

#[test]
fn function_with_docstring() {
    let result = parse("\n/// Вычислить сумму\nfn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n");
    assert_eq!(result.functions.len(), 1);
    assert_eq!(result.functions[0].name, "add");
    assert!(result.functions[0].docstring.is_some());
}

#[test]
fn struct_and_impl() {
    let source = "\npub struct Storage {\n    conn: Connection,\n}\n\nimpl Storage {\n    pub fn new() -> Self {\n        Self { conn: Connection::open_in_memory().unwrap() }\n    }\n\n    pub fn get_stats(&self) -> Result<Stats> {\n        todo!()\n    }\n}\n";
    let result = parse(source);
    assert!(result.classes.iter().any(|c| c.name == "Storage"));
    assert!(result.functions.len() >= 2);
    assert!(
        result
            .functions
            .iter()
            .any(|f| f.qualified_name.as_deref() == Some("Storage::new"))
    );
}

#[test]
fn uses() {
    let result =
        parse("\nuse std::path::Path;\nuse crate::storage::Storage;\nuse anyhow::Result;\n");
    assert!(result.imports.len() >= 3);
}

/// В граф вызовов идут имена функций, а не текст выражения.
#[test]
fn calls_are_plain_names() {
    let source = "\nfn run(&self, x: &str) -> Result<()> {\n    let blob = Self::compress(x)\n        .context(\"compress\")?;\n    Storage::open_file(&self.path)?;\n    self.registry.lookup(x).unwrap();\n    (self.callback)();\n    Ok(())\n}\n";
    let result = parse(source);
    let names: Vec<&str> = result.calls.iter().map(|c| c.callee.as_str()).collect();
    for expected in ["compress", "context", "open_file", "lookup", "unwrap"] {
        assert!(names.contains(&expected), "{expected} не найден: {names:?}");
    }
    assert!(
        !names
            .iter()
            .any(|n| n.contains('(') || n.contains('\n') || n.contains("::")),
        "{names:?}"
    );
}

#[test]
fn async_function() {
    let source = "\nasync fn fetch_data(url: &str) -> Result<String> {\n    let resp = reqwest::get(url).await?;\n    Ok(resp.text().await?)\n}\n";
    let result = parse(source);
    assert_eq!(result.functions.len(), 1);
    assert!(result.functions[0].is_async);
}

#[test]
fn enum_and_trait() {
    let source = "\npub enum FileCategory {\n    Code(String),\n    Text,\n    Binary,\n}\n\npub trait LanguageParser: Send + Sync {\n    fn language_name(&self) -> &str;\n    fn parse(&self, source: &str) -> Result<()>;\n}\n";
    let result = parse(source);
    assert!(result.classes.iter().any(|c| c.name == "FileCategory"));
    assert!(result.classes.iter().any(|c| c.name == "LanguageParser"));
}

/// Модуль попадает в индекс и с телом, и без тела, а его содержимое не теряется.
#[test]
fn modules() {
    let source = "\npub mod storage;\n\nmod helpers {\n    pub fn helper() -> u32 {\n        42\n    }\n\n    pub struct Inner {\n        pub field: u32,\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn works() {}\n}\n";
    let result = parse(source);
    let mods: Vec<&str> = result
        .classes
        .iter()
        .filter(|c| c.bases.as_deref() == Some("mod"))
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(mods, ["storage", "helpers", "tests"]);
    assert!(result.functions.iter().any(|f| f.name == "helper"));
    assert!(result.classes.iter().any(|c| c.name == "Inner"));
}

#[test]
fn const_and_static() {
    let result =
        parse("\nconst MAX_SIZE: usize = 1024;\nstatic COUNTER: AtomicU64 = AtomicU64::new(0);\n");
    assert!(result.variables.len() >= 2);
    assert!(result.variables.iter().any(|v| v.name == "MAX_SIZE"));
}

// Тесты из parser/callee.rs.

#[test]
fn plain_names() {
    use ci_lang_b::text::is_plain_name;
    for name in ["compress_content", "ЗначениеРеквизита", "empty?", "$fn"] {
        assert!(is_plain_name(name), "{name}");
    }
    for name in [
        "Self::compress_content(&x)",
        "json.dumps",
        "f(1)\n    .context",
        "",
    ] {
        assert!(!is_plain_name(name), "{name}");
    }
}

/// Модуль, имя и псевдоним каждого импорта.
fn imports(source: &str) -> Vec<(String, String, String)> {
    let mut found = Vec::new();
    for import in &parse(source).imports {
        found.push((
            import.module.clone().unwrap_or_default(),
            import.name.clone().unwrap_or_default(),
            import.alias.clone().unwrap_or_default(),
        ));
    }
    found
}

/// Группы `use` раскрываются, псевдоним отделён от имени (#237).
#[test]
fn use_groups_aliases_and_globs() {
    let cases: [(&str, &[(&str, &str, &str)]); 16] = [
        (
            "use std::{fs, io::{self, Read as R}};",
            &[
                ("std", "fs", ""),
                ("std", "io", ""),
                ("std::io", "Read", "R"),
            ],
        ),
        (
            "pub use std::collections::{\n    HashMap, // карта\n    HashSet,\n};",
            &[
                ("std::collections", "HashMap", ""),
                ("std::collections", "HashSet", ""),
            ],
        ),
        ("use a::b as c;", &[("a", "b", "c")]),
        ("use foo as bar;", &[("", "foo", "bar")]),
        ("use a::d::*;", &[("a::d", "*", "")]),
        (
            "use a::{b::{c1, d1}, *};",
            &[("a::b", "c1", ""), ("a::b", "d1", ""), ("a", "*", "")],
        ),
        ("use {a::b, c};", &[("a", "b", ""), ("", "c", "")]),
        ("use a::b::{self as x};", &[("a", "b", "x")]),
        // Прежние формы не меняются.
        ("use serde;", &[("", "serde", "")]),
        ("use crate::x::Y;", &[("crate::x", "Y", "")]),
        ("use ::abs::p;", &[("::abs", "p", "")]),
        // Ещё формы: сырое имя, `_`, макропеременная, пустая группа, комментарий.
        ("use r#type::r#fn as _;", &[("r#type", "r#fn", "_")]),
        (
            "macro_rules! m { () => {} } use $crate::a::B;",
            &[("$crate::a", "B", "")],
        ),
        ("use a::{};", &[]),
        ("use super::super::{a};", &[("super::super", "a", "")]),
        ("use a::{/* b, */ c,};", &[("a", "c", "")]),
    ];
    for (source, expected) in cases {
        let expected: Vec<(String, String, String)> = expected
            .iter()
            .map(|(m, n, a)| (m.to_string(), n.to_string(), a.to_string()))
            .collect();
        assert_eq!(imports(source), expected, "{source}");
    }
}

/// Внешний крейт — тоже импорт.
#[test]
fn extern_crate() {
    let result =
        parse("extern crate alloc;\n#[macro_use]\npub extern crate core as c2;\nfn f() { g(); }\n");
    let found: Vec<(Option<&str>, Option<&str>, Option<&str>, &str, usize)> = result
        .imports
        .iter()
        .map(|i| {
            (
                i.module.as_deref(),
                i.name.as_deref(),
                i.alias.as_deref(),
                i.kind.as_str(),
                i.line,
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            (None, Some("alloc"), None, "extern crate", 1),
            (None, Some("core"), Some("c2"), "extern crate", 3),
        ]
    );
    assert_eq!(result.functions.len(), 1);
}

/// `union` — тип, как `struct`.
#[test]
fn union_is_a_type() {
    let result = parse("/// Биты\nunion Bits { i: u32, f: f32 }\nlet union = 1;\n");
    assert_eq!(result.classes.len(), 1);
    assert_eq!(result.classes[0].name, "Bits");
    assert_eq!(result.classes[0].bases, None);
    assert!(result.classes[0].docstring.is_some());
}
