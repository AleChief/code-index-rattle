//! Парсеры языков этой группы: BSL (язык 1С), C, C++, C#, PHP, Ruby, Swift.
//!
//! Оригинал разбирает их через tree-sitter. Здесь у каждого языка свой лексер и
//! лёгкий разбор по структуре, который даёт тот же [`ParseResult`]. Что совпадает
//! с оригиналом не полностью — в `DIFFERENCES.md`.

pub mod bsl;
pub mod c;
pub mod csharp;
pub mod outline;
pub mod php;
pub mod ruby;
pub mod swift;
pub mod text;
pub mod tokens;

use ci_base::types::{ParseResult, empty_parse_result, looks_binary};

/// Разбор файла. `None` — язык не из этой группы. Имена языков — как в оригинале
/// (`python`, `csharp`, `bsl`...).
pub fn parse(language: &str, source: &str, _path: &str) -> Option<ParseResult> {
    let known = match language {
        "bsl" | "c" | "cpp" | "csharp" | "php" | "ruby" | "swift" => true,
        _ => false,
    };
    if !known {
        return None;
    }
    if looks_binary(source.as_bytes()) {
        return Some(empty_parse_result(source));
    }
    match language {
        "bsl" => Some(bsl::parse(source)),
        "c" => Some(c::parse(source, false)),
        "cpp" => Some(c::parse(source, true)),
        "csharp" => Some(csharp::parse(source)),
        "php" => Some(php::parse(source)),
        "ruby" => Some(ruby::parse(source)),
        "swift" => Some(swift::parse(source)),
        _ => None,
    }
}
