//! Go. Ожидания в `cases/go.txt.expected` напечатаны оригинальным парсером
//! (`rattle/compare/ci_lang_a/expected.py`).

mod common;

use ci_base::types::ParseResult;

fn parse(source: &str) -> ParseResult {
    ci_lang_a::parse("go", source, "test.go").expect("язык поддержан")
}

#[test]
fn matches_the_original() {
    let count = common::check(
        "go",
        "a.go",
        include_str!("cases/go.txt"),
        include_str!("cases/go.txt.expected"),
    );
    assert!(count >= 6);
}

/// Места, где оригинал теряет записи: `var ( … )`, `var a, b`, класс у метода с
/// получателем `*T[K]`, вызов `f[int](x)`. Ожидания — ответ порта.
#[test]
fn better_than_the_original() {
    let count = common::check(
        "go",
        "a.go",
        include_str!("cases/better.go.txt"),
        include_str!("cases/better.go.txt.expected"),
    );
    assert!(count >= 7);
}

#[test]
fn grouped_variables_and_generic_calls() {
    let result = parse(
        "package a\n\nvar (\n\ta, b = 1, f(2, 3)\n\tc, d = pair()\n\te, g int\n)\n\nfunc (s *Set[K]) Add(k K) {\n\tconvert[int](k)\n\thooks[i](k)\n\tx.make[*Row](1)\n}\n",
    );
    let variables: Vec<(&str, Option<&str>, usize)> = result
        .variables
        .iter()
        .map(|v| (v.name.as_str(), v.value.as_deref(), v.line))
        .collect();
    assert_eq!(
        variables,
        [
            ("a", Some("1"), 4),
            ("b", Some("f(2, 3)"), 4),
            ("c", Some("pair()"), 5),
            ("d", Some("pair()"), 5),
            ("e", None, 6),
            ("g", None, 6),
        ]
    );
    assert_eq!(
        result.functions[0].qualified_name.as_deref(),
        Some("Set.Add")
    );
    let callees: Vec<&str> = result.calls.iter().map(|c| c.callee.as_str()).collect();
    assert_eq!(callees, ["f", "pair", "convert", "make"]);
}

// Дальше — тесты из parser/go.rs оригинала.

#[test]
fn function() {
    let result =
        parse("package main\n\nfunc hello(name string) string {\n\treturn \"Hello \" + name\n}\n");
    assert_eq!(result.functions.len(), 1);
    assert_eq!(result.functions[0].name, "hello");
}

#[test]
fn method() {
    let result = parse(
        "package main\n\ntype Server struct {\n\tPort int\n}\n\nfunc (s *Server) Start() error {\n\treturn nil\n}\n",
    );
    assert!(result.classes.iter().any(|c| c.name == "Server"));
    let method = result.functions.iter().find(|f| f.name == "Start");
    assert_eq!(
        method.and_then(|f| f.qualified_name.as_deref()),
        Some("Server.Start")
    );
}

#[test]
fn doc_comment() {
    let result = parse(
        "package main\n\n// Start запускает сервер.\n// Вторая строка комментария.\nfunc Start() {}\n\n// Handler обрабатывает запросы.\ntype Handler interface {\n\tHandle()\n}\n",
    );
    assert_eq!(
        result.functions[0].docstring.as_deref(),
        Some("// Start запускает сервер.\n// Вторая строка комментария.")
    );
    assert_eq!(
        result.classes[0].docstring.as_deref(),
        Some("// Handler обрабатывает запросы.")
    );
}

#[test]
fn interface() {
    let result =
        parse("package main\n\ntype Handler interface {\n\tHandle(req Request) Response\n}\n");
    assert_eq!(result.classes[0].name, "Handler");
    assert_eq!(result.classes[0].bases.as_deref(), Some("interface"));
}

#[test]
fn imports() {
    let result = parse(
        "package main\n\nimport (\n\t\"fmt\"\n\t\"os\"\n\tlog \"github.com/sirupsen/logrus\"\n)\n",
    );
    assert_eq!(result.imports.len(), 3);
}

#[test]
fn constants_and_variables() {
    let result = parse("package main\n\nconst MaxRetries = 3\nvar Debug = false\n");
    assert_eq!(result.variables.len(), 2);
}

