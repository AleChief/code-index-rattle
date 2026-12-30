//! Адреса. Что допустимо, решают те же правила, что в крейте `http` 1.x: на нём
//! держится проверка Host и Origin у оригинала.

/// Самый длинный адрес.
const MAX_LENGTH: usize = 65534;
/// Самое длинное имя схемы.
const MAX_SCHEME: usize = 64;
/// Двоеточий в адресе IPv6 вместе с портом.
const MAX_COLONS: usize = 8;

/// Разобранный адрес. Отсутствующие части пусты.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Uri {
    /// В нижнем регистре только `http` и `https`.
    pub scheme: String,
    pub authority: String,
    /// Путь без раскодирования `%XX`.
    pub path: String,
    pub query: String,
}

impl Uri {
    fn new(scheme: &str, authority: &str) -> Uri {
        Uri {
            scheme: scheme.to_string(),
            authority: authority.to_string(),
            path: String::new(),
            query: String::new(),
        }
    }
}

pub(crate) fn parse_uri(text: &str) -> Option<Uri> {
    let bytes = text.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_LENGTH {
        return None;
    }
    if bytes[0] == b'/' || text == "*" {
        let mut uri = Uri::new("", "");
        set_path(&mut uri, text)?;
        return Some(uri);
    }
    let length = match scheme_length(bytes) {
        Some(length) => length,
        None => {
            if authority_length(bytes)? != bytes.len() {
                return None;
            }
            return Some(Uri::new("", text));
        }
    };
    if length > MAX_SCHEME {
        return None;
    }
    let scheme = &text[..length];
    let rest = &text[length + 3..];
    let end = authority_length(rest.as_bytes())?;
    if end == 0 {
        return None;
    }
    let mut uri = Uri::new(scheme, &rest[..end]);
    if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") {
        uri.scheme = scheme.to_ascii_lowercase();
    }
    if end == rest.len() {
        uri.path.push('/');
    } else {
        set_path(&mut uri, &rest[end..])?;
    }
    Some(uri)
}

fn is_scheme_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.' | b'~')
}

/// Длина схемы, если за ней стоит `://`.
fn scheme_length(bytes: &[u8]) -> Option<usize> {
    let mut i = 0;
    while i < bytes.len() && is_scheme_char(bytes[i]) {
        i += 1;
    }
    if bytes.len() <= 3 || !bytes[i..].starts_with(b"://") {
        return None;
    }
    Some(i)
}

/// Раскладывает `/путь?запрос#якорь`; якорь отбрасывается.
fn set_path(uri: &mut Uri, text: &str) -> Option<()> {
    let bytes = text.as_bytes();
    if text == "*" {
        uri.path.push('*');
        return Some(());
    }
    if !matches!(bytes[0], b'/' | b'?' | b'#') {
        return None;
    }
    let mut query_start = None;
    let mut end = bytes.len();
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte == b'#' {
            end = i;
            break;
        }
        if byte == b'?' && query_start.is_none() {
            query_start = Some(i);
        } else if !is_path_char(byte, query_start.is_some()) {
            return None;
        }
        i += 1;
    }
    match query_start {
        Some(start) => {
            uri.path.push_str(&text[..start]);
            uri.query.push_str(&text[start + 1..end]);
        }
        None => uri.path.push_str(&text[..end]),
    }
    if uri.path.is_empty() {
        uri.path.push('/');
    }
    Some(())
}

fn is_path_char(byte: u8, is_query: bool) -> bool {
    match byte {
        0x21 | 0x24..=0x3B | 0x3D => true,
        0x40..=0x5F | 0x61..=0x7E => true,
        // Не ASCII: весь текст уже проверен как UTF-8.
        0x80..=0xFF => true,
        b'"' => !is_query,
        b'?' | b'`' => is_query,
        _ => false,
    }
}

