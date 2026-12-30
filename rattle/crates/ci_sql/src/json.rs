//! JSON в том виде, в каком его держит SQLite (JSONB): узел — байт вида и размера,
//! размер, содержимое. Плоский вид разбирается без выделения памяти на каждый узел,
//! а места узлов видны запросу в столбцах `id` и `parent` у `json_each`.

use crate::error::{Res, check_time};
use crate::number::{IntParse, parse_hex, parse_int, parse_real};
use crate::value::{Value, json_value, real_value, text_value};
use std::time::Instant;

/// Вложенность глубже SQLite не принимает.
const MAX_DEPTH: usize = 1000;

pub const NULL: u8 = 0;
const TRUE: u8 = 1;
const FALSE: u8 = 2;
pub const INT: u8 = 3;
pub const FLOAT: u8 = 5;
const TEXT: u8 = 7;
/// Текст с обычными экранированиями.
const TEXTJ: u8 = 8;
/// Текст с экранированиями JSON5.
const TEXT5: u8 = 9;
/// Текст без экранирования: при записи его нужно добавить.
pub const RAW: u8 = 10;
pub const ARRAY: u8 = 11;
pub const OBJECT: u8 = 12;

#[derive(Debug, Clone, Default)]
pub struct Doc {
    pub bytes: Vec<u8>,
    /// В тексте есть то, чего нет в строгом JSON.
    pub loose: bool,
}

pub fn byte(z: &[u8], at: usize) -> u8 {
    z.get(at).copied().unwrap_or(0)
}

/// Вид узла.
pub fn kind(z: &[u8], at: usize) -> u8 {
    byte(z, at) & 15
}

/// Начало содержимого и конец узла.
pub fn bounds(z: &[u8], at: usize) -> (usize, usize) {
    let size = (byte(z, at) >> 4) as usize;
    let count = match size {
        12 => 1,
        13 => 2,
        14 => 4,
        _ => return (at + 1, at + 1 + size),
    };
    let mut value = 0;
    let mut next = at + 1;
    while next <= at + count {
        value = value << 8 | byte(z, next) as usize;
        next += 1;
    }
    (next, next + value)
}

fn payload(z: &[u8], at: usize) -> &[u8] {
    let (from, to) = bounds(z, at);
    z.get(from..to).unwrap_or(&[])
}

fn header(kind: u8, size: usize) -> Vec<u8> {
    let count = if size <= 11 {
        return vec![(size as u8) << 4 | kind];
    } else if size <= 0xff {
        1
    } else if size <= 0xffff {
        2
    } else {
        4
    };
    let first = match count {
        1 => 12u8,
        2 => 13,
        _ => 14,
    };
    let mut out = vec![first << 4 | kind];
    let mut left = count;
    while left > 0 {
        left -= 1;
        out.push((size >> (8 * left)) as u8);
    }
    out
}

pub fn node(kind: u8, content: &[u8]) -> Vec<u8> {
    let mut out = header(kind, content.len());
    out.extend_from_slice(content);
    out
}

/// Заменить `count` байт с места `at`.
fn splice(z: &mut Vec<u8>, at: usize, count: usize, new: &[u8]) {
    let tail = z.split_off((at + count).min(z.len()));
    z.truncate(at);
    z.extend_from_slice(new);
    z.extend(tail);
}

/// Записать узлу новый размер содержимого.
fn resize(z: &mut Vec<u8>, at: usize, size: usize) {
    let (from, _) = bounds(z, at);
    let new = header(kind(z, at), size);
    splice(z, at, from - at, &new);
}

// ── Разбор текста ────────────────────────────────────────────────────────

fn is_space(b: u8) -> bool {
    matches!(b, 9 | 10 | 13 | 32)
}

/// Символы, которые в строке стоят без экранирования.
fn is_plain(b: u8) -> bool {
    b >= 32 && !matches!(b, b'"' | b'\'' | b'\\')
}

fn is_line_mark(z: &[u8], at: usize) -> bool {
    byte(z, at) == 0xe2 && byte(z, at + 1) == 0x80 && matches!(byte(z, at + 2), 0xa8 | 0xa9)
}

fn hexes(z: &[u8], at: usize, count: usize) -> bool {
    (at..at + count).all(|i| byte(z, i).is_ascii_hexdigit())
}

