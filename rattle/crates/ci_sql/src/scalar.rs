//! Скалярные функции, кроме `coalesce`, `iif`, `min`, `max` и `nullif` (они в `eval`).

use crate::error::{Res, SqlError, check_time, run};
use crate::eval::{MAX_LENGTH, too_big};
use crate::func::Func;
use crate::json_fn;
use crate::number::parse_real;
use crate::pattern::Pattern;
use crate::printf::{format, quote_text, real_text, until_nul};
use crate::value::{Value, blob_value, text_value};
use ci_match::regex::{Regex, Searcher};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// То, что функции помнят от строки к строке.
pub struct Context<'a> {
    json: json_fn::Cache<'a>,
    regex: Option<(String, Searcher)>,
    pattern: Option<(Func, Value<'a>, Value<'a>, Pattern)>,
    /// Миллисекунды от 1970 года: у всего запроса одно время.
    now: i64,
    random: u64,
    deadline: Option<Instant>,
}

fn char_length(text: &str) -> i64 {
    until_nul(text).chars().count() as i64
}

/// Часть текста: исходный текст индекса не копируется.
fn part<'a>(value: &Value<'a>, from: usize, to: usize) -> Value<'a> {
    match value {
        Value::Text(text) => Value::Text(text.get(from..to).unwrap_or("")),
        value => match value.text() {
            Some(text) => text_value(text.get(from..to).unwrap_or("").to_string()),
            None => Value::Null,
        },
    }
}

/// Место символа номер `count` после байта `from`.
fn skip_chars(text: &str, from: usize, count: i64) -> usize {
    if count <= 0 {
        return from;
    }
    let rest = &text[from..];
    // Символов не больше, чем байт.
    if count >= rest.len() as i64 {
        return text.len();
    }
    match rest.char_indices().nth(count as usize) {
        Some((at, _)) => from + at,
        None => text.len(),
    }
}

fn substr<'a>(args: &[Value<'a>]) -> Value<'a> {
    if args.iter().any(|arg| arg.is_null()) {
        return Value::Null;
    }
    let text = match &args[0] {
        // У пустого двоичного значения SQLite не видит данных.
        Value::Blob(bytes) if bytes.is_empty() => return Value::Null,
        Value::Blob(bytes) => Value::Blob(bytes.clone()),
        value => value.to_text(),
    };
    let mut start = args[1].as_int();
    let mut count = args.get(2).map_or(i64::MAX, |count| count.as_int());
    if start < 0 {
        let length = match &text {
            Value::Blob(bytes) => bytes.len() as i64,
            value => char_length(value.text().unwrap_or("")),
        };
        start = start.saturating_add(length);
        if start < 0 {
            count = if count < 0 {
                0
            } else {
                count.saturating_add(start)
            };
            start = 0;
        }
    } else if start > 0 {
        start -= 1;
    } else if count > 0 {
        count -= 1;
    }
    if count < 0 {
        // Отрицательная длина — символы перед началом.
        count = if count < -start { start } else { -count };
        start -= count;
    }
    if let Value::Blob(bytes) = &text {
        let from = (start.max(0) as u64).min(bytes.len() as u64) as usize;
        let to = from + (count.max(0) as u64).min((bytes.len() - from) as u64) as usize;
        return blob_value(bytes[from..to].to_vec());
    }
    let whole = until_nul(text.text().unwrap_or(""));
    let from = skip_chars(whole, 0, start);
    let to = skip_chars(whole, from, count);
    part(&text, from, to)
}

fn trim<'a>(args: &[Value<'a>], left: bool, right: bool) -> Value<'a> {
    if args.iter().any(|arg| arg.is_null()) {
        return Value::Null;
    }
    let text = args[0].to_text();
    let mut chars: Vec<char> = match args.get(1) {
        Some(chars) => until_nul(chars.to_owned_text().as_str()).chars().collect(),
        None => vec![' '],
    };
    chars.sort_unstable();
    chars.dedup();
    let whole = text.text().unwrap_or("");
    let mut from = 0;
    let mut to = whole.len();
    if left {
        for c in whole.chars() {
            if chars.binary_search(&c).is_err() {
                break;
            }
            from += c.len_utf8();
        }
    }
    if right {
        for c in whole[from..].chars().rev() {
            if chars.binary_search(&c).is_err() {
                break;
            }
            to -= c.len_utf8();
        }
    }
    part(&text, from, to)
}

