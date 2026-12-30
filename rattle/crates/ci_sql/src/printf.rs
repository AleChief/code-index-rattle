//! `format()` и `printf()`: язык шаблонов SQLite.

use crate::error::Res;
use crate::eval::{MAX_LENGTH, too_big};
use crate::number::decode_real;
use crate::value::Value;

/// Точность вещественного больше этой SQLite не принимает.
const MAX_PRECISION: i64 = 100_000_000;

/// Между `%` и буквой.
#[derive(Debug, Clone, Copy)]
struct Spec {
    left: bool,
    /// `+`, пробел или 0.
    sign: u8,
    /// `#`.
    alt: bool,
    /// `!`: длины считаются в символах, у чисел больше цифр.
    wide: bool,
    zero: bool,
    comma: bool,
    width: i64,
    /// Отрицательная — не задана.
    precision: i64,
}

const PLAIN: Spec = Spec {
    left: false,
    sign: 0,
    alt: false,
    wide: false,
    zero: false,
    comma: false,
    width: 0,
    precision: -1,
};

struct Args<'v, 'a> {
    values: &'v [Value<'a>],
    used: usize,
}

impl<'v, 'a> Args<'v, 'a> {
    fn next(&mut self) -> Option<&'v Value<'a>> {
        let value = self.values.get(self.used);
        self.used += 1;
        value
    }

    fn int(&mut self) -> i64 {
        self.next().map_or(0, |value| value.as_int())
    }

    fn real(&mut self) -> f64 {
        self.next().map_or(0.0, |value| value.as_real())
    }

    /// Текст до первого NUL; `None` — NULL или аргументы кончились.
    fn text(&mut self) -> Option<Vec<u8>> {
        let value = self.next()?;
        if value.is_null() {
            return None;
        }
        Some(
            until_nul(value.to_owned_text().as_str())
                .as_bytes()
                .to_vec(),
        )
    }
}

/// Строка C кончается на первом NUL.
pub fn until_nul(text: &str) -> &str {
    match text.find('\0') {
        Some(at) => &text[..at],
        None => text,
    }
}

fn byte(text: &[u8], at: usize) -> u8 {
    text.get(at).copied().unwrap_or(0)
}

/// Число как в C: лишние разряды теряются.
fn decimal(text: &[u8], at: &mut usize) -> i64 {
    let mut value = 0u32;
    while byte(text, *at).is_ascii_digit() {
        value = value
            .wrapping_mul(10)
            .wrapping_add((text[*at] - b'0') as u32);
        *at += 1;
    }
    (value & 0x7fff_ffff) as i64
}

/// Разобрать ключи после `%`; `at` встаёт на букву.
fn spec(text: &[u8], at: &mut usize, args: &mut Args) -> Spec {
    let mut spec = PLAIN;
    loop {
        match byte(text, *at) {
            b'-' => spec.left = true,
            b'+' => spec.sign = b'+',
            b' ' => spec.sign = b' ',
            b'#' => spec.alt = true,
            b'!' => spec.wide = true,
            b'0' => spec.zero = true,
            b',' => spec.comma = true,
            b'l' => {
                *at += 1;
                if byte(text, *at) == b'l' {
                    *at += 1;
                }
                return spec;
            }
            b'1'..=b'9' => {
                spec.width = decimal(text, at);
                if !matches!(byte(text, *at), b'.' | b'l') {
                    return spec;
                }
                continue;
            }
            b'*' => {
                let width = args.int() as i32;
                spec.left = spec.left || width < 0;
                spec.width = if width == i32::MIN {
                    0
                } else {
                    width.abs() as i64
                };
                *at += 1;
                if !matches!(byte(text, *at), b'.' | b'l') {
                    return spec;
                }
                continue;
            }
            b'.' => {
                *at += 1;
                if byte(text, *at) == b'*' {
                    let precision = args.int() as i32;
                    spec.precision = if precision == i32::MIN {
                        -1
                    } else {
                        precision.abs() as i64
                    };
                    *at += 1;
                } else {
                    spec.precision = decimal(text, at);
                }
                if byte(text, *at) != b'l' {
                    return spec;
                }
                continue;
            }
            _ => return spec,
        }
        *at += 1;
    }
}