/// Сколько байт занимают пробелы и комментарии JSON5.
fn blanks(z: &[u8], from: usize) -> usize {
    let mut at = from;
    loop {
        let (next, after) = (byte(z, at + 1), byte(z, at + 2));
        at += match byte(z, at) {
            9..=13 | 32 => 1,
            b'/' if next == b'*' && after != 0 => {
                let mut end = at + 3;
                while byte(z, end) != b'/' || byte(z, end - 1) != b'*' {
                    if byte(z, end) == 0 {
                        return at - from;
                    }
                    end += 1;
                }
                end + 1 - at
            }
            b'/' if next == b'/' => {
                let mut end = at + 2;
                while !matches!(byte(z, end), 0 | b'\n' | b'\r') {
                    if is_line_mark(z, end) {
                        end += 2;
                        break;
                    }
                    end += 1;
                }
                if byte(z, end) != 0 {
                    end += 1;
                }
                end - at
            }
            0xc2 if next == 0xa0 => 2,
            0xe1 if next == 0x9a && after == 0x80 => 3,
            0xe2 if next == 0x80 && matches!(after, 0x80..=0x8a | 0xa8 | 0xa9 | 0xaf) => 3,
            0xe2 if next == 0x81 && after == 0x9f => 3,
            0xe3 if next == 0x80 && after == 0x80 => 3,
            0xef if next == 0xbb && after == 0xbf => 3,
            _ => return at - from,
        };
    }
}

/// Что стоит на месте значения.
enum Step {
    /// Значение; за ним этот байт.
    Next(usize),
    /// Текст кончился.
    End,
    /// `}`, `]`, `,` или `:` на этом месте.
    Mark(u8, usize),
}

/// Место ошибки.
type Parsed<T> = Result<T, usize>;

struct Reader<'z> {
    z: &'z [u8],
    out: Vec<u8>,
    loose: bool,
    depth: usize,
    /// Где стоял последний `}`, `]`, `,` или `:`, встреченный вместо значения.
    mark: usize,
}

impl<'z> Reader<'z> {
    fn at(&self, at: usize) -> u8 {
        byte(self.z, at)
    }

    fn word(&self, at: usize, word: &str) -> bool {
        self.z
            .get(at..at + word.len())
            .is_some_and(|z| z.eq_ignore_ascii_case(word.as_bytes()))
    }

    fn push(&mut self, kind: u8, from: usize, to: usize) {
        self.out.extend(header(kind, to - from));
        self.out
            .extend_from_slice(self.z.get(from..to).unwrap_or(&[]));
    }

    fn value(&mut self, from: usize) -> Parsed<Step> {
        let mut at = from;
        loop {
            match self.at(at) {
                b'{' => return self.object(at),
                b'[' => return self.array(at),
                b'"' | b'\'' => return self.string(at),
                b't' | b'f' | b'n' => return self.name(at),
                b'+' | b'-' | b'.' | b'0'..=b'9' => return self.number(at),
                b if matches!(b, b'}' | b']' | b',' | b':') => {
                    self.mark = at;
                    return Ok(Step::Mark(b, at));
                }
                0 => return Ok(Step::End),
                b if is_space(b) => at += 1,
                _ => {
                    let skip = blanks(self.z, at);
                    if skip == 0 {
                        return self.name(at);
                    }
                    self.loose = true;
                    at += skip;
                }
            }
        }
    }

