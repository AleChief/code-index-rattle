//! Заголовки и признаки, которые из них следуют.

use crate::error::{Refusal, bad};

/// Заголовки в порядке появления. Имена сравниваются без учёта регистра.
#[derive(Debug, Clone, PartialEq)]
pub struct Headers {
    pub list: Vec<(String, String)>,
}

impl Headers {
    pub fn new() -> Headers {
        Headers { list: Vec::new() }
    }

    /// Первое значение заголовка.
    pub fn get(&self, name: &str) -> Option<&str> {
        for (known, value) in &self.list {
            if known.as_str().eq_ignore_ascii_case(name) {
                return Some(value.as_str());
            }
        }
        None
    }

    /// Все значения заголовка с этим именем.
    pub fn all(&self, name: &str) -> Vec<&str> {
        let mut values = Vec::new();
        for (known, value) in &self.list {
            if known.as_str().eq_ignore_ascii_case(name) {
                values.push(value.as_str());
            }
        }
        values
    }

    /// Добавляет заголовок, даже если такой уже есть.
    pub fn push(&mut self, name: &str, value: &str) {
        self.list.push((name.to_string(), value.to_string()));
    }

    /// Есть ли в заголовке-списке слово: `Connection: close, TE`.
    pub(crate) fn has_word(&self, name: &str, word: &str) -> bool {
        for value in self.all(name) {
            for part in value.split(',') {
                if part.trim().eq_ignore_ascii_case(word) {
                    return true;
                }
            }
        }
        false
    }
}

/// Знак имени метода или заголовка (`token` в RFC 9110).
pub(crate) fn is_token_char(byte: u8) -> bool {
    match byte {
        b'!' | b'#' | b'$' | b'%' | b'&' | b'\'' | b'*' | b'+' | b'-' | b'.' => true,
        b'^' | b'_' | b'`' | b'|' | b'~' => true,
        _ => byte.is_ascii_alphanumeric(),
    }
}

pub(crate) fn is_token(text: &[u8]) -> bool {
    for byte in text {
        if !is_token_char(*byte) {
            return false;
        }
    }
    !text.is_empty()
}

/// Знак, допустимый в значении заголовка: без управляющих, кроме табуляции.
pub(crate) fn is_value_char(byte: u8) -> bool {
    byte == b'\t' || (byte >= 0x20 && byte != 0x7F)
}

pub(crate) fn is_value(text: &[u8]) -> bool {
    for byte in text {
        if !is_value_char(*byte) {
            return false;
        }
    }
    true
}

/// Как передаётся тело.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Framing {
    /// Ровно столько байтов.
    Sized(u64),
    Chunked,
    /// До закрытия соединения: бывает только в ответах.
    UntilClose,
}

/// Длина тела по заголовкам. `None` — о теле ничего не сказано.
///
/// Двусмысленные сообщения отклоняются: две стороны прочли бы их границы по-разному,
/// и конец одного запроса оказался бы началом другого (request smuggling).
pub(crate) fn framing(headers: &Headers, minor: u8) -> Result<Option<Framing>, Refusal> {
    let codings = headers.all("transfer-encoding");
    let lengths = headers.all("content-length");
    if !codings.is_empty() {
        if !lengths.is_empty() {
            return Err(bad("Content-Length together with Transfer-Encoding"));
        }
        if minor == 0 {
            return Err(bad("Transfer-Encoding in HTTP/1.0"));
        }
        if codings.len() > 1 {
            return Err(bad("repeated Transfer-Encoding"));
        }
        if !codings[0].trim().eq_ignore_ascii_case("chunked") {
            return Err(Refusal {
                status: 501,
                text: "unsupported Transfer-Encoding",
            });
        }
        return Ok(Some(Framing::Chunked));
    }
    if lengths.is_empty() {
        return Ok(None);
    }
    if lengths.len() > 1 {
        return Err(bad("repeated Content-Length"));
    }
    match parse_length(lengths[0].as_bytes()) {
        Some(length) => Ok(Some(Framing::Sized(length))),
        None => Err(bad("invalid Content-Length")),
    }
}

/// Только цифры: без знака, пробелов и списков.
fn parse_length(text: &[u8]) -> Option<u64> {
    match ci_proved::take_digits(text, 0, 10) {
        Some((length, end)) if end == text.len() && end > 0 => Some(length),
        _ => None,
    }
}