/// Целое: `d i u x X o r p`.
fn integer(mut spec: Spec, kind: u8, value: i64) -> Vec<u8> {
    let signed = matches!(kind, b'd' | b'i' | b'r');
    let (mut rest, sign) = if signed && value < 0 {
        (value.unsigned_abs(), b'-')
    } else {
        (value as u64, if signed { spec.sign } else { 0 })
    };
    let zero = rest == 0;
    let own = if sign != 0 { 1 } else { 0 };
    if spec.zero && spec.precision < spec.width - own {
        spec.precision = spec.width - own;
    }
    // Цифры собираются с конца.
    let mut out: Vec<u8> = Vec::new();
    if kind == b'r' {
        let last = if rest / 10 % 10 == 1 { 0 } else { rest % 10 };
        out.extend_from_slice(match last {
            1 => b"ts",
            2 => b"dn",
            3 => b"dr",
            _ => b"ht",
        });
    }
    let (base, digits): (u64, &[u8]) = match kind {
        b'x' => (16, b"0123456789abcdef"),
        b'X' | b'p' => (16, b"0123456789ABCDEF"),
        b'o' => (8, b"01234567"),
        _ => (10, b"0123456789"),
    };
    loop {
        out.push(digits[(rest % base) as usize]);
        rest /= base;
        if rest == 0 {
            break;
        }
    }
    while (out.len() as i64) < spec.precision {
        out.push(b'0');
    }
    if spec.comma && matches!(kind, b'd' | b'i' | b'u') {
        let mut grouped = Vec::new();
        for digit in out {
            if grouped.len() % 4 == 3 {
                grouped.push(b',');
            }
            grouped.push(digit);
        }
        out = grouped;
    }
    if sign != 0 {
        out.push(sign);
    }
    if spec.alt && !zero {
        out.extend_from_slice(match kind {
            b'x' | b'p' => b"x0",
            b'X' => b"X0",
            b'o' => b"0",
            _ => b"",
        });
    }
    out.reverse();
    out
}

/// Вещественное: `f e E g G`.
fn real(spec: Spec, kind: u8, value: f64) -> Vec<u8> {
    let mut precision = if spec.precision < 0 {
        6
    } else {
        spec.precision.min(MAX_PRECISION)
    };
    let generic = matches!(kind, b'g' | b'G');
    let round = if kind == b'f' {
        -precision
    } else if generic {
        precision = precision.max(1);
        precision
    } else {
        precision + 1
    };
    let mut found = decode_real(value, round as i32, if spec.wide { 20 } else { 16 });
    if found.special == 2 {
        return if spec.zero {
            b"null".to_vec()
        } else {
            b"NaN".to_vec()
        };
    }
    if found.special == 1 && spec.zero {
        found.digits = vec![b'9'];
        found.point = 1000;
    } else if found.special == 1 {
        let mut out = Vec::new();
        if found.negative || spec.sign != 0 {
            out.push(if found.negative { b'-' } else { spec.sign });
        }
        out.extend_from_slice(b"Inf");
        return out;
    }
    let mut sign = if found.negative { b'-' } else { spec.sign };
    if found.negative && spec.alt && spec.sign == 0 && kind == b'f' && found.point as i64 <= round {
        sign = 0;
    }
    let exp = found.point as i64 - 1;
    let mut power = matches!(kind, b'e' | b'E');
    let mut trim = spec.wide;
    if generic {
        precision -= 1;
        trim = !spec.alt;
        if exp < -4 || exp > precision {
            power = true;
        } else {
            precision -= exp;
        }
    }
    let point = precision > 0 || spec.alt || spec.wide;
    let mut out = Vec::new();
    if sign != 0 {
        out.push(sign);
    }
    let digit = |at: i64| -> u8 {
        if at < 0 {
            b'0'
        } else {
            byte(&found.digits, at as usize).max(b'0')
        }
    };
    let whole = if power { 0 } else { exp };
    // Цифра с номером `at` стоит перед 10 в степени `whole - at`.
    let mut at = 0;
    if whole < 0 {
        out.push(b'0');
        at = whole + 1;
    }
    while at <= whole {
        out.push(digit(at));
        let left = whole - at;
        if spec.comma && left > 0 && left % 3 == 0 {
            out.push(b',');
        }
        at += 1;
    }
    if point {
        out.push(b'.');
    }
    let mut left = precision;
    while left > 0 && (at < found.digits.len() as i64 || !trim) {
        out.push(digit(at));
        at += 1;
        left -= 1;
    }
    if trim && point {
        while out.last() == Some(&b'0') {
            out.pop();
        }
        if out.last() == Some(&b'.') {
            if spec.wide {
                out.push(b'0');
            } else {
                out.pop();
            }
        }
    }
    if power {
        out.push(if matches!(kind, b'E' | b'G') {
            b'E'
        } else {
            b'e'
        });
        out.push(if exp < 0 { b'-' } else { b'+' });
        let exp = exp.unsigned_abs();
        if exp < 10 {
            out.push(b'0');
        }
        out.extend_from_slice(exp.to_string().as_bytes());
    }
    let missing = (spec.width - out.len() as i64).max(0) as usize;
    if missing > 0 && spec.zero && !spec.left {
        let from = if sign != 0 { 1 } else { 0 };
        let tail = out.split_off(from);
        out.resize(from + missing, b'0');
        out.extend(tail);
    }
    out
}

