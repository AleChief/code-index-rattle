//! Пробелы, комментарии, ключи и строки.
//!
//! Функции получают весь текст и место `at` и сдвигают его за прочитанное. Порядок
//! проверок и места отказов повторяют `toml_edit` 0.22, чтобы совпадали и ошибки.

use crate::error::Fail;

/// Предел вложенности и длины точечного ключа, как в `toml_edit`.
pub(crate) const LIMIT: usize = 80;

/// Байт по месту `at`; за концом текста — 0. Нулевой байт в TOML запрещён везде.
pub(crate) fn peek(bytes: &[u8], at: usize) -> u8 {
    if at < bytes.len() { bytes[at] } else { 0 }
}

pub(crate) fn starts(bytes: &[u8], at: usize, word: &[u8]) -> bool {
    let mut i = 0;
    while i < word.len() {
        if peek(bytes, at.saturating_add(i)) != word[i] {
            return false;
        }
        i += 1;
    }
    true
}

pub(crate) fn skip_space(bytes: &[u8], at: &mut usize) {
    while peek(bytes, *at) == b' ' || peek(bytes, *at) == b'\t' {
        *at += 1;
    }
}

/// Знак, допустимый в строке и комментарии: табуляция и всё, кроме управляющих.
fn is_plain(byte: u8) -> bool {
    byte == b'\t' || (byte >= 0x20 && byte != 0x7F)
}

/// Комментарий до конца строки, не включая его.
pub(crate) fn skip_comment(bytes: &[u8], at: &mut usize) {
    while is_plain(peek(bytes, *at)) {
        *at += 1;
    }
}

/// Конец строки: `\n` или `\r\n`.
pub(crate) fn read_newline(bytes: &[u8], at: &mut usize) -> Result<(), Fail> {
    if *at >= bytes.len() {
        return Err(Fail::new(*at));
    }
    let first = bytes[*at];
    if first == b'\n' {
        *at += 1;
        return Ok(());
    }
    if first == b'\r' && peek(bytes, *at + 1) == b'\n' {
        *at += 2;
        return Ok(());
    }
    Err(Fail::new(*at + 1))
}

/// Пробелы, комментарии и переводы строк внутри массива.
pub(crate) fn skip_blank(bytes: &[u8], at: &mut usize) -> Result<(), Fail> {
    loop {
        skip_space(bytes, at);
        let next = peek(bytes, *at);
        if next == b'#' {
            skip_comment(bytes, at);
        } else if next != b'\n' && next != b'\r' {
            return Ok(());
        }
        read_newline(bytes, at)?;
    }
}

/// Остаток строки после значения или заголовка: пробелы, комментарий, конец строки.
pub(crate) fn read_line_end(bytes: &[u8], at: &mut usize) -> Result<(), Fail> {
    skip_space(bytes, at);
    if peek(bytes, *at) == b'#' {
        skip_comment(bytes, at);
    }
    if *at >= bytes.len() || read_newline(bytes, at).is_ok() {
        return Ok(());
    }
    Err(Fail::new(*at).expecting("newline").expecting("`#`").last())
}

/// Ключ без кавычек или строка в одной паре кавычек, с местом в тексте.
#[derive(Debug, Clone)]
pub(crate) struct Key {
    pub name: String,
    pub start: usize,
    pub end: usize,
}

fn read_simple_key(text: &str, at: &mut usize) -> Result<Key, Fail> {
    let bytes = text.as_bytes();
    let start = *at;
    let first = peek(bytes, start);
    let name = if first == b'"' {
        read_basic(text, at)?
    } else if first == b'\'' {
        read_literal(text, at)?
    } else {
        while is_key_char(peek(bytes, *at)) {
            *at += 1;
        }
        if *at == start {
            return Err(Fail::new(start));
        }
        text[start..*at].to_string()
    };
    Ok(Key {
        name,
        start,
        end: *at,
    })
}

pub(crate) fn is_key_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'
}

/// Ключ, возможно точечный: `a."b c".d`. Пробелы вокруг частей входят в ключ.
pub(crate) fn read_key(text: &str, at: &mut usize) -> Result<Vec<Key>, Fail> {
    let bytes = text.as_bytes();
    let begin = *at;
    let mut path: Vec<Key> = Vec::new();
    skip_space(bytes, at);
    match read_simple_key(text, at) {
        Ok(key) => path.push(key),
        Err(fail) => return Err(fail.labeled("key")),
    }
    skip_space(bytes, at);
    while peek(bytes, *at) == b'.' {
        let mut next = *at + 1;
        skip_space(bytes, &mut next);
        match read_simple_key(text, &mut next) {
            Ok(key) => path.push(key),
            Err(fail) if fail.is_final => return Err(fail.labeled("key")),
            Err(_) => break,
        }
        skip_space(bytes, &mut next);
        *at = next;
    }
    if path.len() >= LIMIT {
        return Err(Fail::because(begin, "recursion limit exceeded".to_string()));
    }
    Ok(path)
}

