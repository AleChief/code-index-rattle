//! HTML. Ожидания в `cases/html.txt.expected` напечатаны оригинальным парсером
//! (`rattle/compare/ci_lang_b/expected.py`).

mod common;

use ci_base::types::ParseResult;

fn parse(source: &str) -> ParseResult {
    ci_lang_b::parse("html", source, "test.html").expect("язык поддержан")
}

fn class_names(result: &ParseResult) -> Vec<&str> {
    result.classes.iter().map(|c| c.name.as_str()).collect()
}

#[test]
fn matches_the_original() {
    let count = common::check(
        "html",
        "a.html",
        include_str!("cases/html.txt"),
        include_str!("cases/html.txt.expected"),
    );
    assert!(count >= 15);
}

// Дальше — тесты из parser/html.rs оригинала.

#[test]
fn element_with_id_is_a_class() {
    let r = parse("<!doctype html><html><body><div id=\"cart\">items</div></body></html>");
    assert_eq!(class_names(&r), ["cart"]);
    assert_eq!(r.classes[0].bases.as_deref(), Some("div"));
    assert!(r.classes[0].body.contains("items"));
}

#[test]
fn forms() {
    assert_eq!(
        class_names(&parse("<form id=\"login\"><input name=\"user\"></form>")),
        ["form_login"]
    );
    assert_eq!(
        class_names(&parse(
            "<form name=\"signup\"><input name=\"email\"></form>"
        )),
        ["form_signup"]
    );
    // Без id и имени — номер строки.
    assert_eq!(
        class_names(&parse(
            "<html><body>\n<form>\n  <input name=\"x\">\n</form>\n</body></html>"
        )),
        ["form_2"]
    );
}

#[test]
fn inputs_are_variables() {
    let source = "<form>\n  <input name=\"user\" type=\"text\">\n  <select name=\"country\"><option>RU</option></select>\n  <textarea name=\"comment\"></textarea>\n</form>";
    let r = parse(source);
    let names: Vec<&str> = r.variables.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["user", "country", "comment"]);
}

#[test]
fn links_are_imports() {
    let source = "<a href=\"/foo\">x</a>\n<link href=\"/style.css\" rel=\"stylesheet\">\n<script src=\"/app.js\"></script>\n<img src=\"/logo.png\">";
    let r = parse(source);
    let kinds: Vec<&str> = r.imports.iter().map(|i| i.kind.as_str()).collect();
    assert_eq!(kinds, ["link", "stylesheet", "script", "img"]);
    let modules: Vec<Option<&str>> = r.imports.iter().map(|i| i.module.as_deref()).collect();
    assert_eq!(
        modules,
        [
            Some("/foo"),
            Some("/style.css"),
            Some("/app.js"),
            Some("/logo.png")
        ]
    );
}

#[test]
fn inline_script_and_style_are_functions() {
    let r = parse("<script>const x = 42; fetch('/api');</script>");
    assert_eq!(r.functions.len(), 1);
    assert_eq!(r.functions[0].name, "inline_script_1");
    assert!(r.functions[0].body.contains("fetch"));
    let r = parse("<style>.foo { color: red; }</style>");
    assert_eq!(r.functions[0].name, "inline_style_1");
    assert!(r.functions[0].body.contains("color: red"));
}

#[test]
fn external_script_is_an_import() {
    let r = parse("<script src=\"/cdn/lib.js\"></script>");
    assert!(r.functions.is_empty());
    assert!(r.imports.iter().any(|i| i.kind == "script"));
}

#[test]
fn class_attribute() {
    let r = parse("<div class=\"btn primary large\">click</div>");
    let names: Vec<&str> = r.variables.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["class:btn", "class:primary", "class:large"]);
}

#[test]
fn templates_do_not_break_the_page() {
    let r = parse(
        "<html><body>\n{% if user %}\n  <div id=\"profile\">{{ user.name }}</div>\n{% endif %}\n</body></html>",
    );
    assert_eq!(class_names(&r), ["profile"]);
}

#[test]
fn empty_page() {
    let r = parse("");
    assert!(r.functions.is_empty() && r.classes.is_empty());
}

#[test]
fn nested_elements() {
    assert_eq!(
        class_names(&parse("<div id=\"outer\"><div id=\"inner\">x</div></div>")),
        ["outer", "inner"]
    );
}

/// Незакрытую ячейку закрывает следующая ячейка или строка, а не любой тег внутри неё.
#[test]
fn unclosed_cells_keep_their_content() {
    let r = parse(
        "<table>\n<tr>\n<td id=a>\n<div id=b>x</div>\ny\n<td id=c>\nz<th id=d>\n<p>1\n<tr id=e>\n</table>",
    );
    let places: Vec<(&str, usize, usize)> = r
        .classes
        .iter()
        .map(|c| (c.name.as_str(), c.line_start, c.line_end))
        .collect();
    assert_eq!(
        places,
        [
            ("a", 3, 6),
            ("b", 4, 4),
            ("c", 6, 7),
            ("d", 7, 10),
            ("e", 9, 10)
        ]
    );
}

/// Кусок страницы, чьи закрывающие теги лежат в другом файле (`header.html`): ссылки,
/// классы и поля незакрытых элементов не теряются.
#[test]
fn unclosed_elements_of_a_partial_page_are_kept() {
    let r = parse(
        "<header id=\"top\">\n<nav class=\"menu\">\n<a href=\"/home\">home</a>\n<form id=\"find\">\n<input name=\"q\">\n<a href=\"/next\">\n",
    );
    let places: Vec<(&str, usize, usize, &str)> = r
        .classes
        .iter()
        .map(|c| (c.name.as_str(), c.line_start, c.line_end, c.body.as_str()))
        .collect();
    assert_eq!(
        places,
        [
            ("top", 1, 1, "<header id=\"top\">"),
            ("form_find", 4, 4, "<form id=\"find\">"),
        ]
    );
    let modules: Vec<Option<&str>> = r.imports.iter().map(|i| i.module.as_deref()).collect();
    assert_eq!(modules, [Some("/home"), Some("/next")]);
    let names: Vec<&str> = r.variables.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["class:menu", "q"]);
    let r = parse("<script src=\"a.js\"/>\n<p id=\"after\">x</p>\n");
    assert_eq!(r.imports.len(), 1);
    assert_eq!(class_names(&r), ["after"]);
}
