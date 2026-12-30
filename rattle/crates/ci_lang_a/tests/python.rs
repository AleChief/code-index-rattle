//! Python. Ожидания в `cases/python.txt.expected` напечатаны оригинальным
//! парсером (`rattle/compare/ci_lang_a/expected.py`).

mod common;

use ci_base::types::ParseResult;

fn parse(source: &str) -> ParseResult {
    ci_lang_a::parse("python", source, "test.py").expect("язык поддержан")
}

fn callees(result: &ParseResult) -> Vec<&str> {
    result.calls.iter().map(|c| c.callee.as_str()).collect()
}

#[test]
fn matches_the_original() {
    let count = common::check(
        "python",
        "a.py",
        include_str!("cases/python.txt"),
        include_str!("cases/python.txt.expected"),
    );
    assert!(count >= 11);
}

/// Места, где оригинал теряет вызовы: `*f()`, значения параметров, основания
/// класса, аннотации, `type(x).a = 1`. Ожидания — ответ порта.
#[test]
fn better_than_the_original() {
    let count = common::check(
        "python",
        "a.py",
        include_str!("cases/better.python.txt"),
        include_str!("cases/better.python.txt.expected"),
    );
    assert!(count >= 9);
}

/// Значения параметров вычисляет тот, кто выполняет `def`, а не сама функция.
#[test]
fn calls_in_headers_and_after_a_star() {
    let result = parse(
        "class A(make(1), metaclass=meta()):\n    def f(self, a: kind(2) = value(3)) -> ret(): body()\n\ndef g():\n    def h(a=inner()): pass\n    x = [*one()]\n    print(1, *two(), **three())\n    return *four().five(), *six()\n",
    );
    let found: Vec<(&str, &str)> = result
        .calls
        .iter()
        .map(|c| (c.caller.as_str(), c.callee.as_str()))
        .collect();
    let expected = vec![
        ("<module>", "make"),
        ("<module>", "meta"),
        ("<module>", "kind"),
        ("<module>", "value"),
        ("<module>", "ret"),
        ("f", "body"),
        ("g", "inner"),
        ("g", "one"),
        ("g", "print"),
        ("g", "two"),
        ("g", "three"),
        ("g", "five"),
        ("g", "four"),
        ("g", "six"),
    ];
    assert_eq!(found, expected);
}

// Дальше — тесты из parser/python.rs оригинала.

#[test]
fn simple_function() {
    let result = parse(
        "\ndef hello(name: str) -> str:\n    \"\"\"Приветствие.\"\"\"\n    return f\"Hello, {name}!\"\n",
    );
    assert_eq!(result.functions.len(), 1);
    assert_eq!(result.functions[0].name, "hello");
    assert!(result.functions[0].docstring.is_some());
    assert!(!result.functions[0].is_async);
}

#[test]
fn class_with_methods() {
    let result = parse(
        "\nclass MyClass(Base):\n    \"\"\"Мой класс.\"\"\"\n\n    def method_one(self):\n        pass\n\n    def method_two(self, x):\n        return x * 2\n",
    );
    assert_eq!(result.classes.len(), 1);
    assert_eq!(result.classes[0].name, "MyClass");
    let names: Vec<Option<&str>> = result
        .functions
        .iter()
        .map(|f| f.qualified_name.as_deref())
        .collect();
    assert_eq!(
        names,
        [Some("MyClass.method_one"), Some("MyClass.method_two")]
    );
}

#[test]
fn imports() {
    let result = parse(
        "\nimport os\nimport sys\nfrom os.path import join, exists\nfrom django.db import models as db_models\n",
    );
    assert!(result.imports.len() >= 4);
}

#[test]
fn calls() {
    let result = parse(
        "\ndef process():\n    data = fetch_data()\n    result = transform(data)\n    save(result)\n\nprint(\"done\")\n",
    );
    assert!(result.calls.len() >= 4);
    let print = result.calls.iter().find(|c| c.callee == "print");
    assert_eq!(print.map(|c| c.caller.as_str()), Some("<module>"));
}

/// Цепочка `json.dumps(payload).encode()` даёт два ребра с именами методов, а не
/// одно с текстом выражения.
#[test]
fn calls_are_plain_names() {
    let result = parse(
        "\ndef post(payload):\n    body = json.dumps(payload).encode()\n    handlers[0]()\n    return body\n",
    );
    let names = callees(&result);
    assert!(names.contains(&"dumps"), "{names:?}");
    assert!(names.contains(&"encode"), "{names:?}");
    assert!(
        !names.iter().any(|n| n.contains('(') || n.contains('.')),
        "{names:?}"
    );
}

#[test]
fn async_function() {
    let result =
        parse("\nasync def fetch(url):\n    response = await get(url)\n    return response\n");
    assert_eq!(result.functions.len(), 1);
    assert!(result.functions[0].is_async);
}

#[test]
fn module_variables() {
    let result = parse(
        "\nMAX_RETRIES = 3\nAPI_URL = \"https://api.example.com\"\nDEBUG = True\n\ndef main():\n    local_var = 42\n",
    );
    let names: Vec<&str> = result.variables.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["MAX_RETRIES", "API_URL", "DEBUG"]);
}

/// Предел вложенности считает открытые блоки, а не все функции файла.
#[test]
fn many_functions_in_a_row() {
    let mut source = String::new();
    for number in 0..300 {
        source.push_str(&format!("def f{number}():\n    g{number}()\n"));
    }
    let result = parse(source.as_str());
    assert_eq!(result.functions.len(), 300);
    assert_eq!(result.calls[299].caller, "f299");
}

/// `from __future__` грамматика отдаёт отдельным узлом, а импорт это такой же.
#[test]
fn future_import() {
    let result = parse(
        "from __future__ import annotations, division as d\nfrom __future__ import (\n    print_function,\n)\nfrom a import b\n",
    );
    let imports: Vec<(&str, &str, &str, usize)> = result
        .imports
        .iter()
        .map(|i| {
            (
                i.module.as_deref().unwrap_or(""),
                i.name.as_deref().unwrap_or(""),
                i.alias.as_deref().unwrap_or(""),
                i.line,
            )
        })
        .collect();
    assert_eq!(
        imports,
        [
            ("__future__", "annotations", "", 1),
            ("__future__", "division", "d", 1),
            ("__future__", "print_function", "", 2),
            ("a", "b", "", 5),
        ]
    );
}
