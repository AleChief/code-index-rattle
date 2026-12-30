//! Разбор JSON.
//!
//! Каждая функция получает весь текст и место `at`, с которого читать, и сдвигает
//! его за прочитанное. Порядок проверок повторяет `serde_json`, чтобы совпадали
//! и текст ошибки, и её место.

use crate::{Json, JsonError};
use std::collections::BTreeMap;

/// Предел вложенности `serde_json`: 127 уровней разбираются, на 128-м ошибка.
const DEPTH: usize = 128;

/// До стольких полей повторы ключей ищутся перебором.
const SMALL_OBJECT: usize = 16;

fn error(message: &str, offset: usize) -> JsonError {
    JsonError {
        message: message.to_string(),
        offset,
    }
}

/// Байт по месту `at`; за концом текста — 0. Нулевой байт не начинает ни одного
/// значения, а где конец отличается от него, длину проверяют отдельно.
fn peek(bytes: &[u8], at: usize) -> u8 {
    if at < bytes.len() { bytes[at] } else { 0 }
}

fn is_digit(byte: u8) -> bool {
    byte >= b'0' && byte <= b'9'
}

fn skip_space(bytes: &[u8], at: &mut usize) {
    while *at < bytes.len() {
        let byte = bytes[*at];
        if byte != b' ' && byte != b'\n' && byte != b'\t' && byte != b'\r' {
            return;
        }
        *at += 1;
    }
}

pub fn document(text: &str) -> Result<Json, JsonError> {
    let mut at = 0;
    let value = read_value(text, &mut at, DEPTH)?;
    skip_space(text.as_bytes(), &mut at);
    if at < text.len() {
        return Err(error("trailing characters", at));
    }
    Ok(value)
}

/// `depth` — сколько уровней ещё можно открыть, плюс один.
fn read_value(text: &str, at: &mut usize, depth: usize) -> Result<Json, JsonError> {
    let bytes = text.as_bytes();
    skip_space(bytes, at);
    if *at >= bytes.len() {
        return Err(error("EOF while parsing a value", bytes.len()));
    }
    let first = bytes[*at];
    if first == b'"' {
        *at += 1;
        return Ok(Json::String(read_string(text, at)?));
    }
    if first == b'-' || is_digit(first) {
        return read_number(text, at);
    }
    if first == b'[' || first == b'{' {
        if depth <= 1 {
            return Err(error("recursion limit exceeded", *at));
        }
        *at += 1;
        if first == b'[' {
            return read_array(text, at, depth - 1);
        }
        return read_object(text, at, depth - 1);
    }
    if first == b'n' {
        read_word(bytes, at, b"null")?;
        return Ok(Json::Null);
    }
    if first == b't' {
        read_word(bytes, at, b"true")?;
        return Ok(Json::Bool(true));
    }
    if first == b'f' {
        read_word(bytes, at, b"false")?;
        return Ok(Json::Bool(false));
    }
    Err(error("expected value", *at))
}

fn read_word(bytes: &[u8], at: &mut usize, word: &[u8]) -> Result<(), JsonError> {
    let mut i = 0;
    while i < word.len() {
        if *at >= bytes.len() {
            return Err(error("EOF while parsing a value", bytes.len()));
        }
        if bytes[*at] != word[i] {
            return Err(error("expected ident", *at));
        }
        *at += 1;
        i += 1;
    }
    Ok(())
}

fn read_array(text: &str, at: &mut usize, depth: usize) -> Result<Json, JsonError> {
    let bytes = text.as_bytes();
    let mut items: Vec<Json> = Vec::new();
    loop {
        skip_space(bytes, at);
        if *at >= bytes.len() {
            return Err(error("EOF while parsing a list", bytes.len()));
        }
        let byte = bytes[*at];
        if byte == b']' {
            *at += 1;
            return Ok(Json::Array(items));
        }
        if !items.is_empty() {
            if byte != b',' {
                return Err(error("expected `,` or `]`", *at));
            }
            *at += 1;
            skip_space(bytes, at);
            if peek(bytes, *at) == b']' {
                return Err(error("trailing comma", *at));
            }
        }
        let item = read_value(text, at, depth)?;
        items.push(item);
    }
}

fn read_object(text: &str, at: &mut usize, depth: usize) -> Result<Json, JsonError> {
    let bytes = text.as_bytes();
    let mut fields: Vec<(String, Json)> = Vec::new();
    loop {
        skip_space(bytes, at);
        if *at >= bytes.len() {
            return Err(error("EOF while parsing an object", bytes.len()));
        }
        let byte = bytes[*at];
        if byte == b'}' {
            *at += 1;
            return Ok(Json::Object(merge_repeats(fields)));
        }
        if !fields.is_empty() {
            if byte != b',' {
                return Err(error("expected `,` or `}`", *at));
            }
            *at += 1;
            skip_space(bytes, at);
            if *at >= bytes.len() {
                return Err(error("EOF while parsing a value", bytes.len()));
            }
            if bytes[*at] == b'}' {
                return Err(error("trailing comma", *at));
            }
        }
        if bytes[*at] != b'"' {
            return Err(error("key must be a string", *at));
        }
        *at += 1;
        let key = read_string(text, at)?;
        skip_space(bytes, at);
        if *at >= bytes.len() {
            return Err(error("EOF while parsing an object", bytes.len()));
        }
        if bytes[*at] != b':' {
            return Err(error("expected `:`", *at));
        }
        *at += 1;
        let value = read_value(text, at, depth)?;
        fields.push((key, value));
    }
}

