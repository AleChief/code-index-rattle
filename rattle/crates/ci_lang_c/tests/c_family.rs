//! C и C++. Ожидания в `cases/*.txt` напечатаны оригинальным парсером
//! (`rattle/compare/ci_lang_c/expected.py`).

mod common;

use ci_base::types::ParseResult;
use common::check;

fn parse(language: &str, source: &str) -> ParseResult {
    ci_lang_c::parse(language, source, "file").expect("язык поддержан")
}

#[test]
fn c_matches_the_original() {
    check(
        "c",
        "base.c",
        include_str!("cases/base.c"),
        include_str!("cases/base.c.txt"),
    );
    check(
        "c",
        "macros.c",
        include_str!("cases/macros.c"),
        include_str!("cases/macros.c.txt"),
    );
    check(
        "c",
        "comments.c",
        include_str!("cases/comments.c"),
        include_str!("cases/comments.c.txt"),
    );
}

#[test]
fn cpp_matches_the_original() {
    check(
        "cpp",
        "classes.cpp",
        include_str!("cases/classes.cpp"),
        include_str!("cases/classes.cpp.txt"),
    );
    check(
        "cpp",
        "macros.cpp",
        include_str!("cases/macros.cpp"),
        include_str!("cases/macros.cpp.txt"),
    );
    check(
        "cpp",
        "comments.cpp",
        include_str!("cases/comments.cpp"),
        include_str!("cases/comments.cpp.txt"),
    );
}

/// `x && f(y)` — выражение, а не ссылка на тип `x`.
#[test]
fn logical_and_is_not_a_reference() {
    for language in ["c", "cpp"] {
        let source = "int f(int x) {\n  if (x && g(x)) return 1;\n  for (; x && h(x); ) ;\n  while (x & (k(1) << 2)) ;\n  return x && m(x);\n}\n";
        let mut names = Vec::new();
        for call in parse(language, source).calls {
            names.push(call.callee);
        }
        assert_eq!(names, ["g", "h", "k", "m"], "{language}");
    }
}

// Дальше — тесты из parser/c.rs и parser/cpp.rs оригинала.

#[test]
fn original_c_cases() {
    let result = parse("c", "\nint add(int a, int b) {\n    return a + b;\n}\n");
    assert_eq!(result.functions.len(), 1);
    assert_eq!(result.functions[0].name, "add");

    let result = parse(
        "c",
        "/* Складывает два числа. */\nint add(int a, int b) {\n    return a + b;\n}\n",
    );
    assert_eq!(result.functions.len(), 1);
    assert_eq!(
        result.functions[0].docstring.as_deref(),
        Some("/* Складывает два числа. */")
    );

    let result = parse(
        "c",
        "\nstruct Point {\n    int x;\n    int y;\n};\n\nvoid run() {\n    do_work();\n}\n",
    );
    assert_eq!(result.classes[0].name, "Point");
    assert_eq!(result.calls[0].callee, "do_work");

    let result = parse("c", "#include <stdio.h>\n#include \"local.h\"\n");
    assert_eq!(result.imports.len(), 2);
    assert_eq!(result.imports[0].kind, "include");
}

#[test]
fn original_cpp_cases() {
    let source = "\nclass Widget {\npublic:\n    int compute(int x) {\n        return helper(x);\n    }\n};\n";
    let result = parse("cpp", source);
    assert_eq!(result.classes[0].name, "Widget");
    assert_eq!(result.functions[0].name, "compute");
    assert_eq!(result.calls[0].callee, "helper");

    let result = parse(
        "cpp",
        "\nnamespace app {\n    void start() {\n        init();\n    }\n}\n",
    );
    assert_eq!(result.functions[0].name, "start");
    assert_eq!(result.calls[0].callee, "init");
}

fn class_names(result: &ParseResult) -> Vec<&str> {
    let mut names: Vec<&str> = result.classes.iter().map(|c| c.name.as_str()).collect();
    names.sort();
    names
}