    fn enter(&mut self, at: usize) -> Parsed<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            Err(at)
        } else {
            Ok(())
        }
    }

    /// Дописать размер контейнера, начатого на `start`.
    fn close(&mut self, start: usize) {
        self.depth -= 1;
        let size = self.out.len() - start - 1;
        resize(&mut self.out, start, size);
    }

    /// Запятая или закрывающая скобка после значения: `true` — конец.
    fn after(&mut self, from: usize, close: u8) -> Parsed<(bool, usize)> {
        match self.value(from) {
            Ok(Step::Mark(mark, at)) if mark == b',' || mark == close => Ok((mark == close, at)),
            _ => {
                let mut at = from;
                while is_space(self.at(at)) {
                    at += 1;
                }
                Err(at)
            }
        }
    }

    fn array(&mut self, open: usize) -> Parsed<Step> {
        let start = self.out.len();
        self.out.push(ARRAY);
        self.enter(open)?;
        let mut at = open + 1;
        loop {
            match self.value(at)? {
                Step::Next(next) => {
                    let (end, place) = self.after(next, b']')?;
                    at = place + 1;
                    if end {
                        break;
                    }
                }
                Step::Mark(b']', place) => {
                    // Запятая перед скобкой — вольность JSON5.
                    self.loose = self.loose || self.out.len() > start + 1;
                    at = place + 1;
                    break;
                }
                _ => return Err(at),
            }
        }
        self.close(start);
        Ok(Step::Next(at))
    }

    fn object(&mut self, open: usize) -> Parsed<Step> {
        let start = self.out.len();
        self.out.push(OBJECT);
        self.enter(open)?;
        let mut at = open + 1;
        loop {
            let label = self.out.len();
            let mut next = match self.value(at) {
                Ok(Step::Next(next)) => next,
                Ok(Step::Mark(b'}', place)) => {
                    self.loose = self.loose || self.out.len() > start + 1;
                    at = place + 1;
                    break;
                }
                found => {
                    self.out.truncate(label);
                    match (self.label(at), found) {
                        (Ok(next), _) => next,
                        (Err(_), Err(place)) => return Err(place),
                        (Err(place), _) => return Err(place),
                    }
                }
            };
            if !(TEXT..=RAW).contains(&kind(&self.out, label)) {
                return Err(at);
            }
            if self.at(next) != b':' {
                next = match self.value(next)? {
                    Step::Mark(b':', place) => place,
                    _ => return Err(next),
                };
            }
            at = next + 1;
            next = match self.value(at)? {
                Step::Next(next) => next,
                _ => return Err(at),
            };
            let (end, place) = self.after(next, b'}')?;
            at = place + 1;
            if end {
                break;
            }
        }
        self.close(start);
        Ok(Step::Next(at))
    }

    /// Ключ без кавычек.
    fn label(&mut self, from: usize) -> Parsed<usize> {
        let start = from + blanks(self.z, from);
        let mut kind = TEXT;
        let mut at = start;
        loop {
            let b = self.at(at);
            let own = b.is_ascii_alphabetic() || matches!(b, b'_' | b'$') || b >= 0x80;
            if b == b'\\' && self.at(at + 1) == b'u' && hexes(self.z, at + 2, 4) {
                kind = TEXTJ;
            } else if at == start {
                if !own {
                    return Err(start);
                }
            } else if !(own || b.is_ascii_digit()) || blanks(self.z, at) > 0 {
                break;
            }
            at += 1;
        }
        self.push(kind, start, at);
        self.loose = true;
        Ok(at)
    }

    fn string(&mut self, open: usize) -> Parsed<Step> {
        let quote = self.at(open);
        let mut kind = TEXT;
        self.loose = self.loose || quote == b'\'';
        let mut at = open + 1;
        loop {
            let b = self.at(at);
            if is_plain(b) {
                at += 1;
                continue;
            }
            if b == quote {
                break;
            }
            if b == b'\\' {
                at += 1;
                let next = self.at(at);
                let usual = matches!(next, b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't');
                if usual || (next == b'u' && hexes(self.z, at + 1, 4)) {
                    if kind == TEXT {
                        kind = TEXTJ;
                    }
                } else if matches!(next, b'\'' | b'v' | b'\n' | b'\r')
                    || (next == b'0' && !self.at(at + 1).is_ascii_digit())
                    || is_line_mark(self.z, at)
                    || (next == b'x' && hexes(self.z, at + 1, 2))
                {
                    if next == b'\r' && self.at(at + 1) == b'\n' {
                        at += 1;
                    }
                    kind = TEXT5;
                    self.loose = true;
                } else {
                    return Err(at);
                }
            } else if b < 32 {
                if b == 0 {
                    return Err(at);
                }
                kind = TEXT5;
                self.loose = true;
            } else if b == b'"' {
                kind = TEXT5;
            }
            at += 1;
        }
        self.push(kind, open + 1, at);
        Ok(Step::Next(at + 1))
    }

    /// `true`, `false`, `null`, а также `NaN` и `Infinity` из JSON5.
    fn name(&mut self, at: usize) -> Parsed<Step> {
        for (word, kind) in [("true", TRUE), ("false", FALSE), ("null", NULL)] {
            let end = at + word.len();
            if self.z.get(at..end) == Some(word.as_bytes()) && !self.at(end).is_ascii_alphanumeric()
            {
                self.out.push(kind);
                return Ok(Step::Next(end));
            }
        }
        for word in ["inf", "infinity", "NaN", "QNaN", "SNaN"] {
            let end = at + word.len();
            if self.word(at, word) && !self.at(end).is_ascii_alphanumeric() {
                if word.starts_with('i') {
                    self.out.extend(node(FLOAT, b"9e999"));
                } else {
                    self.out.push(NULL);
                }
                self.loose = true;
                return Ok(Step::Next(end));
            }
        }
        Err(at)
    }

    fn number(&mut self, from: usize) -> Parsed<Step> {
        let signed = matches!(self.at(from), b'+' | b'-');
        let start = if signed { from + 1 } else { from };
        self.loose = self.loose || self.at(from) == b'+' || self.at(start) == b'.';
        // Вид: +1 — запись JSON5, +2 — вещественное.
        let mut five = self.at(start) == b'.';
        let mut real = false;
        let first = self.at(start);
        let next = self.at(start + 1);
        if first == b'0' && matches!(next, b'x' | b'X') && self.at(start + 2).is_ascii_hexdigit() {
            let mut at = start + 2;
            while self.at(at).is_ascii_hexdigit() {
                at += 1;
            }
            self.loose = true;
            let from = if self.at(from) == b'+' { start } else { from };
            self.push(INT + 1, from, at);
            return Ok(Step::Next(at));
        }
        if first == b'0' && next.is_ascii_digit() {
            return Err(from + 1);
        }
        if signed && !first.is_ascii_digit() && first != b'.' {
            if !self.word(start, "inf") {
                return Err(from);
            }
            self.loose = true;
            let text: &[u8] = if self.at(from) == b'-' {
                b"-9e999"
            } else {
                b"9e999"
            };
            self.out.extend(node(FLOAT, text));
            return Ok(Step::Next(
                from + if self.word(start, "infinity") { 9 } else { 4 },
            ));
        }
        if !signed && first == b'.' && !next.is_ascii_digit() {
            return Err(from);
        }
        let mut power = false;
        let mut at = start;
        loop {
            let b = self.at(at);
            if b == b'.' {
                if real {
                    return Err(at);
                }
                real = true;
            } else if matches!(b, b'e' | b'E') {
                if power {
                    return Err(at);
                }
                if at == start || self.at(at - 1) == b'.' {
                    // Точка без цифр после неё; перед ней цифра обязательна.
                    if at < start + 2 || !self.at(at - 2).is_ascii_digit() {
                        return Err(at);
                    }
                    five = true;
                }
                real = true;
                power = true;
                if matches!(self.at(at + 1), b'+' | b'-') {
                    at += 1;
                }
                if !self.at(at + 1).is_ascii_digit() {
                    return Err(at);
                }
            } else if !b.is_ascii_digit() {
                break;
            }
            at += 1;
        }
        if self.at(at - 1) == b'.' {
            if at < start + 2 || !self.at(at - 2).is_ascii_digit() {
                return Err(at);
            }
            five = true;
        }
        self.loose = self.loose || five;
        let from = if self.at(from) == b'+' { start } else { from };
        self.push(INT + five as u8 + if real { 2 } else { 0 }, from, at);
        Ok(Step::Next(at))
    }
}