fn is_tail(b: u8) -> bool {
    b & 0xc0 == 0x80
}

/// Сколько байт занимают первые `limit` байт или символов.
fn cut(text: &[u8], limit: i64, chars: bool) -> usize {
    if limit < 0 {
        return text.len();
    }
    if !chars {
        return text.len().min(limit as usize);
    }
    let mut at = 0;
    let mut left = limit;
    while at < text.len() && left > 0 {
        at += 1;
        while is_tail(byte(text, at)) {
            at += 1;
        }
        left -= 1;
    }
    at
}

const HEX: &[u8] = b"0123456789abcdef";

fn push_control(out: &mut Vec<u8>, b: u8) {
    out.extend_from_slice(b"u00");
    out.push(HEX[(b >> 4) as usize]);
    out.push(HEX[(b & 15) as usize]);
}

/// `%q`, `%Q`, `%w`.
fn escaped(spec: Spec, kind: u8, text: Option<Vec<u8>>) -> Vec<u8> {
    let quote = kind == b'Q' && text.is_some();
    let text = text.unwrap_or_else(|| {
        if kind == b'Q' {
            b"NULL".to_vec()
        } else {
            b"(NULL)".to_vec()
        }
    });
    let mark = if kind == b'w' { b'"' } else { b'\'' };
    let text = &text[..cut(&text, spec.precision, spec.wide)];
    let control = text.iter().any(|b| *b < 0x20);
    let unistr = spec.alt && kind != b'w' && (control || kind == b'q');
    let call = unistr && quote;
    let mut out = Vec::new();
    if quote {
        out.extend_from_slice(if call { b"unistr('" } else { b"'" });
    }
    for b in text {
        if unistr && *b < 0x20 {
            out.push(b'\\');
            push_control(&mut out, *b);
            continue;
        }
        out.push(*b);
        if *b == mark || (unistr && *b == b'\\') {
            out.push(*b);
        }
    }
    if quote {
        out.extend_from_slice(if call { b"')" } else { b"'" });
    }
    out
}

/// `%j`, `%J`: строка JSON без кавычек и с ними.
fn json_text(spec: Spec, kind: u8, text: Option<Vec<u8>>) -> Vec<u8> {
    let text = match text {
        Some(text) => text,
        None => {
            return if kind == b'J' {
                b"null".to_vec()
            } else {
                Vec::new()
            };
        }
    };
    let mut out = Vec::new();
    if kind == b'J' {
        out.push(b'"');
    }
    for b in &text[..cut(&text, spec.precision, spec.wide)] {
        if *b >= 0x20 && *b != b'"' && *b != b'\\' {
            out.push(*b);
            continue;
        }
        out.push(b'\\');
        match *b {
            8 => out.push(b'b'),
            9 => out.push(b't'),
            10 => out.push(b'n'),
            12 => out.push(b'f'),
            13 => out.push(b'r'),
            b if b < 0x20 => push_control(&mut out, b),
            b => out.push(b),
        }
    }
    if kind == b'J' {
        out.push(b'"');
    }
    out
}

