//! Разбор стартовой строки и заголовков. Здесь нет ввода-вывода: только байты.

use crate::error::{Refusal, bad};
use crate::headers::{Headers, is_token, is_token_char, is_value};
use crate::uri::{Uri, parse_uri};

/// Больше заголовков в сообщении не бывает.
const MAX_HEADERS: usize = 100;

pub(crate) struct RequestHead {
    pub method: String,
    pub target: String,
    pub uri: Uri,
    /// Младшая цифра версии HTTP/1.x.
    pub minor: u8,
    pub headers: Headers,
}

pub(crate) struct ResponseHead {
    pub status: u16,
    pub minor: u8,
    pub headers: Headers,
}

/// Место сразу за пустой строкой, которая кончает заголовки. Поиск идёт с байта `from`.
pub(crate) fn find_end(bytes: &[u8], from: usize) -> Option<usize> {
    let mut i = from;
    while i + 3 < bytes.len() {
        // Быстрый пропуск: в четвёрке `\r\n\r\n` третий байт — `\r`.
        if bytes[i + 2] == b'\r' {
            if bytes[i] == b'\r' && bytes[i + 1] == b'\n' && bytes[i + 3] == b'\n' {
                return Some(i + 4);
            }
        }
        i += 1;
    }
    None
}

/// Нет ли с байта `from` строки, которая кончается одиночным `\n`: конца таких заголовков можно
/// не ждать.
pub(crate) fn has_bare_newline(bytes: &[u8], from: usize) -> bool {
    let mut i = from;
    while i < bytes.len() {
        if bytes[i] == b'\n' && (i == 0 || bytes[i - 1] != b'\r') {
            return true;
        }
        i += 1;
    }
    false
}

/// Похоже ли начало запроса на метод. Недописанный метод годится, а рукопожатие TLS — нет.
pub(crate) fn starts_with_method(bytes: &[u8]) -> bool {
    let mut i = 0;
    while i < bytes.len() && is_token_char(bytes[i]) {
        i += 1;
    }
    i == bytes.len() || (i > 0 && bytes[i] == b' ')
}

/// Строка до `\r\n`; `at` встаёт за них. Одиночные `\r` и `\n` недопустимы:
/// другая сторона могла бы счесть их концом строки.
fn read_line<'a>(bytes: &'a [u8], at: &mut usize) -> Result<&'a [u8], Refusal> {
    let start = *at;
    let mut i = start;
    while i < bytes.len() && bytes[i] != b'\r' && bytes[i] != b'\n' {
        i += 1;
    }
    if !bytes[i..].starts_with(b"\r\n") {
        return Err(bad("line does not end with CRLF"));
    }
    *at = i + 2;
    Ok(&bytes[start..i])
}

/// Байты UTF-8 как есть, прочие — U+FFFD.
fn text_of(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).to_string()
}

/// Делит строку по первому пробелу.
fn split_space(line: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut i = 0;
    while i < line.len() {
        if line[i] == b' ' {
            return Some((&line[..i], &line[i + 1..]));
        }
        i += 1;
    }
    None
}

fn read_version(text: &[u8]) -> Result<u8, Refusal> {
    if text.len() != 8 || !text.starts_with(b"HTTP/") || text[6] != b'.' {
        return Err(bad("invalid HTTP version"));
    }
    if !text[5].is_ascii_digit() || !text[7].is_ascii_digit() {
        return Err(bad("invalid HTTP version"));
    }
    if text.ends_with(b"1.0") {
        return Ok(0);
    }
    if text.ends_with(b"1.1") {
        return Ok(1);
    }
    Err(Refusal {
        status: 505,
        text: "unsupported HTTP version",
    })
}

