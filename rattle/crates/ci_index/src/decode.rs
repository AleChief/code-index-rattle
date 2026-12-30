//! Байты файла → текст. Соответствует `indexer/hasher.rs`.

use ci_base::form_bin::{form_module, is_form_bin};
use ci_base::types::looks_binary;

/// Двоичный ли файл: сигнатура контейнера 1С (защищённые модули поставщика лежат
/// под видом `.bsl`) или NUL в первых 8 КиБ.
pub fn is_binary(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xFF, 0xFF, 0xFF, 0x7F]) || looks_binary(bytes)
}

/// Текст файла `path`, а от обычной формы 1С — её модуль. `None` — файл двоичный.
pub fn text_in(path: &str, bytes: Vec<u8>) -> Option<String> {
    if is_form_bin(path) {
        if let Some(module) = form_module(&bytes) {
            return Some(module);
        }
    }
    text_of(bytes)
}

/// Текст файла или `None`, если он двоичный. UTF-16 с меткой порядка байтов
/// декодируется, прочие испорченные байты заменяются на U+FFFD.
pub fn text_of(bytes: Vec<u8>) -> Option<String> {
    if let Some(text) = utf16_with_mark(&bytes) {
        return Some(text);
    }
    if is_binary(&bytes) {
        return None;
    }
    match String::from_utf8(bytes) {
        Ok(text) => Some(text),
        Err(error) => Some(String::from_utf8_lossy(&error.into_bytes()).into_owned()),
    }
}

/// `None` — метки нет, длина нечётная или есть непарный суррогат.
fn utf16_with_mark(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 2 || bytes.len() % 2 != 0 {
        return None;
    }
    let big_endian = match (bytes[0], bytes[1]) {
        (0xFF, 0xFE) => false,
        (0xFE, 0xFF) => true,
        _ => return None,
    };
    let mut units: Vec<u16> = Vec::with_capacity(bytes.len() / 2);
    let mut at = 2;
    while at + 1 < bytes.len() {
        let first = bytes[at] as u16;
        let second = bytes[at + 1] as u16;
        units.push(if big_endian {
            (first << 8) | second
        } else {
            (second << 8) | first
        });
        at += 2;
    }
    match String::from_utf16(&units) {
        Ok(text) => Some(text),
        Err(_) => None,
    }
}