/// Строка-значение любого из четырёх видов.
pub(crate) fn read_string(text: &str, at: &mut usize) -> Result<String, Fail> {
    let bytes = text.as_bytes();
    if starts(bytes, *at, b"\"\"\"") {
        return read_long_basic(text, at);
    }
    if peek(bytes, *at) == b'"' {
        return read_basic(text, at);
    }
    if starts(bytes, *at, b"'''") {
        return read_long_literal(text, at);
    }
    read_literal(text, at)
}

fn read_basic(text: &str, at: &mut usize) -> Result<String, Fail> {
    let bytes = text.as_bytes();
    let mut value = String::new();
    *at += 1;
    loop {
        push_plain(text, at, b'"', &mut value);
        if peek(bytes, *at) != b'\\' || *at + 1 >= bytes.len() {
            break;
        }
        let character = read_escape(bytes, at)?;
        value.push(character);
    }
    if peek(bytes, *at) != b'"' {
        return Err(Fail::new(*at).labeled("basic string").last());
    }
    *at += 1;
    Ok(value)
}

fn read_literal(text: &str, at: &mut usize) -> Result<String, Fail> {
    let bytes = text.as_bytes();
    *at += 1;
    let start = *at;
    while is_plain(peek(bytes, *at)) && bytes[*at] != b'\'' {
        *at += 1;
    }
    if peek(bytes, *at) != b'\'' {
        return Err(Fail::new(*at).labeled("literal string").last());
    }
    let value = text[start..*at].to_string();
    *at += 1;
    Ok(value)
}

/// Переписывает в `value` обычные знаки до кавычки `quote`, `\` или управляющего знака.
fn push_plain(text: &str, at: &mut usize, quote: u8, value: &mut String) -> bool {
    let bytes = text.as_bytes();
    let start = *at;
    while is_plain(peek(bytes, *at)) && bytes[*at] != quote && bytes[*at] != b'\\' {
        *at += 1;
    }
    value.push_str(&text[start..*at]);
    *at > start
}

/// Экранированный знак; `at` стоит на `\`, и за ним что-то есть.
fn read_escape(bytes: &[u8], at: &mut usize) -> Result<char, Fail> {
    let kind = peek(bytes, *at + 1);
    *at += 2;
    match kind {
        b'b' => Ok('\u{8}'),
        b'f' => Ok('\u{c}'),
        b'n' => Ok('\n'),
        b'r' => Ok('\r'),
        b't' => Ok('\t'),
        b'\\' => Ok('\\'),
        b'"' => Ok('"'),
        b'u' => match read_code(bytes, at, 4) {
            Ok(character) => Ok(character),
            Err(fail) => Err(fail.labeled("unicode 4-digit hex code").last()),
        },
        b'U' => match read_code(bytes, at, 8) {
            Ok(character) => Ok(character),
            Err(fail) => Err(fail.labeled("unicode 8-digit hex code").last()),
        },
        _ => {
            let mut fail = Fail::new(*at).labeled("escape sequence").last();
            for what in [
                "`b`", "`f`", "`n`", "`r`", "`t`", "`u`", "`U`", "`\\`", "`\"`",
            ] {
                fail = fail.expecting(what);
            }
            Err(fail)
        }
    }
}

fn read_code(bytes: &[u8], at: &mut usize, digits: usize) -> Result<char, Fail> {
    let start = *at;
    let mut code = 0u32;
    while *at - start < digits {
        let digit = match hex_digit(peek(bytes, *at)) {
            Some(digit) => digit,
            None => return Err(Fail::new(start)),
        };
        // Восемь цифр как раз занимают 32 разряда.
        code = (code << 4) | digit as u32;
        *at += 1;
    }
    match char::from_u32(code) {
        Some(character) => Ok(character),
        None => Err(Fail::because(start, "value is out of range".to_string())),
    }
}

