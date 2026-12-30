//! Атрибуты открывающего тега.

use crate::Attribute;
use crate::scan::is_space;
use crate::text::{resolve, slice};
use std::collections::BTreeSet;

/// До стольких имён повторы ищутся перебором.
const FEW: usize = 8;

/// Что делать с повторами имён и со значениями.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    /// Повторы и нераскрытые значения пропускаются.
    Checked,
    /// Повторы пропускаются, нераскрытое значение — пустая строка.
    Blank,
    /// Повторы остаются, нераскрытое значение — пустая строка.
    Unchecked,
    /// Повторы пропускаются, значения — как записаны в файле.
    Raw,
}

/// Разбирает `text[from..stop]`.
pub fn read(text: &str, from: usize, stop: usize, mode: Mode) -> Vec<Attribute> {
    let bytes = text.as_bytes();
    let stop = if stop > bytes.len() {
        bytes.len()
    } else {
        stop
    };
    let mut out: Vec<Attribute> = Vec::new();
    // Имена запоминаются и у атрибутов без годного значения.
    let mut seen: Vec<String> = Vec::new();
    let mut many: BTreeSet<String> = BTreeSet::new();
    let mut at = from;
    loop {
        at = skip_space(bytes, at, stop);
        if at >= stop {
            return out;
        }
        // Первый знак — часть имени, даже если это `=`.
        let key_start = at;
        at += 1;
        while at < stop && bytes[at] != b'=' && !is_space(bytes[at]) {
            at += 1;
        }
        let name = slice(text, key_start, at);
        at = skip_space(bytes, at, stop);
        if at >= stop {
            return out;
        }
        if bytes[at] != b'=' {
            // Имя без значения; чтение продолжается со следующего слова.
            continue;
        }
        if mode != Mode::Unchecked && !remember(name, &mut seen, &mut many) {
            // `quick-xml` пропускает повтор до первого пробела, даже внутри кавычек.
            at = skip_word(bytes, at, stop);
            continue;
        }
        at = skip_space(bytes, at + 1, stop);
        if at >= stop {
            return out;
        }
        let quote = bytes[at];
        if quote != b'"' && quote != b'\'' {
            at = skip_word(bytes, at, stop);
            continue;
        }
        let value_start = at + 1;
        at = value_start;
        while at < stop && bytes[at] != quote {
            at += 1;
        }
        if at >= stop {
            return out;
        }
        let raw = slice(text, value_start, at);
        let value = match mode {
            Mode::Raw => Some(raw.to_string()),
            Mode::Checked => expand(raw),
            Mode::Blank | Mode::Unchecked => Some(expand(raw).unwrap_or_default()),
        };
        if let Some(value) = value {
            out.push(Attribute {
                name: name.to_string(),
                value,
            });
        }
        at += 1;
    }
}

fn skip_space(bytes: &[u8], from: usize, stop: usize) -> usize {
    let mut at = from;
    while at < stop && is_space(bytes[at]) {
        at += 1;
    }
    at
}

fn skip_word(bytes: &[u8], from: usize, stop: usize) -> usize {
    let mut at = from;
    while at < stop && !is_space(bytes[at]) {
        at += 1;
    }
    at
}

/// `false`, если такое имя в теге уже было.
fn remember(name: &str, seen: &mut Vec<String>, many: &mut BTreeSet<String>) -> bool {
    if seen.len() < FEW {
        let mut i = 0;
        while i < seen.len() {
            if seen[i].as_str() == name {
                return false;
            }
            i += 1;
        }
        seen.push(name.to_string());
        return true;
    }
    if many.is_empty() {
        let mut i = 0;
        while i < seen.len() {
            many.insert(seen[i].clone());
            i += 1;
        }
    }
    many.insert(name.to_string())
}

/// Значение по правилам XML 1.0: пробельные знаки становятся пробелом, сущности
/// раскрываются. `None`, если сущность незнакома или не закрыта.
fn expand(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = String::new();
    let mut at = 0;
    let mut from = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        if byte == b'&' {
            let mut end = at + 1;
            while end < bytes.len() && bytes[end] != b';' {
                end += 1;
            }
            if end >= bytes.len() {
                return None;
            }
            out.push_str(slice(raw, from, at));
            out.push(resolve(slice(raw, at + 1, end))?);
            at = end + 1;
            from = at;
        } else if byte == b'\t' || byte == b'\n' || byte == b'\r' {
            out.push_str(slice(raw, from, at));
            out.push(' ');
            if byte == b'\r' && at + 1 < bytes.len() && bytes[at + 1] == b'\n' {
                at += 1;
            }
            at += 1;
            from = at;
        } else {
            at += 1;
        }
    }
    out.push_str(slice(raw, from, at));
    Some(out)
}