fn is_authority_char(byte: u8) -> bool {
    match byte {
        b'!' | b'$' | b'&' | b'\'' | b'(' | b')' | b'*' | b'+' | b',' | b'-' | b'.' => true,
        b';' | b'=' | b'_' | b'~' => true,
        _ => byte.is_ascii_alphanumeric(),
    }
}

/// Сколько байтов занимает `имя@хост:порт` до первого из `/?#`.
fn authority_length(bytes: &[u8]) -> Option<usize> {
    let mut colons = 0;
    let mut has_open = false;
    let mut has_close = false;
    let mut has_percent = false;
    let mut after_at = None;
    let mut i = 0;
    if bytes.is_empty() {
        return None;
    }
    while i < bytes.len() && !matches!(bytes[i], b'/' | b'?' | b'#') {
        match bytes[i] {
            b':' => {
                if colons >= MAX_COLONS {
                    return None;
                }
                colons += 1;
            }
            b'[' => {
                if has_percent || has_open {
                    return None;
                }
                has_open = true;
            }
            b']' => {
                if !has_open || has_close {
                    return None;
                }
                has_close = true;
                // Двоеточия и `%` в скобках — часть адреса IPv6.
                colons = 0;
                has_percent = false;
            }
            b'@' => {
                // А до `@` — часть имени и пароля.
                colons = 0;
                has_percent = false;
                after_at = Some(i + 1);
            }
            b'%' => has_percent = true,
            byte => {
                if !is_authority_char(byte) {
                    return None;
                }
            }
        }
        i += 1;
    }
    if has_open != has_close || colons > 1 || has_percent {
        return None;
    }
    if i > 0 && after_at == Some(i) {
        return None;
    }
    Some(i)
}

/// Хост и порт.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Authority {
    /// У адреса IPv6 — вместе со скобками.
    pub host: String,
    pub port: Option<u16>,
}

pub(crate) fn parse_authority(text: &str) -> Option<Authority> {
    if authority_length(text.as_bytes())? != text.len() {
        return None;
    }
    Some(split_authority(text))
}

/// Делит проверенную запись `имя@хост:порт`.
pub(crate) fn split_authority(text: &str) -> Authority {
    let host_and_port = match text.rfind('@') {
        Some(at) => &text[at + 1..],
        None => text,
    };
    let host = match (host_and_port.starts_with('['), host_and_port.find(']')) {
        (true, Some(end)) => &host_and_port[..end + 1],
        _ => match host_and_port.find(':') {
            Some(end) => &host_and_port[..end],
            None => host_and_port,
        },
    };
    let port = match text.rfind(':') {
        Some(at) => text[at + 1..].parse::<u16>().ok(),
        None => None,
    };
    Authority {
        host: host.to_string(),
        port,
    }
}

// ---- Кодирование %XX

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Раскодирует `%XX`. Неверные последовательности остаются как есть, байты не из
/// UTF-8 заменяются на U+FFFD.
pub fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex_digit(bytes[i + 1]), hex_digit(bytes[i + 2])) {
                out.push(high * 16 + low);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(out.as_slice()).to_string()
}

/// Кодирует всё, кроме букв, цифр, `-_.~` и знаков из `keep`.
pub fn percent_encode(text: &str, keep: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.as_bytes() {
        let is_plain = byte.is_ascii_alphanumeric()
            || matches!(*byte, b'-' | b'_' | b'.' | b'~')
            || (byte.is_ascii() && keep.as_bytes().contains(byte));
        if is_plain {
            out.push(*byte as char);
        } else {
            out.push_str(format!("%{:02X}", *byte).as_str());
        }
    }
    out
}

/// Пары `имя=значение` из строки запроса или формы: `+` означает пробел.
pub fn query_pairs(query: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for part in query.split('&') {
        if part.is_empty() {
            continue;
        }
        let (name, value) = match part.split_once('=') {
            Some(pair) => pair,
            None => (part, ""),
        };
        pairs.push((form_decode(name), form_decode(value)));
    }
    pairs
}

fn form_decode(text: &str) -> String {
    percent_decode(text.replace("+", " ").as_str())
}