pub(crate) fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Одна порция многострочной строки в двойных кавычках: обычные знаки, перевод
/// строки, экранированный знак или `\` в конце строки. `false` — порции нет.
fn push_long_piece(text: &str, at: &mut usize, value: &mut String) -> Result<bool, Fail> {
    let bytes = text.as_bytes();
    if push_plain(text, at, b'"', value) {
        return Ok(true);
    }
    if peek(bytes, *at) == b'\\' {
        // `\` в конце строки съедает все пробелы и переводы строк до следующего знака.
        let mut next = *at + 1;
        skip_space(bytes, &mut next);
        if read_newline(bytes, &mut next).is_ok() {
            loop {
                *at = next;
                skip_space(bytes, &mut next);
                if read_newline(bytes, &mut next).is_err() {
                    break;
                }
            }
            skip_space(bytes, at);
            return Ok(true);
        }
        if *at + 1 >= bytes.len() {
            return Ok(false);
        }
        let character = read_escape(bytes, at)?;
        value.push(character);
        return Ok(true);
    }
    let mut next = *at;
    if read_newline(bytes, &mut next).is_ok() {
        *at = next;
        value.push('\n');
        return Ok(true);
    }
    Ok(false)
}

/// Сколько кавычек подряд стоит на месте `at`.
fn count_quotes(bytes: &[u8], at: usize, quote: u8) -> usize {
    let mut count = 0;
    while peek(bytes, at + count) == quote {
        count += 1;
    }
    count
}

fn read_long_basic(text: &str, at: &mut usize) -> Result<String, Fail> {
    let bytes = text.as_bytes();
    let mut value = String::new();
    *at += 3;
    let mut next = *at;
    if read_newline(bytes, &mut next).is_ok() {
        *at = next;
    }
    loop {
        while push_long_piece(text, at, &mut value)? {}
        // Одна или две кавычки — часть строки, если за ними что-то есть.
        let quotes = count_quotes(bytes, *at, b'"');
        if quotes == 0 || quotes > 2 || *at + quotes >= bytes.len() {
            break;
        }
        let start = *at;
        *at += quotes;
        if !push_long_piece_after(text, at, start, &mut value)? {
            break;
        }
    }
    // Кавычки перед закрывающей тройкой: `""""` и `"""""`.
    let quotes = count_quotes(bytes, *at, b'"');
    if quotes >= 4 {
        let extra = if quotes >= 5 { 2 } else { 1 };
        value.push_str(&text[*at..*at + extra]);
        *at += extra;
    }
    if quotes < 3 {
        return Err(Fail::new(*at).labeled("multiline basic string").last());
    }
    *at += 3;
    Ok(value)
}

/// Порция после одной или двух кавычек: сами кавычки пишутся, только если порция есть.
fn push_long_piece_after(
    text: &str,
    at: &mut usize,
    quotes_start: usize,
    value: &mut String,
) -> Result<bool, Fail> {
    let quotes = &text[quotes_start..*at];
    let mut piece = String::new();
    if !push_long_piece(text, at, &mut piece)? {
        return Ok(false);
    }
    value.push_str(quotes);
    value.push_str(piece.as_str());
    Ok(true)
}

fn read_long_literal(text: &str, at: &mut usize) -> Result<String, Fail> {
    let bytes = text.as_bytes();
    let mut value = String::new();
    *at += 3;
    let mut next = *at;
    if read_newline(bytes, &mut next).is_ok() {
        *at = next;
    }
    loop {
        while push_long_literal_piece(text, at, &mut value) {}
        let quotes = count_quotes(bytes, *at, b'\'');
        if quotes == 0 || quotes > 2 {
            break;
        }
        let mut next = *at + quotes;
        let mut piece = String::new();
        if !push_long_literal_piece(text, &mut next, &mut piece) {
            break;
        }
        value.push_str(&text[*at..*at + quotes]);
        value.push_str(piece.as_str());
        *at = next;
    }
    let quotes = count_quotes(bytes, *at, b'\'');
    if quotes >= 4 {
        let extra = if quotes >= 5 { 2 } else { 1 };
        value.push_str(&text[*at..*at + extra]);
        *at += extra;
    }
    if quotes < 3 {
        return Err(Fail::new(*at).labeled("multiline literal string").last());
    }
    *at += 3;
    Ok(value)
}

fn push_long_literal_piece(text: &str, at: &mut usize, value: &mut String) -> bool {
    let bytes = text.as_bytes();
    let start = *at;
    while is_plain(peek(bytes, *at)) && bytes[*at] != b'\'' {
        *at += 1;
    }
    if *at > start {
        value.push_str(&text[start..*at]);
        return true;
    }
    let mut next = *at;
    if read_newline(bytes, &mut next).is_ok() {
        *at = next;
        value.push('\n');
        return true;
    }
    false
}
