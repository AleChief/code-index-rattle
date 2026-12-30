//! JavaScript и JSX. Ожидания в `cases/javascript.txt.expected` напечатаны
//! оригинальным парсером (`rattle/compare/ci_lang_b/expected.py`).

mod common;

use ci_base::types::ParseResult;

fn parse(source: &str) -> ParseResult {
    ci_lang_b::parse("javascript", source, "test.js").expect("язык поддержан")
}

#[test]
fn matches_the_original() {
    let count = common::check(
        "javascript",
        "a.js",
        include_str!("cases/javascript.txt"),
        include_str!("cases/javascript.txt.expected"),
    );
    assert!(count >= 82);
}

/// Места, где оригинал теряет вызовы и функции: значения параметров, образцы,
/// `extends f()`, декораторы, стрелка без `;` перед `(`. Ожидания — ответ порта.
#[test]
fn better_than_the_original() {
    let count = common::check(
        "javascript",
        "a.js",
        include_str!("cases/better.javascript.txt"),
        include_str!("cases/better.javascript.txt.expected"),
    );
    assert!(count >= 8);
}

/// JavaScript с типами Flow, как в React: `function f(a: A): B {…}`. Оригинал разбирает его с
/// ошибками, часть функций теряет, а `if` и вызовы записывает функциями. Ожидания — ответ порта.
#[test]
fn flow_types() {
    let count = common::check(
        "javascript",
        "a.js",
        include_str!("cases/flow.javascript.txt"),
        include_str!("cases/flow.javascript.txt.expected"),
    );
    assert!(count >= 10);
}

/// Стрелку скобка с новой строки не вызывает: это другая инструкция.
#[test]
fn an_arrow_ends_at_the_line_end() {
    let source = "const a = () => { f(); }\n(x || y).z();\nclass A { b = x => { g(); }\n [k]() {} }\nconst c = function () { h(); }\n(1);\n";
    let result = ci_lang_b::parse("javascript", source, "a.js").expect("язык поддержан");
    let names: Vec<&str> = result.functions.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["a", "b", "[k]"]);
    let calls: Vec<(&str, &str)> = result
        .calls
        .iter()
        .map(|c| (c.caller.as_str(), c.callee.as_str()))
        .collect();
    assert_eq!(
        calls,
        [("a", "f"), ("<module>", "z"), ("b", "g"), ("<module>", "h")]
    );
}

// Дальше — тесты из parser/javascript.rs оригинала.

#[test]
fn function() {
    let result = parse("function hello(name) {\n  return `Hello ${name}`;\n}\n");
    assert_eq!(result.functions.len(), 1);
    assert_eq!(result.functions[0].name, "hello");
    assert!(!result.functions[0].is_async);
}

#[test]
fn async_function() {
    let result = parse(
        "async function fetchData(url) {\n  const res = await fetch(url);\n  return res.json();\n}\n",
    );
    assert_eq!(result.functions.len(), 1);
    assert_eq!(result.functions[0].name, "fetchData");
    assert!(result.functions[0].is_async);
}

#[test]
fn class() {
    let source = "class Animal {\n  constructor(name) {\n    this.name = name;\n  }\n  speak() {\n    return this.name;\n  }\n}\n";
    let result = parse(source);
    assert_eq!(result.classes.len(), 1);
    assert_eq!(result.classes[0].name, "Animal");
    assert!(!result.functions.is_empty());
}

#[test]
fn arrow() {
    let result = parse("const add = (a, b) => a + b;\n");
    assert_eq!(result.functions.len(), 1);
    assert_eq!(result.functions[0].name, "add");
}

#[test]
fn imports() {
    let result =
        parse("import React from 'react';\nimport { useState, useEffect } from 'react';\n");
    assert!(result.imports.len() >= 2);
}

#[test]
fn class_with_extends() {
    let result = parse("class Dog extends Animal {\n  speak() {\n    return 'Woof!';\n  }\n}\n");
    assert_eq!(result.classes.len(), 1);
    assert_eq!(result.classes[0].name, "Dog");
    assert!(result.classes[0].bases.is_some());
}

#[test]
fn calls() {
    let result = parse("function process() {\n  fetch('url');\n  console.log('done');\n}\n");
    let names: Vec<&str> = result.calls.iter().map(|c| c.callee.as_str()).collect();
    assert_eq!(names, ["fetch", "log"]);
}

/// Повторный экспорт и `import()` — тоже зависимости от модуля (#237).
/// U+2028 и U+2029 кончают строку, а с ней и комментарий.
#[test]
fn line_separator_ends_a_comment() {
    let result = parse("// a\u{2028}import './b';\n// c\u{2029}import './d';\n");
    let modules: Vec<Option<&str>> = result.imports.iter().map(|i| i.module.as_deref()).collect();
    assert_eq!(modules, [Some("./b"), Some("./d")]);
}

/// `defer` и `source` перед именем — не само имя.
#[test]
fn import_phases() {
    let result = parse(
        "import defer * as a from './a';\nimport source b from './b';\nimport source from './c';\nimport defer from './d';\n",
    );
    let imports: Vec<(Option<&str>, Option<&str>, Option<&str>)> = result
        .imports
        .iter()
        .map(|i| (i.module.as_deref(), i.name.as_deref(), i.alias.as_deref()))
        .collect();
    assert_eq!(
        imports,
        [
            (Some("./a"), Some("*"), Some("a")),
            (Some("./b"), Some("b"), None),
            (Some("./c"), Some("source"), None),
            (Some("./d"), Some("defer"), None),
        ]
    );
}

#[test]
fn reexports_and_dynamic_import() {
    let result = parse(
        "export {x, y as z} from 're1';\nexport * from 're2';\nexport * as w from 're3';\nconst d = import('dyn');\nconst n = import(name);\nexport {n};\nexport {} from \"re4\";\nexport { default as 'a b' } from 're5';\n",
    );
    let imports: Vec<(&str, &str, &str, &str, usize)> = result
        .imports
        .iter()
        .map(|i| {
            (
                i.module.as_deref().unwrap_or(""),
                i.name.as_deref().unwrap_or(""),
                i.alias.as_deref().unwrap_or(""),
                i.kind.as_str(),
                i.line,
            )
        })
        .collect();
    assert_eq!(
        imports,
        [
            ("re1", "x", "", "export", 1),
            ("re1", "y", "z", "export", 1),
            ("re2", "*", "", "export", 2),
            ("re3", "*", "w", "export", 3),
            ("dyn", "", "", "import", 4),
            ("re4", "", "", "export", 7),
            ("re5", "default", "a b", "export", 8),
        ]
    );
}