/// `%c`: первый символ, повторённый `точность` раз.
fn one_char(spec: Spec, text: Option<Vec<u8>>) -> Vec<u8> {
    let text = text.unwrap_or_default();
    let mut one = vec![byte(&text, 0)];
    if one[0] & 0xc0 == 0xc0 {
        while one.len() < 4 && is_tail(byte(&text, one.len())) {
            one.push(text[one.len()]);
        }
    }
    let mut out = one.clone();
    let mut count = 1;
    while count < spec.precision {
        out.extend_from_slice(&one);
        count += 1;
    }
    out
}

/// Дополнить пробелами до ширины.
fn pad(out: &mut Vec<u8>, spec: Spec, body: Vec<u8>, chars: bool) {
    let mut length = body.len();
    if chars {
        length -= body.iter().filter(|b| is_tail(**b)).count();
    }
    let missing = (spec.width - length as i64).max(0) as usize;
    if !spec.left {
        out.resize(out.len() + missing, b' ');
    }
    out.extend(body);
    if spec.left {
        out.resize(out.len() + missing, b' ');
    }
}

/// Одно число в указанном виде: `real_as("%.3f")` без разбора шаблона.
pub fn real_text(kind: u8, precision: i64, wide: bool, zero: bool, width: i64, r: f64) -> String {
    let spec = Spec {
        wide,
        zero,
        width,
        precision,
        ..PLAIN
    };
    String::from_utf8_lossy(&real(spec, kind, r)).to_string()
}

/// Литерал SQL для текста: `%Q` или `%#Q`.
pub fn quote_text(text: &str, unistr: bool) -> String {
    let spec = Spec {
        alt: unistr,
        ..PLAIN
    };
    let body = escaped(spec, b'Q', Some(until_nul(text).as_bytes().to_vec()));
    String::from_utf8_lossy(&body).to_string()
}

pub fn format(template: &str, values: &[Value]) -> Res<String> {
    let text = until_nul(template).as_bytes();
    let mut args = Args { values, used: 0 };
    let mut out: Vec<u8> = Vec::new();
    let mut at = 0;
    while at < text.len() {
        if text[at] != b'%' {
            out.push(text[at]);
            at += 1;
            continue;
        }
        at += 1;
        if at >= text.len() {
            out.push(b'%');
            break;
        }
        let spec = spec(text, &mut at, &mut args);
        let kind = byte(text, at);
        at += 1;
        let size = spec.width.saturating_add(spec.precision.max(0));
        if size > MAX_LENGTH as i64 || out.len() > MAX_LENGTH {
            return too_big();
        }
        let mut chars = false;
        let body = match kind {
            b'd' | b'i' | b'u' | b'x' | b'X' | b'o' | b'r' | b'p' => {
                integer(spec, kind, args.int())
            }
            b'f' | b'e' | b'E' | b'g' | b'G' => real(spec, kind, args.real()),
            b'n' => continue,
            b'%' => vec![b'%'],
            b'c' => {
                chars = true;
                one_char(spec, args.text())
            }
            b's' | b'z' => {
                chars = spec.wide;
                let mut text = args.text().unwrap_or_default();
                let length = cut(&text, spec.precision, spec.wide);
                text.truncate(length);
                text
            }
            b'q' | b'Q' | b'w' => {
                chars = spec.wide;
                escaped(spec, kind, args.text())
            }
            b'j' | b'J' => {
                chars = spec.wide;
                json_text(spec, kind, args.text())
            }
            // Неизвестная буква обрывает ответ.
            _ => break,
        };
        pad(&mut out, spec, body, chars);
    }
    if out.len() > MAX_LENGTH {
        return too_big();
    }
    Ok(String::from_utf8_lossy(&out).to_string())
}