/// Разобрать текст; ошибка — место в байтах.
pub fn parse(text: &str) -> Result<Doc, usize> {
    let z = text.as_bytes();
    let mut reader = Reader {
        z,
        out: Vec::new(),
        loose: false,
        depth: 0,
        mark: 0,
    };
    let mut at = match reader.value(0)? {
        Step::Next(at) => at,
        Step::Mark(_, at) => return Err(at),
        Step::End => return Err(0),
    };
    while is_space(reader.at(at)) {
        at += 1;
    }
    if reader.at(at) != 0 {
        at += blanks(reader.z, at);
        if reader.at(at) != 0 {
            return Err(reader.mark);
        }
        reader.loose = true;
    }
    Ok(Doc {
        bytes: reader.out,
        loose: reader.loose,
    })
}

// ── Запись текста ────────────────────────────────────────────────────────

fn push_control(out: &mut Vec<u8>, b: u8) {
    out.push(b'\\');
    match b {
        8 => out.push(b'b'),
        9 => out.push(b't'),
        10 => out.push(b'n'),
        12 => out.push(b'f'),
        13 => out.push(b'r'),
        _ => {
            out.extend_from_slice(b"u00");
            out.push(b"0123456789abcdef"[(b >> 4) as usize]);
            out.push(b"0123456789abcdef"[(b & 15) as usize]);
        }
    }
}

/// Строка в кавычках с экранированием.
pub fn push_quoted(out: &mut Vec<u8>, text: &[u8]) {
    out.push(b'"');
    for b in text {
        if *b < 32 {
            push_control(out, *b);
            continue;
        }
        if matches!(*b, b'"' | b'\\') {
            out.push(b'\\');
        }
        out.push(*b);
    }
    out.push(b'"');
}

