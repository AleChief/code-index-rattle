//! Типы содержимого: `Accept` и `Content-Type`. Правила те же, что у rmcp.

use crate::headers::Headers;

/// Делит по `delimiter` вне кавычек. `\"` внутри кавычек их не закрывает.
pub fn split_unquoted(value: &str, delimiter: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut is_quoted = false;
    let mut is_escaped = false;
    let mut start = 0;
    for (at, character) in value.char_indices() {
        if is_escaped {
            is_escaped = false;
        } else if is_quoted && character == '\\' {
            is_escaped = true;
        } else if character == '"' {
            is_quoted = !is_quoted;
        } else if !is_quoted && character == delimiter {
            parts.push(&value[start..at]);
            start = at + character.len_utf8();
        }
    }
    parts.push(&value[start..]);
    parts
}

/// Допускает ли `Accept` этот тип: он перечислен и его вес не ноль. Маски `*/*`
/// не раскрываются: rmcp требует назвать тип явно.
pub fn accepts(headers: &Headers, media_type: &str) -> bool {
    for value in headers.all("accept") {
        if !is_visible(value) {
            continue;
        }
        for entry in split_unquoted(value, ',') {
            if is_accepted(entry, media_type) {
                return true;
            }
        }
    }
    false
}

fn is_accepted(entry: &str, media_type: &str) -> bool {
    let parts = split_unquoted(entry, ';');
    if !parts[0].trim().eq_ignore_ascii_case(media_type) {
        return false;
    }
    for parameter in &parts[1..] {
        if let Some((name, value)) = parameter.split_once('=') {
            if name.trim().eq_ignore_ascii_case("q") && !is_quality_acceptable(value.trim()) {
                return false;
            }
        }
    }
    true
}

/// Исключает тип только явный ноль; неверный вес не учитывается.
pub fn is_quality_acceptable(quality: &str) -> bool {
    let (whole, fraction) = match quality.split_once('.') {
        Some(parts) => parts,
        None => (quality, ""),
    };
    let mut is_zero = whole == "0";
    for digit in fraction.as_bytes() {
        if fraction.len() > 3 || !digit.is_ascii_digit() {
            return true;
        }
        is_zero = is_zero && *digit == b'0';
    }
    !is_zero
}

/// Тип из `Content-Type` без параметров, если он совпадает с `media_type`.
pub fn has_content_type(headers: &Headers, media_type: &str) -> bool {
    match headers.get("content-type") {
        Some(value) if is_visible(value) => {
            let essence = match value.split_once(';') {
                Some((essence, _)) => essence,
                None => value,
            };
            essence.trim().eq_ignore_ascii_case(media_type)
        }
        _ => false,
    }
}

/// Только печатные знаки ASCII и табуляция: с другими значениями оригинал не работает.
pub(crate) fn is_visible(value: &str) -> bool {
    for byte in value.as_bytes() {
        if *byte != b'\t' && (*byte < 0x20 || *byte > 0x7E) {
            return false;
        }
    }
    true
}
