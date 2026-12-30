//! TypeScript и TSX. Ожидания в `cases/*.expected` напечатаны оригинальным
//! парсером (`rattle/compare/ci_lang_b/expected.py`).

mod common;

use ci_base::types::ParseResult;

fn parse(source: &str, path: &str) -> ParseResult {
    ci_lang_b::parse("typescript", source, path).expect("язык поддержан")
}

#[test]
fn typescript_matches_the_original() {
    let count = common::check(
        "typescript",
        "a.ts",
        include_str!("cases/typescript.txt"),
        include_str!("cases/typescript.txt.expected"),
    );
    assert!(count >= 68);
}

/// Места, где оригинал теряет вызовы: `@Component({…}) class`, `extends f()`,
/// значения параметров, `` a<T>`…` ``. Ожидания — ответ порта.
#[test]
fn better_than_the_original() {
    let count = common::check(
        "typescript",
        "a.ts",
        include_str!("cases/better.typescript.txt"),
        include_str!("cases/better.typescript.txt.expected"),
    );
    assert!(count >= 8);
}

/// Функции из типа параметра объявлениями не считаются.
#[test]
fn types_of_parameters_are_not_visited() {
    let source = "interface I extends Omit<typeof import(\"a\"), string> {}\nfunction f(a: { b(): void }, c: import(\"d\").E = g()) {}\n";
    let result = ci_lang_b::parse("typescript", source, "a.ts").expect("язык поддержан");
    assert_eq!(result.functions.len(), 1);
    assert!(result.imports.is_empty());
    assert_eq!(result.calls.len(), 1);
    assert_eq!(result.calls[0].callee, "g");
}

#[test]
fn tsx_matches_the_original() {
    let count = common::check(
        "typescript",
        "a.tsx",
        include_str!("cases/tsx.txt"),
        include_str!("cases/tsx.txt.expected"),
    );
    assert!(count >= 7);
}

// Дальше — тесты из parser/typescript.rs оригинала.

#[test]
fn function() {
    let result = parse(
        "function greet(name: string): string {\n  return `Hello, ${name}`;\n}\n",
        "test.ts",
    );
    assert_eq!(result.functions.len(), 1);
    assert_eq!(result.functions[0].name, "greet");
}

#[test]
fn interface() {
    let result = parse(
        "interface User {\n  name: string;\n  age: number;\n}\n",
        "test.ts",
    );
    assert_eq!(result.classes.len(), 1);
    assert_eq!(result.classes[0].name, "User");
    assert_eq!(result.classes[0].bases.as_deref(), Some("interface"));
}

#[test]
fn class() {
    let source = "class Service {\n  private name: string;\n  constructor(name: string) {\n    this.name = name;\n  }\n  getName(): string {\n    return this.name;\n  }\n}\n";
    let result = parse(source, "test.ts");
    assert_eq!(result.classes.len(), 1);
    assert_eq!(result.classes[0].name, "Service");
    assert!(!result.functions.is_empty());
}

#[test]
fn type_alias() {
    let result = parse("type UserId = string | number;\n", "test.ts");
    assert_eq!(result.classes.len(), 1);
    assert_eq!(result.classes[0].name, "UserId");
}

#[test]
fn arrow() {
    let result = parse(
        "const multiply = (a: number, b: number): number => a * b;\n",
        "test.ts",
    );
    assert_eq!(result.functions.len(), 1);
    assert_eq!(result.functions[0].name, "multiply");
}

#[test]
fn tsx_file() {
    let result = parse(
        "import React from 'react';\nfunction App() {\n  return <div>Hello</div>;\n}\n",
        "test.tsx",
    );
    assert!(result.functions.iter().any(|f| f.name == "App"));
}

/// `<T>x` в .ts — приведение типа, а в .tsx — тег.
#[test]
fn extension_chooses_the_dialect() {
    let source = "const a = <T>f(1);\n";
    assert_eq!(parse(source, "a.ts").calls.len(), 1);
    assert_eq!(parse(source, "a.tsx").calls.len(), 0);
}

/// Повторный экспорт, `import()`, `import x = require()` и псевдоним пространства имён
/// (#237).
#[test]
fn reexports_and_import_equals() {
    let result = parse(
        "export {x, y as z} from 're1';\nexport * from 're2';\nexport * as w from 're3';\nconst d = import('dyn');\nimport fs = require('fs');\nimport al = NS.Inner;\nimport 'side';\nexport type {T} from 're4';\nexport import b = require('c');\n",
        "a.ts",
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
            ("fs", "fs", "", "import", 5),
            ("NS.Inner", "", "al", "import", 6),
            ("side", "", "", "import", 7),
            ("re4", "T", "", "export", 8),
            ("c", "b", "", "import", 9),
        ]
    );
}