/// Экранирования JSON5 превратить в обычные.
fn push_text5(out: &mut Vec<u8>, z: &[u8]) {
    out.push(b'"');
    let mut at = 0;
    while at < z.len() {
        let b = z[at];
        at += 1;
        if b == b'"' {
            out.extend_from_slice(b"\\\"");
        } else if b < 32 {
            push_control(out, b);
        } else if b != b'\\' {
            out.push(b);
        } else {
            let next = byte(z, at);
            at += 1;
            match next {
                b'\'' => out.push(b'\''),
                b'v' => out.extend_from_slice(b"\\u000b"),
                b'0' => out.extend_from_slice(b"\\u0000"),
                b'x' => {
                    out.extend_from_slice(b"\\u00");
                    out.extend_from_slice(z.get(at..at + 2).unwrap_or(&[]));
                    at += 2;
                }
                b'\r' => at += (byte(z, at) == b'\n') as usize,
                b'\n' => {}
                0xe2 => at += 2,
                _ => out.extend_from_slice(&[b'\\', next]),
            }
        }
    }
    out.push(b'"');
}

/// Узел текстом; `Err` — слишком глубокая вложенность.
fn push_node(out: &mut Vec<u8>, z: &[u8], at: usize, depth: usize) -> Result<usize, ()> {
    let (from, end) = bounds(z, at);
    let content = payload(z, at);
    match kind(z, at) {
        NULL => out.extend_from_slice(b"null"),
        TRUE => out.extend_from_slice(b"true"),
        FALSE => out.extend_from_slice(b"false"),
        INT | FLOAT => out.extend_from_slice(content),
        4 => {
            let minus = byte(content, 0) == b'-';
            if minus {
                out.push(b'-');
            }
            let digits = content.get(if minus { 3 } else { 2 }..).unwrap_or(&[]);
            match parse_hex(digits) {
                Some(value) => out.extend_from_slice((value as u64).to_string().as_bytes()),
                None => out.extend_from_slice(b"9.0e999"),
            }
        }
        6 => {
            let mut last = b'-';
            let mut i = 0;
            while i < content.len() {
                let b = content[i];
                if b == b'.' && last == b'-' {
                    out.push(b'0');
                }
                out.push(b);
                if b == b'.' && !byte(content, i + 1).is_ascii_digit() {
                    out.push(b'0');
                }
                last = b;
                i += 1;
            }
        }
        TEXT | TEXTJ => {
            out.push(b'"');
            out.extend_from_slice(content);
            out.push(b'"');
        }
        TEXT5 => push_text5(out, content),
        RAW => push_quoted(out, content),
        found => {
            if depth >= MAX_DEPTH {
                return Err(());
            }
            let object = found == OBJECT;
            out.push(if object { b'{' } else { b'[' });
            let mut next = from;
            let mut number = 0;
            while next < end {
                if number > 0 {
                    out.push(if object && number % 2 == 1 {
                        b':'
                    } else {
                        b','
                    });
                }
                next = push_node(out, z, next, depth + 1)?;
                number += 1;
            }
            out.push(if object { b'}' } else { b']' });
        }
    }
    Ok(end)
}

fn push_pretty(
    out: &mut Vec<u8>,
    z: &[u8],
    at: usize,
    indent: &[u8],
    depth: usize,
) -> Result<usize, ()> {
    let (from, end) = bounds(z, at);
    let object = kind(z, at) == OBJECT;
    if !object && kind(z, at) != ARRAY {
        return push_node(out, z, at, depth);
    }
    out.push(if object { b'{' } else { b'[' });
    if from < end {
        if depth + 1 >= MAX_DEPTH {
            return Err(());
        }
        let mut next = from;
        while next < end {
            out.extend_from_slice(if next > from { b",\n" } else { b"\n" });
            for _ in 0..depth + 1 {
                out.extend_from_slice(indent);
            }
            if object {
                next = push_node(out, z, next, depth + 1)?;
                out.extend_from_slice(b": ");
            }
            next = push_pretty(out, z, next, indent, depth + 1)?;
        }
        out.push(b'\n');
        for _ in 0..depth {
            out.extend_from_slice(indent);
        }
    }
    out.push(if object { b'}' } else { b']' });
    Ok(end)
}

const DEEP: &str = "JSON nested too deep";

pub fn to_text(z: &[u8], at: usize) -> Result<String, String> {
    let mut out = Vec::new();
    match push_node(&mut out, z, at, 0) {
        Ok(_) => Ok(String::from_utf8_lossy(&out).to_string()),
        Err(()) => Err(DEEP.to_string()),
    }
}

pub fn to_pretty(z: &[u8], indent: &str) -> Result<String, String> {
    let mut out = Vec::new();
    match push_pretty(&mut out, z, 0, indent.as_bytes(), 0) {
        Ok(_) => Ok(String::from_utf8_lossy(&out).to_string()),
        Err(()) => Err(DEEP.to_string()),
    }
}

// ── Значения ─────────────────────────────────────────────────────────────

