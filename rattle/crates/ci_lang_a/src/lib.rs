//! Парсеры языков этой группы: Python, Go, Java.
//!
//! Оригинал строит дерево tree-sitter и обходит его. Здесь дерева нет: лексер
//! режет файл на лексемы и сразу сопоставляет скобки, а разбор языка идёт по
//! лексемам одним проходом с явным стеком. Рекурсии нет, поэтому глубина
//! вложенности в файле не может переполнить стек вызовов.

mod c_lexer;
mod chain;
mod go;
mod go_types;
mod java;
mod java_members;
mod python;
mod python_calls;
mod python_lexer;
mod token;

use ci_base::types::{ParseResult, empty_parse_result, looks_binary};

/// Разбор файла. `None` — язык не из этой группы. Имена языков — как в оригинале
/// (`python`, `csharp`, `bsl`...).
///
/// Ведёт себя как `parse_guarded` оригинала: файл с NUL-байтом в начале — не
/// исходник, для него результат пустой.
pub fn parse(language: &str, source: &str, _path: &str) -> Option<ParseResult> {
    if language != "python" && language != "go" && language != "java" {
        return None;
    }
    if looks_binary(source.as_bytes()) {
        return Some(empty_parse_result(source));
    }
    if language == "python" {
        return Some(python::parse(source));
    }
    if language == "go" {
        return Some(go::parse(source));
    }
    Some(java::parse(source))
}
