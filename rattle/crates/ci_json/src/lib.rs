//! JSON без внешних зависимостей: значение, разбор, печать как у `serde_json`.
//!
//! Разбор строгий (RFC 8259) и не паникует ни на каком вводе. Тексты ошибок и их
//! место совпадают с `serde_json`; известные отличия — в `DIFFERENCES.md`.

mod parse;
mod print;

use std::fmt;

/// Объект хранит поля в порядке вставки. У `serde_json` оригинала `preserve_order`
/// выключен, и `Value` сортирует ключи: где оригинал строит ответ через `Value`
/// (`json!`), вызовите перед печатью `sort_keys`. Структуры он печатает в порядке полей.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

/// Глубже `sort_keys` не спускается.
const SORT_DEPTH: usize = 128;

fn sort_keys_within(value: &mut Json, depth: usize) {
    if depth == 0 {
        return;
    }
    match value {
        Json::Array(items) => {
            for item in items.iter_mut() {
                sort_keys_within(item, depth - 1);
            }
        }
        Json::Object(fields) => {
            fields.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
            for field in fields.iter_mut() {
                sort_keys_within(&mut field.1, depth - 1);
            }
        }
        _ => {}
    }
}

/// Ошибка разбора. `offset` — место байта, на котором разбор остановился,
/// или длина текста, если он оборвался.
#[derive(Debug, Clone, PartialEq)]
pub struct JsonError {
    pub message: String,
    pub offset: usize,
}

impl JsonError {
    /// Ошибка с номером строки и столбца, слово в слово как у `serde_json`.
    /// `text` — тот же текст, который разбирали.
    pub fn describe(&self, text: &str) -> String {
        let bytes = text.as_bytes();
        let mut end = self.offset.saturating_add(1);
        if end > bytes.len() {
            end = bytes.len();
        }
        let mut line = 1usize;
        let mut column = 0usize;
        let mut at = 0;
        while at < end {
            if bytes[at] == b'\n' {
                line += 1;
                column = 0;
            } else {
                column += 1;
            }
            at += 1;
        }
        format!("{} at line {} column {}", self.message, line, column)
    }
}

impl fmt::Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at byte {}", self.message, self.offset)
    }
}

impl Json {
    pub fn parse(text: &str) -> Result<Json, JsonError> {
        parse::document(text)
    }
    /// Компактная запись, как `serde_json::to_string`.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        print::value(&mut out, self);
        out
    }
    /// Расставляет ключи всех объектов по возрастанию байтов — в том порядке,
    /// в каком их держит `serde_json::Value` без `preserve_order`.
    pub fn sort_keys(&mut self) {
        sort_keys_within(self, SORT_DEPTH);
    }
    pub fn text(value: &str) -> Json {
        Json::String(value.to_string())
    }
    pub fn get(&self, key: &str) -> Option<&Json> {
        if let Json::Object(fields) = self {
            for field in fields {
                if field.0 == key {
                    return Some(&field.1);
                }
            }
        }
        None
    }
    pub fn is_null(&self) -> bool {
        match self {
            Json::Null => true,
            _ => false,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(text) => Some(text.as_str()),
            _ => None,
        }
    }
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Json::Int(value) => Some(*value),
            _ => None,
        }
    }
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Int(value) => Some(*value as f64),
            Json::Float(value) => Some(*value),
            _ => None,
        }
    }
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Json::Bool(value) => Some(*value),
            _ => None,
        }
    }
    pub fn as_array(&self) -> Option<&Vec<Json>> {
        match self {
            Json::Array(items) => Some(items),
            _ => None,
        }
    }
    pub fn as_object(&self) -> Option<&Vec<(String, Json)>> {
        match self {
            Json::Object(fields) => Some(fields),
            _ => None,
        }
    }
}