fn hex4(z: &[u8], at: usize) -> u32 {
    let mut out = 0;
    for i in at..at + 4 {
        out = out << 4 | (byte(z, i) as char).to_digit(16).unwrap_or(0);
    }
    out
}

/// Символ, записанный с `\` на месте `at`, и длина записи; `None` — перенос строки.
fn unescape(z: &[u8], at: usize) -> (Option<u32>, usize) {
    let code = match byte(z, at + 1) {
        b'u' => {
            let high = hex4(z, at + 2);
            if high & 0xfc00 == 0xd800 && byte(z, at + 6) == b'\\' && byte(z, at + 7) == b'u' {
                let low = hex4(z, at + 8);
                if low & 0xfc00 == 0xdc00 {
                    return (Some(((high & 0x3ff) << 10) + (low & 0x3ff) + 0x10000), 12);
                }
            }
            return (Some(high), 6);
        }
        b'x' => return (Some(hex4(z, at + 2) >> 8), 4),
        b'b' => 8,
        b'f' => 12,
        b'n' => 10,
        b'r' => 13,
        b't' => 9,
        b'v' => 11,
        b'0' => 0,
        b'\n' => return (None, 2),
        b'\r' => return (None, 2 + (byte(z, at + 2) == b'\n') as usize),
        0xe2 => return (None, 4),
        b => b as u32,
    };
    (Some(code), 2)
}

/// Байты символа; половина суррогатной пары тоже пишется, как в SQLite.
fn push_code(out: &mut Vec<u8>, code: u32) {
    let tail = |shift: u32| 0x80 | (code >> shift & 0x3f) as u8;
    if code < 0x80 {
        out.push(code as u8);
    } else if code < 0x800 {
        out.extend_from_slice(&[0xc0 | (code >> 6) as u8, tail(0)]);
    } else if code < 0x10000 {
        out.extend_from_slice(&[0xe0 | (code >> 12) as u8, tail(6), tail(0)]);
    } else {
        out.extend_from_slice(&[0xf0 | (code >> 18) as u8, tail(12), tail(6), tail(0)]);
    }
}

/// Текст без экранирований.
fn plain_text(z: &[u8], raw: bool) -> String {
    if raw || !z.contains(&b'\\') {
        return String::from_utf8_lossy(z).to_string();
    }
    let mut out = Vec::new();
    let mut at = 0;
    while at < z.len() {
        if z[at] != b'\\' {
            out.push(z[at]);
            at += 1;
            continue;
        }
        let (code, length) = unescape(z, at);
        at += length;
        if let Some(code) = code {
            push_code(&mut out, code);
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

fn is_raw(kind: u8) -> bool {
    kind == TEXT || kind == RAW
}

fn integer<'a>(content: &[u8]) -> Option<Value<'a>> {
    let minus = byte(content, 0) == b'-';
    let digits = if minus { &content[1..] } else { content };
    if byte(digits, 0) == b'0' && matches!(byte(digits, 1), b'x' | b'X') {
        let value = parse_hex(&digits[2..])?;
        let real = value as u64 as f64;
        return Some(if value < 0 {
            Value::Real(if minus { -real } else { real })
        } else {
            Value::Int(if minus { -value } else { value })
        });
    }
    match parse_int(content) {
        (value, IntParse::Exact) => Some(Value::Int(value)),
        (_, IntParse::Border | IntParse::Overflow) => Some(real_value(parse_real(content).value)),
        _ => None,
    }
}

/// Узел значением SQL; массив и объект — текстом JSON.
pub fn to_value<'a>(z: &[u8], at: usize) -> Result<Value<'a>, String> {
    let content = payload(z, at);
    Ok(match kind(z, at) {
        NULL => Value::Null,
        TRUE => Value::Int(1),
        FALSE => Value::Int(0),
        INT | 4 => match integer(content) {
            Some(value) => value,
            None => return Err("malformed JSON".to_string()),
        },
        5 | 6 => real_value(parse_real(content).value),
        found if found <= RAW => text_value(plain_text(content, is_raw(found))),
        _ => json_value(to_text(z, at)?),
    })
}

pub fn type_name(kind: u8) -> &'static str {
    match kind {
        NULL => "null",
        TRUE => "true",
        FALSE => "false",
        3 | 4 => "integer",
        5 | 6 => "real",
        ARRAY => "array",
        OBJECT => "object",
        _ => "text",
    }
}

fn same_label(a: &[u8], raw_a: bool, b: &[u8], raw_b: bool) -> bool {
    if a == b && raw_a == raw_b {
        return true;
    }
    if raw_a && raw_b {
        return false;
    }
    plain_text(a, raw_a) == plain_text(b, raw_b)
}

pub fn array_length(z: &[u8], at: usize) -> usize {
    let (mut next, end) = bounds(z, at);
    let mut count = 0;
    while next < end {
        next = bounds(z, next).1;
        count += 1;
    }
    count
}

// ── Путь ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fail {
    NotFound,
    NotArray,
    TooDeep,
    Path,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    /// Только найти.
    Find,
    Remove,
    Replace,
    Insert,
    Set,
    ArrayInsert,
}

/// Поиск по пути, по дороге — правка.
pub struct Walk<'d> {
    pub z: &'d mut Vec<u8>,
    pub edit: Edit,
    /// Вставляемый узел.
    pub new: &'d [u8],
    /// Место ключа найденного значения; 0 — это не поле объекта.
    pub label: usize,
}

