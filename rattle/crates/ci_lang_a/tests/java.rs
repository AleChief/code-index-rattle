//! Java. Ожидания в `cases/java.txt.expected` напечатаны оригинальным парсером
//! (`rattle/compare/ci_lang_a/expected.py`).

mod common;

use ci_base::types::ParseResult;

fn parse(source: &str) -> ParseResult {
    ci_lang_a::parse("java", source, "Test.java").expect("язык поддержан")
}

fn variables(result: &ParseResult) -> Vec<(&str, Option<&str>)> {
    result
        .variables
        .iter()
        .map(|v| (v.name.as_str(), v.value.as_deref()))
        .collect()
}

/// Кто кого вызывает, по порядку.
fn pairs(result: &ParseResult) -> Vec<(&str, &str)> {
    result
        .calls
        .iter()
        .map(|c| (c.caller.as_str(), c.callee.as_str()))
        .collect()
}

#[test]
fn matches_the_original() {
    let count = common::check(
        "java",
        "a.java",
        include_str!("cases/java.txt"),
        include_str!("cases/java.txt.expected"),
    );
    assert!(count >= 9);
}

// Дальше — тесты из parser/java.rs оригинала.

#[test]
fn class() {
    let result = parse(
        "public class Main {\n  public static void main(String[] args) {\n    System.out.println(\"Hello\");\n  }\n}\n",
    );
    assert_eq!(result.classes.len(), 1);
    assert_eq!(result.classes[0].name, "Main");
    assert_eq!(result.functions.len(), 1);
    assert_eq!(result.functions[0].name, "main");
}

#[test]
fn interface() {
    let result = parse("public interface Runnable {\n  void run();\n}\n");
    assert_eq!(result.classes.len(), 1);
    assert_eq!(result.classes[0].name, "Runnable");
    assert_eq!(result.classes[0].bases.as_deref(), Some("interface"));
}

#[test]
fn imports() {
    let result =
        parse("import java.util.List;\nimport java.util.ArrayList;\npublic class Test {}\n");
    let names: Vec<Option<&str>> = result.imports.iter().map(|i| i.name.as_deref()).collect();
    assert_eq!(names, [Some("List"), Some("ArrayList")]);
}

#[test]
fn qualified_name() {
    let result = parse(
        "public class Calculator {\n  public int add(int a, int b) {\n    return a + b;\n  }\n  public int subtract(int a, int b) {\n    return a - b;\n  }\n}\n",
    );
    assert_eq!(result.classes.len(), 1);
    assert_eq!(result.functions.len(), 2);
    assert_eq!(
        result.functions[0].qualified_name.as_deref(),
        Some("Calculator.add")
    );
}

/// В переменные идут только поля `static` и `final`.
#[test]
fn static_field() {
    let result = parse(
        "public class Config {\n  public static final String HOST = \"localhost\";\n  private int port;\n}\n",
    );
    let names: Vec<&str> = result.variables.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["HOST"]);
}

#[test]
fn calls() {
    let result = parse(
        "public class App {\n  public void run() {\n    System.out.println(\"start\");\n    doWork();\n  }\n  private void doWork() {}\n}\n",
    );
    let names: Vec<&str> = result.calls.iter().map(|c| c.callee.as_str()).collect();
    assert_eq!(names, ["println", "doWork"]);
}

#[test]
fn constant_without_a_value() {
    let result = parse("class A { static final int a = ; }\n");
    assert_eq!(result.variables.len(), 1);
    assert_eq!(result.variables[0].value, None);
}

/// `@interface` попадает в классы, его элементы — в функции, константы интерфейсов —
/// в переменные (#247).
#[test]
fn annotation_type_and_constants() {
    let result = parse(
        r#"
/** Метка. */
@Retention(RetentionPolicy.RUNTIME)
public @interface Mark {
    int LIMIT = 5;
    String value() default "x";
    enum Level { LOW }
}
interface Config {
    int MAX = limit(), MIN = 1;
    void run();
}
"#,
    );
    let classes: Vec<(&str, Option<&str>)> = result
        .classes
        .iter()
        .map(|c| (c.name.as_str(), c.bases.as_deref()))
        .collect();
    assert_eq!(
        classes,
        [
            ("Mark", Some("@interface")),
            ("Level", Some("enum")),
            ("Config", Some("interface")),
        ]
    );
    assert_eq!(
        result.classes[0].docstring.as_deref(),
        Some("/** Метка. */")
    );
    let functions: Vec<(Option<&str>, Option<&str>, Option<&str>, &str)> = result
        .functions
        .iter()
        .map(|f| {
            (
                f.qualified_name.as_deref(),
                f.return_type.as_deref(),
                f.args.as_deref(),
                f.body.as_str(),
            )
        })
        .collect();
    assert_eq!(
        functions,
        [
            (
                Some("Mark.value"),
                Some("String"),
                None,
                "String value() default \"x\";"
            ),
            (Some("Config.run"), Some("void"), Some("()"), "void run();"),
        ]
    );
    assert_eq!(
        variables(&result),
        [
            ("LIMIT", Some("5")),
            ("MAX", Some("limit()")),
            ("MIN", Some("1"))
        ]
    );
    assert_eq!(pairs(&result), [("<module>", "limit")]);
}

/// Вызовы, лямбды и анонимные классы в значении поля попадают в индекс (#248).
#[test]
fn field_initializer_calls() {
    let result = parse(
        r#"
class F {
    int size = load(), rest = other(load());
    static final Runnable TASK = () -> run();
    Object view = new Object() {
        public String toString() { return label(); }
    };
    int[] all = { first(), 2 };
    void after() { last(); }
}
"#,
    );
    assert_eq!(
        pairs(&result),
        [
            ("<module>", "load"),
            ("<module>", "other"),
            ("<module>", "load"),
            ("<module>", "run"),
            ("toString", "label"),
            ("<module>", "first"),
            ("after", "last"),
        ]
    );
    let names: Vec<&str> = result.functions.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["toString", "after"]);
    // Переменной остаётся только поле `static` или `final`.
    assert_eq!(variables(&result), [("TASK", Some("() -> run()"))]);
}
