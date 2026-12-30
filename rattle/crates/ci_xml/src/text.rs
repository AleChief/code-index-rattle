//! Текст между тегами и сущности.

/// Срез, который не паникует: на чужих границах — пустая строка.
pub fn slice(text: &str, from: usize, to: usize) -> &str {
    if from > to {
        return "";
    }
    match text.get(from..to) {
        Some(part) => part,
        None => "",
    }
}

/// Дописывает в `out` текст от `start` до `<`, конца или незакрытой ссылки.
/// Возвращает место остановки.
pub fn read(text: &str, start: usize, out: &mut String) -> usize {
    let bytes = text.as_bytes();
    let mut at = start;
    let mut from = start;
    while at < bytes.len() {
        let byte = bytes[at];
        if byte == b'<' {
            break;
        }
        if byte == b'\r' {
            // Конец строки по правилам XML 1.0: `\r\n` и одиночный `\r` — это `\n`.
            out.push_str(slice(text, from, at));
            out.push('\n');
            if at + 1 < bytes.len() && bytes[at + 1] == b'\n' {
                at += 1;
            }
            at += 1;
            from = at;
        } else if byte == b'&' {
            let end = match reference_end(bytes, at) {
                Some(end) => end,
                None => break,
            };
            out.push_str(slice(text, from, at));
            push_reference(slice(text, at + 1, end), out);
            at = end + 1;
            from = at;
        } else {
            at += 1;
        }
    }
    out.push_str(slice(text, from, at));
    at
}

/// Место `;`, если до него нет ни `&`, ни `<`.
fn reference_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut at = start + 1;
    while at < bytes.len() {
        let byte = bytes[at];
        if byte == b';' {
            return Some(at);
        }
        if byte == b'&' || byte == b'<' {
            return None;
        }
        at += 1;
    }
    None
}

/// Раскрывает ссылку без `&` и `;`. Незнакомая остаётся как была.
fn push_reference(name: &str, out: &mut String) {
    match resolve(name) {
        Some(symbol) => out.push(symbol),
        None => {
            out.push('&');
            out.push_str(name);
            out.push(';');
        }
    }
}

/// Символ предопределённой или числовой сущности.
pub fn resolve(name: &str) -> Option<char> {
    let bytes = name.as_bytes();
    if !bytes.is_empty() && bytes[0] == b'#' {
        return number(bytes);
    }
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => None,
    }
}

/// `#38` или `#x26`. Буква `x` только строчная, знак числа недопустим.
fn number(bytes: &[u8]) -> Option<char> {
    let mut at = 1;
    let mut radix = 10u32;
    if at < bytes.len() && bytes[at] == b'x' {
        radix = 16;
        at += 1;
    }
    if at >= bytes.len() {
        return None;
    }
    let mut code = 0u32;
    while at < bytes.len() {
        let digit = digit_value(bytes[at]);
        if digit >= radix {
            return None;
        }
        code = code.checked_mul(radix)?.checked_add(digit)?;
        at += 1;
    }
    if code == 0 {
        return None;
    }
    char::from_u32(code)
}

/// Значение цифры; не цифра — 99.
fn digit_value(byte: u8) -> u32 {
    if byte >= b'0' && byte <= b'9' {
        return (byte - b'0') as u32;
    }
    if byte >= b'a' && byte <= b'f' {
        return (byte - b'a') as u32 + 10;
    }
    if byte >= b'A' && byte <= b'F' {
        return (byte - b'A') as u32 + 10;
    }
    99
}
