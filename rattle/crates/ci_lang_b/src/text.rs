//! Мелкие операции над текстом: символы, срезы, имена.

/// Символ, который начинается с байта `at`, и его длина. За концом — `None`.
/// `at` обязан быть границей символа, иначе вернётся замена длиной 1.
pub fn char_at(bytes: &[u8], at: usize) -> Option<(char, usize)> {
    let first = *bytes.get(at)?;
    if first < 0x80 {
        return Some((first as char, 1));
    }
    let (length, mut code) = if first >= 0xF0 {
        (4, (first & 0x07) as u32)
    } else if first >= 0xE0 {
        (3, (first & 0x0F) as u32)
    } else if first >= 0xC0 {
        (2, (first & 0x1F) as u32)
    } else {
        return Some(('\u{FFFD}', 1));
    };
    let mut i = 1;
    while i < length {
        match bytes.get(at + i) {
            Some(&byte) if byte & 0xC0 == 0x80 => code = (code << 6) | (byte & 0x3F) as u32,
            _ => return Some(('\u{FFFD}', 1)),
        }
        i += 1;
    }
    match char::from_u32(code) {
        Some(found) => Some((found, length)),
        None => Some(('\u{FFFD}', 1)),
    }
}

/// Пробел для лексеров: пробелы Юникода и невидимые символы, которые грамматики
/// оригинала пропускают (BOM посреди файла, U+200B, U+2060, U+180E).
pub fn is_space(found: char) -> bool {
    found.is_whitespace() || matches!(found, '\u{FEFF}' | '\u{2060}' | '\u{200B}' | '\u{180E}')
}

/// Байт с номером `at`; за концом текста — 0.
pub fn byte_at(bytes: &[u8], at: usize) -> u8 {
    match bytes.get(at) {
        Some(&byte) => byte,
        None => 0,
    }
}

/// Кусок текста; неверные границы дают пустую строку, а не панику.
pub fn slice(source: &str, start: usize, end: usize) -> &str {
    if start > end {
        return "";
    }
    source.get(start..end).unwrap_or_default()
}

/// Сколько байт имени повторяют другие записи. Имя функции хранит каждый её вызов,
/// имя класса — каждый метод, модуль — каждое импортированное имя: имя в полфайла
/// заняло бы гигабайты.
pub const MAX_OWNER: usize = 500;
pub const MAX_MODULE: usize = 200;

/// Начало текста не длиннее `limit` байт.
pub fn cut(text: &str, limit: usize) -> &str {
    if text.len() <= limit {
        return text;
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    slice(text, 0, end)
}

/// Один идентификатор без скобок, пробелов и переносов; хвостовые `?` и `!`
/// допустимы. То же правило, что `is_plain_name` в callee.rs оригинала.
pub fn is_plain_name(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut end = bytes.len();
    while end > 0 && (bytes[end - 1] == b'?' || bytes[end - 1] == b'!') {
        end -= 1;
    }
    if end == 0 {
        return false;
    }
    // `имя()()()…`: по концу видно, что это не имя, и длинное начало можно не читать.
    let last = bytes[end - 1];
    if last < 0x80 && !(last.is_ascii_alphanumeric() || last == b'_' || last == b'$') {
        return false;
    }
    let mut at = 0;
    while at < end {
        match char_at(bytes, at) {
            Some((found, length)) => {
                if !(found.is_alphanumeric() || found == '_' || found == '$') {
                    return false;
                }
                at += length;
            }
            None => return false,
        }
    }
    true
}

/// Первые 200 символов значения переменной.
pub fn short_value(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut at = 0;
    let mut count = 0;
    while count < 200 {
        match char_at(bytes, at) {
            Some((_, length)) => at += length,
            None => return text.to_string(),
        }
        count += 1;
    }
    slice(text, 0, at).to_string()
}

/// Строка без кавычек `"` и `'` по краям.
pub fn unquote(text: &str) -> &str {
    let bytes = text.as_bytes();
    let mut start = 0;
    let mut end = bytes.len();
    while start < end && (bytes[start] == b'"' || bytes[start] == b'\'') {
        start += 1;
    }
    while end > start && (bytes[end - 1] == b'"' || bytes[end - 1] == b'\'') {
        end -= 1;
    }
    slice(text, start, end)
}