fn instr<'a>(args: &[Value<'a>], deadline: Option<Instant>) -> Res<Value<'a>> {
    if args[0].is_null() || args[1].is_null() {
        return Ok(Value::Null);
    }
    if let (Value::Blob(hay), Value::Blob(needle)) = (&args[0], &args[1]) {
        let mut at = 0;
        while at + needle.len() <= hay.len() {
            if hay[at..].starts_with(needle) {
                return Ok(Value::Int(at as i64 + 1));
            }
            at += 1;
            if at % 1024 == 0 {
                check_time(deadline)?;
            }
        }
        return Ok(Value::Int(0));
    }
    let (hay, needle) = (args[0].to_text(), args[1].to_text());
    let hay = hay.text().unwrap_or("");
    Ok(Value::Int(match hay.find(needle.text().unwrap_or("")) {
        Some(at) => hay[..at].chars().count() as i64 + 1,
        None => 0,
    }))
}

fn replace<'a>(args: &[Value<'a>]) -> Res<Value<'a>> {
    let text = args[0].to_text();
    let (from, to) = (args[1].to_owned_text(), args[2].to_owned_text());
    let source = text.text().unwrap_or("");
    let nothing = from.is_empty() || from.starts_with('\0');
    // С пустым вторым аргументом до третьего SQLite не доходит.
    if args[0].is_null() || args[1].is_null() || (args[2].is_null() && !nothing) {
        return Ok(Value::Null);
    }
    if nothing || !source.contains(from.as_str()) {
        return Ok(match text {
            Value::Json(text) => Value::Str(text),
            text => text,
        });
    }
    if to.len() > from.len() {
        let count = source.matches(from.as_str()).count();
        if source.len() + count * (to.len() - from.len()) > MAX_LENGTH {
            return too_big();
        }
    }
    Ok(text_value(source.replace(from.as_str(), to.as_str())))
}

fn round<'a>(args: &[Value<'a>]) -> Value<'a> {
    if args.iter().any(|arg| arg.is_null()) {
        return Value::Null;
    }
    let digits = args.get(1).map_or(0, |digits| digits.as_int()).clamp(0, 30);
    let r = args[0].as_real();
    if !(-4503599627370496.0..=4503599627370496.0).contains(&r) {
        return Value::Real(r);
    }
    if digits == 0 {
        return Value::Real((r + if r < 0.0 { -0.5 } else { 0.5 }) as i64 as f64);
    }
    let text = real_text(b'f', digits, true, false, 0, r);
    Value::Real(parse_real(text.as_bytes()).value)
}

fn quote<'a>(value: &Value, unistr: bool) -> Value<'a> {
    text_value(match value {
        Value::Null => "NULL".to_string(),
        Value::Int(i) => i.to_string(),
        Value::Real(r) => real_text(b'g', 17, true, true, 0, *r),
        Value::Blob(bytes) => format!("X'{}'", hex(bytes)),
        value => quote_text(value.text().unwrap_or(""), unistr),
    })
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        for digit in [b >> 4, b & 15] {
            out.push(b"0123456789ABCDEF"[digit as usize] as char);
        }
    }
    out
}

fn bytes_of(value: &Value) -> Vec<u8> {
    match value {
        Value::Blob(bytes) => bytes.to_vec(),
        value => value.to_owned_text().into_bytes(),
    }
}

fn hex_digit(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|digit| digit as u8)
}

fn unhex<'a>(args: &[Value<'a>]) -> Value<'a> {
    if args.iter().any(|arg| arg.is_null()) {
        return Value::Null;
    }
    let text = args[0].to_owned_text();
    let mut skip: Vec<char> = Vec::new();
    if let Some(chars) = args.get(1) {
        skip.extend(chars.to_owned_text().chars());
        skip.sort_unstable();
        skip.dedup();
    }
    let mut out = Vec::new();
    let mut high: Option<u8> = None;
    for c in until_nul(text.as_str()).chars() {
        let digit = if c.is_ascii() {
            hex_digit(c as u8)
        } else {
            None
        };
        match (high, digit) {
            (None, Some(digit)) => high = Some(digit),
            (Some(first), Some(digit)) => {
                out.push(first << 4 | digit);
                high = None;
            }
            (None, None) if skip.binary_search(&c).is_ok() => {}
            _ => return Value::Null,
        }
    }
    if high.is_some() {
        Value::Null
    } else {
        blob_value(out)
    }
}