/// Повторный ключ заменяет значение, а место остаётся за первым.
fn merge_repeats(fields: Vec<(String, Json)>) -> Vec<(String, Json)> {
    let is_small = fields.len() <= SMALL_OBJECT;
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut merged: Vec<(String, Json)> = Vec::with_capacity(fields.len());
    for (key, value) in fields {
        let known = if is_small {
            position(&merged, key.as_str())
        } else {
            seen.get(key.as_str()).copied()
        };
        match known {
            Some(place) => merged[place].1 = value,
            None => {
                if !is_small {
                    seen.insert(key.clone(), merged.len());
                }
                merged.push((key, value));
            }
        }
    }
    merged
}

fn position(fields: &[(String, Json)], key: &str) -> Option<usize> {
    let mut i = 0;
    while i < fields.len() {
        if fields[i].0.as_str() == key {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Читает строку после открывающей кавычки. Доказано, что `take_text` принимает ровно записи по RFC 8259.
fn read_string(text: &str, at: &mut usize) -> Result<String, JsonError> {
    match ci_proved::take_text(text, *at) {
        Ok((value, next)) => {
            *at = next;
            Ok(value)
        }
        Err((message, offset)) => Err(error(message, offset)),
    }
}

/// Проверяет запись числа и переводит её в `Int` или, если целое не помещается
/// в `i64` или есть дробь либо порядок, в `Float`.
fn read_number(text: &str, at: &mut usize) -> Result<Json, JsonError> {
    let bytes = text.as_bytes();
    let start = *at;
    let is_negative = bytes[*at] == b'-';
    if is_negative {
        *at += 1;
    }
    let digits = *at;
    if *at >= bytes.len() {
        return Err(error("EOF while parsing a value", bytes.len()));
    }
    if !is_digit(bytes[*at]) {
        return Err(error("invalid number", *at));
    }
    if bytes[*at] == b'0' {
        *at += 1;
        if is_digit(peek(bytes, *at)) {
            return Err(error("invalid number", *at));
        }
    } else {
        skip_digits(bytes, at);
    }
    let mut is_whole = true;
    if peek(bytes, *at) == b'.' {
        is_whole = false;
        *at += 1;
        if *at >= bytes.len() {
            return Err(error("EOF while parsing a value", bytes.len()));
        }
        if !is_digit(bytes[*at]) {
            return Err(error("invalid number", *at));
        }
        skip_digits(bytes, at);
    }
    let digits_end = *at;
    if peek(bytes, *at) == b'e' || peek(bytes, *at) == b'E' {
        is_whole = false;
        let is_zero = all_zero(bytes, digits, digits_end);
        read_exponent(bytes, at, is_zero)?;
    }
    // `-0` — не целое: `serde_json` читает его как -0.0.
    if is_whole {
        if let Some(value) = to_int(bytes, digits, digits_end, is_negative) {
            return Ok(Json::Int(value));
        }
    }
    match text[start..*at].parse::<f64>() {
        Ok(value) if value.is_finite() => Ok(Json::Float(value)),
        Ok(_) => Err(error("number out of range", *at - 1)),
        Err(_) => Err(error("invalid number", *at - 1)),
    }
}

fn skip_digits(bytes: &[u8], at: &mut usize) {
    while *at < bytes.len() && is_digit(bytes[*at]) {
        *at += 1;
    }
}

fn all_zero(bytes: &[u8], from: usize, to: usize) -> bool {
    let mut i = from;
    while i < to {
        if bytes[i] != b'0' && bytes[i] != b'.' {
            return false;
        }
        i += 1;
    }
    true
}

/// Читает порядок после мантиссы. Порядок больше `i32` у ненулевого числа —
/// ошибка сразу, как в `serde_json`.
fn read_exponent(bytes: &[u8], at: &mut usize, is_zero: bool) -> Result<(), JsonError> {
    *at += 1;
    let mut is_negative = false;
    if peek(bytes, *at) == b'+' || peek(bytes, *at) == b'-' {
        is_negative = bytes[*at] == b'-';
        *at += 1;
    }
    if *at >= bytes.len() {
        return Err(error("EOF while parsing a value", bytes.len()));
    }
    if !is_digit(bytes[*at]) {
        return Err(error("invalid number", *at));
    }
    let mut exponent = 0i64;
    while *at < bytes.len() && is_digit(bytes[*at]) {
        if exponent <= i32::MAX as i64 {
            exponent = exponent * 10 + (bytes[*at] - b'0') as i64;
            if exponent > i32::MAX as i64 && !is_zero && !is_negative {
                return Err(error("number out of range", *at));
            }
        }
        *at += 1;
    }
    Ok(())
}

/// Целое из цифр `from..to`; `None`, если оно вне `i64` или это `-0`.
fn to_int(bytes: &[u8], from: usize, to: usize, is_negative: bool) -> Option<i64> {
    // Отрицательных чисел на одно больше, поэтому копим с минусом.
    let mut value = 0i64;
    let mut i = from;
    while i < to {
        let digit = (bytes[i] - b'0') as i64;
        value = value.checked_mul(10)?.checked_sub(digit)?;
        i += 1;
    }
    if !is_negative {
        value.checked_neg()
    } else if value == 0 {
        None
    } else {
        Some(value)
    }
}
