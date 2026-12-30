//! Парсеры языков этой группы: Rust, JavaScript (JSX), TypeScript (TSX), HTML.
//!
//! Оригинал разбирает их через tree-sitter. Здесь вместо него лексер и
//! рекурсивный спуск с пределом глубины; они строят дерево той же вложенности
//! (`tree.rs`), а обход дерева повторяет обход оригинала.

pub mod html;
pub mod js_class;
pub mod js_expr;
pub mod js_lexer;
pub mod js_semicolon;
pub mod js_stmt;
pub mod js_types;
pub mod js_visit;
pub mod rust_expr;
pub mod rust_lang;
pub mod rust_lexer;
pub mod rust_macros;
pub mod rust_types;
pub mod rust_use;
pub mod rust_visit;
pub mod text;
pub mod tree;

use ci_base::types::ParseResult;

/// Разбор файла. `None` — язык не из этой группы. Имена языков — как в оригинале
/// (`python`, `csharp`, `bsl`...).
pub fn parse(language: &str, source: &str, path: &str) -> Option<ParseResult> {
    match language {
        "rust" => Some(rust_visit::parse_rust(source)),
        "javascript" => Some(js_visit::parse_javascript(source)),
        "typescript" => Some(js_visit::parse_typescript(source, path.ends_with(".tsx"))),
        "html" => Some(html::parse_html(source)),
        _ => None,
    }
}