fn unistr<'a>(value: &Value) -> Res<Value<'a>> {
    if value.is_null() {
        return Ok(Value::Null);
    }
    let text = value.to_owned_text();
    let mut out = String::new();
    let mut rest = text.as_str();
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        if let Some(tail) = rest.strip_prefix('\\') {
            out.push('\\');
            rest = tail;
            continue;
        }
        let (skip, count) = match rest.as_bytes().first() {
            Some(b'+') => (1, 6),
            Some(b'u') => (1, 4),
            Some(b'U') => (1, 8),
            _ => (0, 4),
        };
        let digits = match rest.get(skip..skip + count) {
            Some(digits) if digits.bytes().all(|b| b.is_ascii_hexdigit()) => digits,
            _ => return run("invalid Unicode escape"),
        };
        let code = u32::from_str_radix(digits, 16).unwrap_or(0xfffd);
        out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
        rest = &rest[skip + count..];
    }
    out.push_str(rest);
    Ok(text_value(out))
}

/// Коды букв от A до Z.
const SOUNDEX: &[u8; 26] = b"01230120022455012623010202";

fn soundex<'a>(value: &Value) -> Value<'a> {
    let text = value.to_owned_text();
    let bytes = until_nul(text.as_str()).as_bytes();
    let first = match bytes.iter().position(|b| b.is_ascii_alphabetic()) {
        Some(first) => first,
        None => return Value::Text("?000"),
    };
    let code = |b: u8| -> u8 {
        // Старший бит SQLite отбрасывает.
        let b = b & 0x7f;
        if b.is_ascii_alphabetic() {
            SOUNDEX[(b.to_ascii_uppercase() - b'A') as usize]
        } else {
            b'0'
        }
    };
    let mut out = String::new();
    out.push(bytes[first].to_ascii_uppercase() as char);
    let mut last = code(bytes[first]);
    for b in &bytes[first..] {
        if out.len() == 4 {
            break;
        }
        let next = code(*b);
        if next != b'0' && next != last {
            out.push(next as char);
        }
        last = next;
    }
    while out.len() < 4 {
        out.push('0');
    }
    text_value(out)
}

fn from_codes<'a>(args: &[Value<'a>]) -> Value<'a> {
    let mut out = String::new();
    for arg in args {
        let code = arg.as_int();
        let c = if (0..=0x10ffff).contains(&code) {
            char::from_u32(code as u32)
        } else {
            None
        };
        out.push(c.unwrap_or('\u{fffd}'));
    }
    text_value(out)
}

fn join<'a>(args: &[Value<'a>], separator: &str) -> Res<Value<'a>> {
    let mut out = String::new();
    let mut first = true;
    for arg in args {
        if arg.is_null() {
            continue;
        }
        if !first {
            out.push_str(separator);
        }
        first = false;
        let text = arg.to_text();
        out.push_str(text.text().unwrap_or(""));
        if out.len() > MAX_LENGTH {
            return too_big();
        }
    }
    Ok(text_value(out))
}

/// Регистр по Unicode: оригинал заменил этими функциями встроенные.
fn change_case<'a>(value: &Value<'a>, upper: bool) -> Value<'a> {
    let text = match value {
        Value::Null => return Value::Null,
        Value::Real(r) => r.to_string(),
        value => value.to_owned_text(),
    };
    text_value(if upper {
        text.to_uppercase()
    } else {
        text.to_lowercase()
    })
}

fn kind_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "Null",
        Value::Int(_) => "Integer",
        Value::Real(_) => "Real",
        Value::Blob(_) => "Blob",
        _ => "Text",
    }
}

/// Функции оригинала принимают только текст.
fn text_argument(args: &[Value], at: usize) -> Res<String> {
    match args[at].text() {
        Some(text) => Ok(text.to_string()),
        None => Err(SqlError::Run(format!(
            "Invalid function parameter type {} at index {at}",
            kind_name(&args[at])
        ))),
    }
}

