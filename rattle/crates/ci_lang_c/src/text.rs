//! Общий слой лексеров: токены, срезы текста, парные скобки, имена.
//!
//! Все функции работают по байтам и не паникуют на любом вводе: срезы берутся
//! через `get`, а индексы проверяются.

use ci_base::lines::LineIndex;
use ci_base::types::{ParseResult, ParsedCall};

/// Нет токена (для полей-индексов).
pub const NONE: usize = usize::MAX;

/// Текст между байтами. Пустой, если границы негодны.
pub fn slice(source: &str, start: usize, end: usize) -> &str {
    if start >= end {
        return "";
    }
    match source.get(start..end) {
        Some(text) => text,
        None => "",
    }
}

/// Сколько байт имени повторяют другие записи. Имя функции хранит каждый её вызов,
/// имя класса — каждый метод: имя в полфайла заняло бы гигабайты.
const MAX_OWNER: usize = 500;

/// Начало имени не длиннее `MAX_OWNER` байт.
pub fn owner_name(text: &str) -> &str {
    if text.len() <= MAX_OWNER {
        return text;
    }
    let mut end = MAX_OWNER;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    slice(text, 0, end)
}

/// Байт по смещению; 0 за концом текста.
pub fn at(bytes: &[u8], offset: usize) -> u8 {
    if offset < bytes.len() {
        bytes[offset]
    } else {
        0
    }
}

/// Длина символа UTF-8 по первому байту (не меньше 1).
pub fn char_len(byte: u8) -> usize {
    if byte < 0xC0 {
        1
    } else if byte < 0xE0 {
        2
    } else if byte < 0xF0 {
        3
    } else {
        4
    }
}

/// Следующая граница символа после `offset`.
pub fn next_char(bytes: &[u8], offset: usize) -> usize {
    let mut next = offset + 1;
    while next < bytes.len() && bytes[next] & 0xC0 == 0x80 {
        next += 1;
    }
    next
}

/// Совпадает ли текст с позиции `offset` с образцом.
pub fn starts_at(bytes: &[u8], offset: usize, pattern: &[u8]) -> bool {
    if offset > bytes.len() || bytes.len() - offset < pattern.len() {
        return false;
    }
    let mut i = 0;
    while i < pattern.len() {
        if bytes[offset + i] != pattern[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Конец строки: позиция `\n` либо конец текста.
pub fn line_end(bytes: &[u8], offset: usize) -> usize {
    let mut i = offset;
    while i < bytes.len() && bytes[i] != b'\n' {
        i += 1;
    }
    i
}

/// Байт имени: латиница, цифры, `_` и всё нелатинское.
pub fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80
}

pub fn is_name_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte >= 0x80
}

pub fn is_space(byte: u8) -> bool {
    byte == b' ' || byte == b'\t' || byte == b'\r' || byte == b'\n' || byte == 0x0B || byte == 0x0C
}

/// Пробел вне ASCII в позиции `offset`: неразрывный, BOM посреди файла, U+2028 и
/// прочие, которые грамматики оригинала пропускают наравне с обычным. Длина в байтах
/// либо 0.
pub fn wide_space(bytes: &[u8], offset: usize) -> usize {
    let second = at(bytes, offset + 1);
    let third = at(bytes, offset + 2);
    match at(bytes, offset) {
        0xC2 if second == 0xA0 || second == 0x85 => 2,
        0xE1 if (second == 0x9A && third == 0x80) || (second == 0xA0 && third == 0x8E) => 3,
        0xE2 if second == 0x80 && matches!(third, 0x80..=0x8B | 0xA8 | 0xA9 | 0xAF) => 3,
        0xE2 if second == 0x81 && (third == 0x9F || third == 0xA0) => 3,
        0xE3 if second == 0x80 && third == 0x80 => 3,
        0xEF if second == 0xBB && third == 0xBF => 3,
        _ => 0,
    }
}

/// Конец байтов имени с позиции `from`: пробел вне ASCII в имя не входит.
pub fn name_end(bytes: &[u8], from: usize) -> usize {
    let mut i = from;
    while i < bytes.len() && is_name_byte(bytes[i]) {
        if bytes[i] >= 0xC2 && wide_space(bytes, i) > 0 {
            break;
        }
        i += 1;
    }
    i
}

/// Годится ли строка на роль имени функции: один идентификатор; хвостовые `?`
/// и `!` допустимы (Ruby).
pub fn is_plain_name(text: &str) -> bool {
    let core = text.trim_end_matches(['?', '!']);
    if core.is_empty() {
        return false;
    }
    for c in core.chars() {
        if !(c.is_alphanumeric() || c == '_' || c == '$') {
            return false;
        }
    }
    true
}

/// Не больше 200 символов — предел значения переменной в оригинале.
pub fn truncate_200(text: &str) -> String {
    let mut out = String::new();
    let mut count = 0;
    for c in text.chars() {
        if count == 200 {
            break;
        }
        out.push(c);
        count += 1;
    }
    out
}

/// Вызов вместе с границами его узла: порядок записи вызовов в оригинале — обход
/// дерева сверху вниз, то есть по началу узла, а при равных началах — от внешнего.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CallSpan {
    pub start: usize,
    pub end: usize,
    pub caller: String,
    pub callee: String,
}

/// Разложить вызовы в порядке обхода дерева и перевести смещения в строки.
pub fn finish_calls(result: &mut ParseResult, mut calls: Vec<CallSpan>, lines: &LineIndex) {
    let mut order: Vec<(usize, usize, usize)> = Vec::new();
    let mut i = 0;
    while i < calls.len() {
        order.push((calls[i].start, usize::MAX - calls[i].end, i));
        i += 1;
    }
    order.sort();
    for key in order {
        let call = &mut calls[key.2];
        result.calls.push(ParsedCall {
            caller: std::mem::take(&mut call.caller),
            callee: std::mem::take(&mut call.callee),
            line: lines.line_of(call.start),
        });
    }
}