#[test]
fn calls() {
    let result = parse("package main\n\nfunc main() {\n\tfmt.Println(\"hello\")\n\tprocess()\n}\n");
    let names: Vec<&str> = result.calls.iter().map(|c| c.callee.as_str()).collect();
    // Имя пакета в вызов не идёт: `Println`, а не `fmt.Println`.
    assert_eq!(names, ["Println", "process"]);
}

/// Параметр типа и длина массива пишутся одинаково: `[T any]` и `[N]`.
#[test]
fn type_parameters_and_array_lengths() {
    let result = parse(
        "package a\ntype A [N]struct{ x int }\ntype B [N]*struct{}\ntype C[T any] struct{ y T }\ntype D[K, V any] struct{}\ntype E[T interface{ F() }] interface{ G() }\n",
    );
    let names: Vec<&str> = result.classes.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["C", "D", "E"]);
}

/// Путь пакета в обратных кавычках такой же, как в двойных.
#[test]
fn raw_import_path() {
    let result = parse("package a\nimport (\n\tr `raw/path`\n\t\"fmt\"\n)\n");
    let imports: Vec<(&str, &str, &str)> = result
        .imports
        .iter()
        .map(|i| {
            (
                i.module.as_deref().unwrap_or(""),
                i.name.as_deref().unwrap_or(""),
                i.alias.as_deref().unwrap_or(""),
            )
        })
        .collect();
    assert_eq!(imports, [("raw", "path", "r"), ("", "fmt", "")]);
}

/// `type R = struct {…}` объявляет тип так же, как `type R struct {…}`.
#[test]
fn struct_alias() {
    let result = parse(
        "package a\ntype R = struct{ c int }\ntype S = string\ntype (\n\tI = interface{ F() }\n\tP = *struct{}\n)\nfunc f() {\n\ttype L = struct{}\n}\n",
    );
    let classes: Vec<(&str, Option<&str>, usize)> = result
        .classes
        .iter()
        .map(|c| (c.name.as_str(), c.bases.as_deref(), c.line_start))
        .collect();
    assert_eq!(
        classes,
        [("R", None, 2), ("I", Some("interface"), 5), ("L", None, 9)]
    );
    assert_eq!(result.classes[0].body, "R = struct{ c int }");
}

/// Длина массива — выражение, и вызовы в ней бывают в любом месте типа.
#[test]
fn calls_in_array_lengths() {
    let source = r#"package a

const names = "abc"

type M [len(names)]int

type T struct {
	a [2][len(names)]int
	f func(int) error
	g Foo[func(int) error]
	h map[[len(names)]int]string
}

type I interface {
	Do(a [len(names)]int) error
	Get() [cap(names)]int
}

type (
	N struct{ b [max(1, 2)]int }
	P [N]int
)

var t struct {
	d [2][len(names)]int
}

func f() {
	type L struct{ c [len(names)]int }
	var x func(a [cap(names)]int) error
	var y map[[max(1, 2)]int]string
	_ = [1]struct{ e [min(1, 2)]int }{}
	_ = t.d
}
"#;
    let result = parse(source);
    let calls: Vec<(&str, Option<&str>, usize)> = result
        .calls
        .iter()
        .map(|c| (c.callee.as_str(), Some(c.caller.as_str()), c.line))
        .collect();
    let module = Some("<module>");
    let f = Some("f");
    assert_eq!(
        calls,
        [
            ("len", module, 5),
            ("len", module, 8),
            ("len", module, 11),
            ("len", module, 15),
            ("cap", module, 16),
            ("max", module, 20),
            ("len", module, 25),
            ("len", f, 29),
            ("cap", f, 30),
            ("max", f, 31),
            ("min", f, 32),
        ]
    );
}

/// Вложенность длин ограничена: глубокий файл разбирается, стек не кончается.
#[test]
fn deep_array_lengths() {
    let mut source = String::from("package a\nvar x ");
    source.push_str(&"struct{ a [f(".repeat(100_000));
    source.push('1');
    source.push_str(&")]int }".repeat(100_000));
    source.push_str("\nfunc g() { _ = ");
    source.push_str(&"struct{ a [f([1]".repeat(100_000));
    source.push_str("int{}");
    source.push_str(&")]int }{}".repeat(100_000));
    source.push_str(" }\n");
    assert!(!parse(&source).calls.is_empty());
}