fn same_argument(a: &Value, b: &Value) -> bool {
    match (a.text(), b.text()) {
        (Some(x), Some(y)) => x == y,
        _ => a.is_null() && b.is_null(),
    }
}

impl<'a> Context<'a> {
    pub fn new(deadline: Option<Instant>) -> Context<'a> {
        let now = match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(time) => time.as_millis() as i64,
            Err(_) => 0,
        };
        Context {
            json: json_fn::Cache::new(deadline),
            regex: None,
            pattern: None,
            now,
            random: (now as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1,
            deadline,
        }
    }

    fn next_random(&mut self) -> u64 {
        // xorshift64*
        let mut x = self.random;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.random = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn regexp(&mut self, args: &[Value<'a>]) -> Res<Value<'a>> {
        let pattern = text_argument(args, 0)?;
        if args[1].text().is_none() {
            text_argument(args, 1)?;
        }
        let source = args[1].text().unwrap_or("");
        let known = self.regex.as_ref().is_some_and(|known| known.0 == pattern);
        if !known {
            let regex = match Regex::with_options(pattern.as_str(), true, false) {
                Ok(regex) => regex,
                Err(message) => return Err(SqlError::Run(message)),
            };
            self.regex = Some((pattern, regex.searcher()));
        }
        let found = match &mut self.regex {
            // `$` в многострочном режиме стоит перед `\n`, возврат каретки мешал бы.
            Some((_, searcher)) if source.contains('\r') => {
                searcher.is_match(source.replace("\r\n", "\n").as_str())
            }
            Some((_, searcher)) => searcher.is_match(source),
            None => false,
        };
        Ok(Value::Int(found as i64))
    }

    /// `like(шаблон, текст[, знак])`, `glob(шаблон, текст)`.
    fn like(&mut self, func: Func, args: &[Value<'a>]) -> Res<Value<'a>> {
        let escape = args.get(2).cloned().unwrap_or(Value::Null);
        if args.len() > 2 && escape.is_null() {
            return Ok(Value::Null);
        }
        let pattern = args[0].to_text();
        let known = match &self.pattern {
            Some((kind, text, sign, _)) => {
                *kind == func && same_argument(text, &pattern) && same_argument(sign, &escape)
            }
            None => false,
        };
        if !known {
            let mut sign = None;
            if args.len() > 2 {
                let text = escape.to_owned_text();
                let mut chars = until_nul(text.as_str()).chars();
                sign = chars.next();
                if sign.is_none() || chars.next().is_some() {
                    return run("ESCAPE expression must be a single character");
                }
            }
            let text = pattern.text().unwrap_or("");
            let made = if func == Func::Glob {
                Pattern::glob(text)?
            } else {
                Pattern::like(text, sign)?
            };
            self.pattern = Some((func, pattern.clone(), escape, made));
        }
        if pattern.is_null() || args[1].is_null() {
            return Ok(Value::Null);
        }
        let text = args[1].to_text();
        Ok(match &self.pattern {
            Some((_, _, _, made)) => {
                Value::Int(made.matches(text.text().unwrap_or(""), self.deadline)? as i64)
            }
            None => Value::Null,
        })
    }

    pub fn call(&mut self, func: Func, mut args: Vec<Value<'a>>) -> Res<Value<'a>> {
        Ok(match func {
            Func::Abs => match &args[0] {
                Value::Null => Value::Null,
                Value::Int(i64::MIN) => return run("integer overflow"),
                Value::Int(i) => Value::Int(i.abs()),
                value => {
                    // У отрицательного нуля SQLite знак не меняет.
                    let real = value.as_real();
                    Value::Real(if real < 0.0 { -real } else { real })
                }
            },
            Func::Changes => Value::Int(0),
            Func::Char => from_codes(&args),
            Func::Concat => return join(&args, ""),
            Func::ConcatWs => {
                if args[0].is_null() {
                    return Ok(Value::Null);
                }
                return join(&args[1..], args[0].to_owned_text().as_str());
            }
            Func::Date
            | Func::DateTime
            | Func::Time
            | Func::TimeDiff
            | Func::StrfTime
            | Func::JulianDay
            | Func::UnixEpoch
            | Func::CurrentDate
            | Func::CurrentTime
            | Func::CurrentTimestamp => return crate::date::call(func, &args, self.now),
            Func::Format => match args.first() {
                Some(template) if !template.is_null() => {
                    text_value(format(template.to_owned_text().as_str(), &args[1..])?)
                }
                _ => Value::Null,
            },
            Func::Glob | Func::Like => return self.like(func, &args),
            Func::Hex => {
                let bytes = bytes_of(&args[0]);
                if bytes.len() * 2 > MAX_LENGTH {
                    return too_big();
                }
                text_value(hex(&bytes))
            }
            Func::Instr => instr(&args, self.deadline)?,
            Func::Length => match &args[0] {
                Value::Null => Value::Null,
                Value::Blob(bytes) => Value::Int(bytes.len() as i64),
                value => match value.text() {
                    Some(text) => Value::Int(char_length(text)),
                    None => Value::Int(value.to_owned_text().len() as i64),
                },
            },
            Func::OctetLength => match &args[0] {
                Value::Null => Value::Null,
                Value::Blob(bytes) => Value::Int(bytes.len() as i64),
                value => match value.text() {
                    Some(text) => Value::Int(text.len() as i64),
                    None => Value::Int(value.to_owned_text().len() as i64),
                },
            },
            Func::Likely => args.swap_remove(0),
            Func::Lower => change_case(&args[0], false),
            Func::Upper => change_case(&args[0], true),
            Func::LTrim => trim(&args, true, false),
            Func::RTrim => trim(&args, false, true),
            Func::Trim => trim(&args, true, true),
            Func::Nfc => text_value(ci_tools::unicode::nfc(text_argument(&args, 0)?.as_str())),
            Func::Quote => quote(&args[0], false),
            Func::UnistrQuote => quote(&args[0], true),
            Func::Random => {
                let value = self.next_random() as i64;
                Value::Int(if value < 0 {
                    -(value & i64::MAX)
                } else {
                    value
                })
            }
            Func::RandomBlob => {
                let count = args[0].as_int().max(1);
                if count > MAX_LENGTH as i64 {
                    return too_big();
                }
                let mut out = Vec::new();
                while (out.len() as i64) < count {
                    out.push((self.next_random() >> 32) as u8);
                }
                blob_value(out)
            }
            Func::LoadExtension => return run("not authorized"),
            Func::Match => return run("unable to use function MATCH in the requested context"),
            Func::Regexp => return self.regexp(&args),
            Func::Replace => return replace(&args),
            Func::Round => round(&args),
            Func::Sign => match args.swap_remove(0).numeric_argument() {
                Value::Int(i) => Value::Int(i.signum()),
                Value::Real(r) if r > 0.0 => Value::Int(1),
                Value::Real(r) => Value::Int(if r < 0.0 { -1 } else { 0 }),
                _ => Value::Null,
            },
            Func::Soundex => soundex(&args[0]),
            Func::SourceId => {
                return crate::error::unsupported("sqlite_source_id()", crate::error::NO_OFFSET);
            }
            Func::Substr => substr(&args),
            Func::Subtype => Value::Int(if matches!(args[0], Value::Json(_)) {
                74
            } else {
                0
            }),
            Func::TypeOf => Value::Text(match &args[0] {
                Value::Null => "null",
                Value::Int(_) => "integer",
                Value::Real(_) => "real",
                Value::Blob(_) => "blob",
                _ => "text",
            }),
            Func::Unhex => unhex(&args),
            Func::Unicode => match args[0].to_text().text() {
                Some(text) => match until_nul(text).chars().next() {
                    Some(c) => Value::Int(c as i64),
                    None => Value::Null,
                },
                None => Value::Null,
            },
            Func::Unistr => return unistr(&args[0]),
            Func::Version => Value::Text("3.54.1"),
            Func::ZeroBlob => {
                let count = args[0].as_int().max(0);
                if count > MAX_LENGTH as i64 {
                    return too_big();
                }
                blob_value(vec![0; count as usize])
            }
            Func::Coalesce | Func::Iif | Func::Max | Func::Min | Func::NullIf => {
                return run("внутренняя ошибка: функция вычисляется в другом месте");
            }
            func => return json_fn::call(&mut self.json, func, &args),
        })
    }
}