/// Ключ из пути: его байты, без экранирования ли он, и место за ним.
fn path_key(path: &[u8], at: usize) -> Result<(&[u8], bool, usize), Fail> {
    if byte(path, at) == b'"' {
        let mut end = at + 1;
        while !matches!(byte(path, end), 0 | b'"') {
            if path[end] == b'\\' && byte(path, end + 1) != 0 {
                end += 1;
            }
            end += 1;
        }
        if byte(path, end) == 0 {
            return Err(Fail::Path);
        }
        let key = &path[at + 1..end];
        return Ok((key, !key.contains(&b'\\'), end + 1));
    }
    let mut end = at;
    while !matches!(byte(path, end), 0 | b'.' | b'[') {
        end += 1;
    }
    if end == at {
        Err(Fail::Path)
    } else {
        Ok((&path[at..end], true, end))
    }
}

/// Большое число прижимается: столько элементов всё равно не бывает.
fn path_number(path: &[u8], at: &mut usize) -> usize {
    let mut value = 0usize;
    while byte(path, *at).is_ascii_digit() {
        if value < 0xffff_ffff {
            value = value * 10 + (path[*at] - b'0') as usize;
        }
        *at += 1;
    }
    value
}

impl<'d> Walk<'d> {
    /// После правки внутри `root` исправить его размер.
    fn refit(&mut self, root: usize, before: usize) {
        if self.z.len() != before {
            let (from, end) = bounds(self.z, root);
            let size = (end - from + self.z.len()).saturating_sub(before);
            resize(self.z, root, size);
        }
    }

    fn found(&mut self, at: usize, path: &[u8], end: usize, label: usize) -> Result<usize, Fail> {
        self.label = label;
        let to = bounds(self.z, at).1;
        match self.edit {
            Edit::Find | Edit::Insert => {}
            Edit::Remove => {
                let from = if label > 0 { label } else { at };
                splice(self.z, from, to - from, &[]);
            }
            Edit::ArrayInsert => {
                if end == 0 || path[end - 1] != b']' {
                    return Err(Fail::NotArray);
                }
                splice(self.z, at, 0, self.new);
            }
            Edit::Replace | Edit::Set => splice(self.z, at, to - at, self.new),
        }
        Ok(at)
    }

    /// Новое значение с недостающими объектами и массивами вокруг.
    fn build(&self, path: &[u8], at: usize, depth: usize) -> Result<Vec<u8>, Fail> {
        if byte(path, at) == 0 {
            return Ok(self.new.to_vec());
        }
        if depth + 1 >= MAX_DEPTH {
            return Err(Fail::TooDeep);
        }
        let mut inner = vec![if path[at] == b'.' { OBJECT } else { ARRAY }];
        let mut walk = Walk {
            z: &mut inner,
            edit: self.edit,
            new: self.new,
            label: 0,
        };
        walk.step(0, path, at, 0, depth + 1)?;
        Ok(inner)
    }