/// Имя из `typedef struct {…} Имя;` — имя типа, как у `struct Имя {…}` (#238).
#[test]
fn typedef_record() {
    let source = "/* Точка */\ntypedef struct {\n    int x;\n} Point;\n\
                  typedef struct Tag { int c; } Named;\n\
                  typedef struct Same { int c; } Same;\n\
                  typedef enum { A, B } Kind;\n\
                  typedef union { int i; float f; } Value, *ValuePtr;\n\
                  typedef struct Later Later;\n\
                  typedef int Number;\n\
                  struct { int q; } variable;\n";
    for language in ["c", "cpp"] {
        let result = parse(language, source);
        assert_eq!(
            class_names(&result),
            ["Kind", "Later", "Named", "Point", "Same", "Tag", "Value"]
        );
        let point = &result.classes[0];
        assert_eq!(point.name, "Point");
        assert_eq!((point.line_start, point.line_end), (2, 4));
        assert_eq!(point.docstring.as_deref(), Some("/* Точка */"));
        assert!(point.body.starts_with("typedef struct {"), "{}", point.body);
        assert!(point.body.ends_with("} Point;"), "{}", point.body);
    }
}

/// Методы безымянной структуры C++ принадлежат имени из `typedef`.
#[test]
fn typedef_record_methods() {
    let source = "typedef struct {\n    int x;\n    int twice() { return dbl(x); }\n} Box;\n";
    let result = parse("cpp", source);
    assert_eq!(result.functions.len(), 1);
    assert_eq!(
        result.functions[0].qualified_name.as_deref(),
        Some("Box::twice")
    );
    assert_eq!(result.calls.len(), 1);
    assert_eq!(result.calls[0].caller, "twice");
}

/// Имя, которое есть только у указателя или массива, — единственное имя типа.
/// Вложенные записи видны в обоих языках.
#[test]
fn typedef_without_plain_name() {
    let source = "typedef struct { int a; } *Handle;\n\
                  typedef struct { int a; } Buf[1];\n\
                  typedef struct Tg { int c; } *TgPtr;\n\
                  typedef struct { struct In { int z; } i; } Out;\n\
                  struct Outer { struct Deep { int z; } d; };\n\
                  typedef struct { int a; } A1, A2;\n\
                  typedef const struct { int q; } Cq;\n\
                  struct { struct Held { int q; } h; } variable;\n";
    for language in ["c", "cpp"] {
        assert_eq!(
            class_names(&parse(language, source)),
            [
                "A1", "A2", "Buf", "Cq", "Deep", "Handle", "Held", "In", "Out", "Outer", "Tg"
            ],
            "{language}"
        );
    }
}

/// `using Имя = struct {…};` объявляет тип так же, как `typedef`.
#[test]
fn using_record() {
    let source = "using U1 = struct { int m() { return g1(); } };\n\
                  using U2 = enum { Z1 };\n\
                  using U3 = struct Nm { int n() { return g2(); } };\n\
                  using U4 = std::vector<int>;\n\
                  class Holder { typedef struct { int hv() { return g3(); } } Inner; };\n\
                  struct { int lone() { return g4(); } } variable;\n";
    let result = parse("cpp", source);
    assert_eq!(
        class_names(&result),
        ["Holder", "Inner", "Nm", "U1", "U2", "U3"]
    );
    let functions: Vec<&str> = result
        .functions
        .iter()
        .map(|f| f.qualified_name.as_deref().unwrap_or(f.name.as_str()))
        .collect();
    assert_eq!(functions, ["U1::m", "Nm::n", "Inner::hv", "lone"]);
    assert_eq!(result.calls.len(), 4);
}

/// Каждое имя из `typedef struct {…} A, B, …;` хранит всё объявление: сумма повторов
/// ограничена.
#[test]
fn many_typedef_names_do_not_eat_memory() {
    let mut source = String::from("typedef struct {");
    source.push_str("int a;".repeat(20_000).as_str());
    source.push_str("} A");
    for i in 0..400 {
        source.push_str(format!(", N{i}").as_str());
    }
    source.push(';');
    let result = parse("c", source.as_str());
    let stored: usize = result.classes.iter().map(|c| c.body.len()).sum();
    assert!(result.classes.len() >= 4, "{}", result.classes.len());
    assert!(stored <= source.len() * 6, "{stored}");
}