/// Запрос вместе с пустой строкой в конце.
pub(crate) fn parse_request(bytes: &[u8]) -> Result<RequestHead, Refusal> {
    let mut at = 0;
    let line = read_line(bytes, &mut at)?;
    let (method, rest) = match split_space(line) {
        Some(parts) => parts,
        None => return Err(bad("invalid request line")),
    };
    let (target, version) = match split_space(rest) {
        Some(parts) => parts,
        None => return Err(bad("invalid request line")),
    };
    if !is_token(method) {
        return Err(bad("invalid method"));
    }
    let method = text_of(method);
    let minor = read_version(version)?;
    let target = match std::str::from_utf8(target) {
        Ok(target) => target,
        Err(_) => return Err(bad("invalid request target")),
    };
    // Якорь `parse_uri` отбрасывает не глядя, поэтому управляющие знаки ищем отдельно.
    if !is_value(target.as_bytes()) || target.contains('\t') {
        return Err(bad("invalid request target"));
    }
    let uri = match parse_uri(target) {
        Some(uri) => uri,
        None if target.len() > 65534 => {
            return Err(Refusal {
                status: 414,
                text: "request target is too long",
            });
        }
        None => return Err(bad("invalid request target")),
    };
    // Один хост без пути бывает только у CONNECT.
    if uri.path.is_empty() && method.as_str() != "CONNECT" {
        return Err(bad("invalid request target"));
    }
    let headers = read_headers(bytes, &mut at)?;
    if headers.all("host").len() > 1 {
        return Err(bad("repeated Host"));
    }
    Ok(RequestHead {
        method,
        target: target.to_string(),
        uri,
        minor,
        headers,
    })
}

/// Ответ вместе с пустой строкой в конце.
pub(crate) fn parse_response(bytes: &[u8]) -> Result<ResponseHead, Refusal> {
    let mut at = 0;
    let line = read_line(bytes, &mut at)?;
    let (version, rest) = match split_space(line) {
        Some(parts) => parts,
        None => return Err(bad("invalid status line")),
    };
    let minor = read_version(version)?;
    // Пояснение после статуса необязательно, как и пробел перед ним.
    let code = match split_space(rest) {
        Some((code, _)) => code,
        None => rest,
    };
    if code.len() != 3 || !is_digits(code) || code[0] == b'0' {
        return Err(bad("invalid status line"));
    }
    let mut status = 0u16;
    for digit in code {
        status = status * 10 + (*digit - b'0') as u16;
    }
    let headers = read_headers(bytes, &mut at)?;
    Ok(ResponseHead {
        status,
        minor,
        headers,
    })
}

fn is_digits(text: &[u8]) -> bool {
    for byte in text {
        if !byte.is_ascii_digit() {
            return false;
        }
    }
    true
}

/// Заголовки до пустой строки включительно.
pub(crate) fn read_headers(bytes: &[u8], at: &mut usize) -> Result<Headers, Refusal> {
    let mut headers = Headers::new();
    loop {
        let line = read_line(bytes, at)?;
        if line.is_empty() {
            return Ok(headers);
        }
        if headers.list.len() >= MAX_HEADERS {
            return Err(Refusal {
                status: 431,
                text: "too many headers",
            });
        }
        let mut colon = 0;
        while colon < line.len() && is_token_char(line[colon]) {
            colon += 1;
        }
        // Пробел перед именем (перенос строки) и перед двоеточием тоже сюда.
        if colon == 0 || colon == line.len() || line[colon] != b':' {
            return Err(bad("invalid header name"));
        }
        let value = trim(&line[colon + 1..]);
        if !is_value(value) {
            return Err(bad("invalid header value"));
        }
        headers.list.push((text_of(&line[..colon]), text_of(value)));
    }
}

/// Без пробелов и табуляций по краям.
fn trim(text: &[u8]) -> &[u8] {
    let mut start = 0;
    let mut end = text.len();
    while start < end && (text[start] == b' ' || text[start] == b'\t') {
        start += 1;
    }
    while end > start && (text[end - 1] == b' ' || text[end - 1] == b'\t') {
        end -= 1;
    }
    &text[start..end]
}

/// Размер куска из его первой строки: `1a;name=value`. Расширения пропускаются.
pub(crate) fn chunk_size(line: &[u8]) -> Option<u64> {
    let (size, i) = ci_proved::take_digits(line, 0, 16)?;
    if i == 0 || !is_value(&line[i..]) {
        return None;
    }
    // Перед расширением допустимы пробелы, но не вместо него.
    if i == line.len() || trim(&line[i..]).starts_with(b";") {
        Some(size)
    } else {
        None
    }
}