    /// Шаг пути от узла `root`; `at` — место в пути.
    pub fn step(
        &mut self,
        root: usize,
        path: &[u8],
        at: usize,
        label: usize,
        depth: usize,
    ) -> Result<usize, Fail> {
        let inserts = matches!(self.edit, Edit::Insert | Edit::Set | Edit::ArrayInsert);
        let before = self.z.len();
        match byte(path, at) {
            0 => return self.found(root, path, at, label),
            b'.' => {
                let (key, raw, next) = path_key(path, at + 1)?;
                if kind(self.z, root) != OBJECT {
                    return Err(Fail::NotFound);
                }
                let (mut place, end) = bounds(self.z, root);
                while place < end {
                    let value = bounds(self.z, place).1;
                    let own = is_raw(kind(self.z, place));
                    if same_label(key, raw, payload(self.z, place), own) {
                        if depth + 1 >= MAX_DEPTH {
                            return Err(Fail::TooDeep);
                        }
                        let found = self.step(value, path, next, place, depth + 1);
                        self.refit(root, before);
                        return found;
                    }
                    place = bounds(self.z, value).1;
                }
                if !inserts {
                    return Err(Fail::NotFound);
                }
                if self.edit == Edit::ArrayInsert && !ends_with_index(&path[next..]) {
                    return Err(Fail::NotArray);
                }
                let mut new = node(if raw { RAW } else { TEXT5 }, key);
                new.extend(self.build(path, next, depth)?);
                splice(self.z, end, 0, &new);
                self.refit(root, before);
                Ok(end)
            }
            b'[' => {
                if kind(self.z, root) != ARRAY {
                    return Err(Fail::NotFound);
                }
                let mut next = at + 1;
                let mut index = path_number(path, &mut next);
                if next == at + 1 || byte(path, next) != b']' {
                    if byte(path, at + 1) != b'#' {
                        return Err(Fail::Path);
                    }
                    index = array_length(self.z, root);
                    next = at + 2;
                    if byte(path, next) == b'-' && byte(path, next + 1).is_ascii_digit() {
                        next += 1;
                        let back = path_number(path, &mut next);
                        if back > index {
                            return Err(Fail::NotFound);
                        }
                        index -= back;
                    }
                    if byte(path, next) != b']' {
                        return Err(Fail::Path);
                    }
                }
                let (mut place, end) = bounds(self.z, root);
                while place < end {
                    if index == 0 {
                        if depth + 1 >= MAX_DEPTH {
                            return Err(Fail::TooDeep);
                        }
                        let found = self.step(place, path, next + 1, 0, depth + 1);
                        self.refit(root, before);
                        return found;
                    }
                    index -= 1;
                    place = bounds(self.z, place).1;
                }
                if index > 0 || !inserts {
                    return Err(Fail::NotFound);
                }
                let new = self.build(path, next + 1, depth)?;
                splice(self.z, end, 0, &new);
                self.refit(root, before);
                Ok(end)
            }
            _ => Err(Fail::Path),
        }
    }
}

/// Совпадает ли остаток пути с шаблоном `*]`.
fn ends_with_index(path: &[u8]) -> bool {
    path.last() == Some(&b']')
}

/// `json_patch`: слить `patch` в узел `root`; `false` — вложенность слишком велика. Каждый
/// ключ ищется среди всех ключей узла, поэтому срок проверяется на каждом.
pub fn merge(
    z: &mut Vec<u8>,
    root: usize,
    patch: &[u8],
    from: usize,
    depth: usize,
    deadline: Option<Instant>,
) -> Res<bool> {
    if depth > MAX_DEPTH {
        return Ok(false);
    }
    if kind(patch, from) != OBJECT {
        let to = bounds(z, root).1;
        splice(z, root, to - root, &patch[from..bounds(patch, from).1]);
        return Ok(true);
    }
    if kind(z, root) != OBJECT {
        let to = bounds(z, root).1;
        splice(z, root, to - root, &[OBJECT]);
    }
    let base = z.len();
    let (start, last) = bounds(z, root);
    let (mut next, end) = bounds(patch, from);
    while next < end {
        check_time(deadline)?;
        let value = bounds(patch, next).1;
        let after = bounds(patch, value).1;
        let label = payload(patch, next);
        let raw = is_raw(kind(patch, next));
        let limit = last + z.len() - base;
        let mut place = start;
        while place < limit {
            if same_label(label, raw, payload(z, place), is_raw(kind(z, place))) {
                break;
            }
            place = bounds(z, bounds(z, place).1).1;
        }
        let gone = kind(patch, value) == NULL;
        if place < limit {
            let old = bounds(z, place).1;
            if gone {
                let to = bounds(z, old).1;
                splice(z, place, to - place, &[]);
            } else if !merge(z, old, patch, value, depth + 1, deadline)? {
                return Ok(false);
            }
        } else if !gone {
            let mut new = patch[next..value].to_vec();
            let inner = limit + new.len();
            if kind(patch, value) == OBJECT {
                new.push(NULL);
                splice(z, limit, 0, &new);
                if !merge(z, inner, patch, value, depth + 1, deadline)? {
                    return Ok(false);
                }
            } else {
                new.extend_from_slice(&patch[value..after]);
                splice(z, limit, 0, &new);
            }
        }
        next = after;
    }
    let size = last - start + z.len() - base;
    resize(z, root, size);
    Ok(true)
}
