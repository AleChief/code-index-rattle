//! Результат разбора одного файла. Соответствует `parser/types.rs` оригинала.

use crate::hash::sha256_hex;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParsedFunction {
    pub name: String,
    pub qualified_name: Option<String>,
    pub line_start: usize,
    pub line_end: usize,
    pub args: Option<String>,
    pub return_type: Option<String>,
    pub docstring: Option<String>,
    pub body: String,
    pub is_async: bool,
    pub node_hash: String,
    pub override_type: Option<String>,
    pub override_target: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParsedClass {
    pub name: String,
    pub line_start: usize,
    pub line_end: usize,
    pub bases: Option<String>,
    pub docstring: Option<String>,
    pub body: String,
    pub node_hash: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParsedImport {
    pub module: Option<String>,
    pub name: Option<String>,
    pub alias: Option<String>,
    pub line: usize,
    pub kind: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParsedCall {
    pub caller: String,
    pub callee: String,
    pub line: usize,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParsedVariable {
    pub name: String,
    pub value: Option<String>,
    pub line: usize,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParseIncomplete {
    pub reason: String,
    pub line: Option<usize>,
    pub missing: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParseResult {
    pub functions: Vec<ParsedFunction>,
    pub classes: Vec<ParsedClass>,
    pub imports: Vec<ParsedImport>,
    pub calls: Vec<ParsedCall>,
    pub variables: Vec<ParsedVariable>,
    pub lines_total: usize,
    pub incomplete: Option<ParseIncomplete>,
}

/// Предел глубины рекурсивного обхода (как в оригинале).
pub const MAX_VISIT_DEPTH: usize = 500;

/// Причина неполного разбора: код вложен глубже предела. Текст оригинала.
pub const PARSE_TOO_DEEP: &str =
    "вложенность глубже 500 уровней: вызовы и объявления ниже этого уровня не записаны";

impl ParseResult {
    /// Отмечает, что часть файла вложена глубже предела и не записана.
    pub fn mark_too_deep(&mut self) {
        if self.incomplete.is_none() {
            self.incomplete = Some(ParseIncomplete {
                reason: PARSE_TOO_DEEP.to_string(),
                line: None,
                missing: Vec::new(),
            });
        }
    }
}

/// Хеш узла — SHA-256 его текста.
pub fn node_hash(text: &str) -> String {
    sha256_hex(text.as_bytes())
}

/// NUL-байт в первых 8 КиБ — признак двоичного файла.
pub fn looks_binary(source: &[u8]) -> bool {
    let mut i = 0;
    while i < source.len() && i < 8192 {
        if source[i] == 0 {
            return true;
        }
        i += 1;
    }
    false
}

pub fn empty_parse_result(source: &str) -> ParseResult {
    ParseResult {
        lines_total: source.lines().count(),
        ..ParseResult::default()
    }
}

/// Имя операции C++ в одном виде: `operator <<` и `operator<<` — одно имя. Пробел
/// остаётся только между словами: `operator new[]`, `operator const char*`.
pub fn operator_name(text: &str) -> String {
    let in_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut name = String::new();
    for part in text.split_whitespace() {
        if name.ends_with(in_word) && part.starts_with(in_word) {
            name.push(' ');
        }
        name.push_str(part);
    }
    name
}
