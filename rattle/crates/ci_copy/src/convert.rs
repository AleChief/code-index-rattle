//! Концы строк, `$Id$` и кодировка: чем файл рабочего дерева отличается от объекта git.
//!
//! Соответствует `convert.c` в git. Внешние фильтры здесь только названы: запускать
//! процессы нельзя, см. `checkout`.

use crate::encode;
use ci_git::attr::Value;
use ci_git::config::Config;
use ci_git::oid::Oid;
use ci_git::sha1::object_id;
use std::collections::BTreeMap;

/// `core.autocrlf` и `core.eol`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Eol {
    auto: Auto,
    is_crlf: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Auto {
    False,
    True,
    Input,
}

/// Что делать с концами строк.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Action {
    /// Ничего.
    #[default]
    Binary,
    /// Текст; в рабочем дереве LF.
    TextLf,
    TextCrlf,
    /// Текст, только если по содержимому это он.
    AutoLf,
    AutoCrlf,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Conversion {
    pub action: Action,
    pub ident: bool,
    /// Кодировка файла в рабочем дереве, если это не UTF-8.
    pub encoding: Option<String>,
    /// Имя драйвера из атрибута `filter`.
    pub filter: Option<String>,
    /// Читает ли git такой объект в память целиком, а не пишет потоком. Записи `$Id$` поток
    /// разбирает немного иначе.
    pub is_whole: bool,
}

impl Eol {
    /// `is_raw` — `core.autocrlf` считается выключенным.
    pub fn of(config: &Config, is_raw: bool) -> Eol {
        let auto = match config.get("core.autocrlf") {
            _ if is_raw => Auto::False,
            Some(text) if text.eq_ignore_ascii_case("input") => Auto::Input,
            _ => {
                if config.flag("core.autocrlf") == Some(true) {
                    Auto::True
                } else {
                    Auto::False
                }
            }
        };
        let eol = config.get("core.eol").unwrap_or("");
        Eol {
            auto,
            is_crlf: match auto {
                Auto::True => true,
                Auto::Input => false,
                Auto::False => eol.eq_ignore_ascii_case("crlf"),
            },
        }
    }
}

/// `text` или прежний `crlf`. `None` — атрибут не задан.
fn text_action(value: Option<&Value>) -> Option<Asked> {
    match value? {
        Value::True => Some(Asked::Text),
        Value::False => Some(Asked::Binary),
        Value::Text(text) if text == "input" => Some(Asked::Input),
        Value::Text(text) if text == "auto" => Some(Asked::Auto),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Asked {
    Text,
    Input,
    Binary,
    Auto,
}

fn asked_text(values: &BTreeMap<String, Value>) -> Option<Asked> {
    match text_action(values.get("text")) {
        Some(asked) => Some(asked),
        None => text_action(values.get("crlf")),
    }
}

/// Атрибут `eol`: нужен ли CRLF.
fn asked_crlf(values: &BTreeMap<String, Value>) -> Option<bool> {
    match values.get("eol") {
        Some(Value::Text(text)) if text == "lf" => Some(false),
        Some(Value::Text(text)) if text == "crlf" => Some(true),
        _ => None,
    }
}

fn action(values: &BTreeMap<String, Value>, eol: Eol) -> Action {
    let asked = asked_text(values);
    if asked == Some(Asked::Binary) {
        return Action::Binary;
    }
    let wanted = asked_crlf(values);
    let of_text = |is_crlf: bool| {
        if is_crlf {
            Action::TextCrlf
        } else {
            Action::TextLf
        }
    };
    let of_auto = |is_crlf: bool| {
        if is_crlf {
            Action::AutoCrlf
        } else {
            Action::AutoLf
        }
    };
    match (asked, wanted) {
        (Some(Asked::Auto), Some(is_crlf)) => of_auto(is_crlf),
        (Some(Asked::Auto), None) => of_auto(eol.is_crlf),
        (_, Some(is_crlf)) => of_text(is_crlf),
        (Some(Asked::Text), None) => of_text(eol.is_crlf),
        (Some(Asked::Input), None) => Action::TextLf,
        _ => match eol.auto {
            Auto::False => Action::Binary,
            Auto::True => Action::AutoCrlf,
            Auto::Input => Action::AutoLf,
        },
    }
}

/// # Ошибки
///
/// `working-tree-encoding` без значения: git на нём останавливается.
pub fn conversion(values: &BTreeMap<String, Value>, eol: Eol) -> Result<Conversion, String> {
    let encoding = match values.get("working-tree-encoding") {
        Some(Value::True | Value::False) => {
            return Err("fatal: true/false are no valid working-tree-encodings".to_string());
        }
        Some(Value::Text(name)) if !ci_git::encoding::is_utf8(name) => Some(name.clone()),
        _ => None,
    };
    let action = action(values, eol);
    let has_encoding = encoding.is_some();
    let is_auto = asked_text(values) == Some(Asked::Auto) && asked_crlf(values).is_none();
    Ok(Conversion {
        action,
        ident: values.get("ident") == Some(&Value::True),
        encoding,
        filter: match values.get("filter") {
            Some(Value::Text(name)) => Some(name.clone()),
            _ => None,
        },
        is_whole: is_auto || action == Action::AutoCrlf || has_encoding,
    })
}

/// Из каких знаков состоит содержимое.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Census {
    nul: usize,
    lone_cr: usize,
    lone_lf: usize,
    crlf: usize,
    printable: usize,
    strange: usize,
}

fn census(data: &[u8]) -> Census {
    let mut out = Census::default();
    let mut at = 0;
    while at < data.len() {
        let byte = data[at];
        at += 1;
        match byte {
            b'\r' => {
                if data.get(at) == Some(&b'\n') {
                    out.crlf += 1;
                    at += 1;
                } else {
                    out.lone_cr += 1;
                }
            }
            b'\n' => out.lone_lf += 1,
            8 | 9 | 12 | 27 => out.printable += 1,
            0 => {
                out.nul += 1;
                out.strange += 1;
            }
            1..=31 | 127 => out.strange += 1,
            _ => out.printable += 1,
        }
    }
    // Знак конца файла из DOS двоичным файл не делает.
    if data.last() == Some(&26) {
        out.strange = out.strange.saturating_sub(1);
    }
    out
}

impl Census {
    fn is_binary(&self) -> bool {
        self.lone_cr > 0 || self.nul > 0 || self.printable >> 7 < self.strange
    }
}

/// Концы строк так, как их называет `git ls-files --eol`.
pub fn eol_name(data: &[u8]) -> &'static str {
    let census = census(data);
    if census.is_binary() {
        return "-text";
    }
    match (census.lone_lf > 0, census.crlf > 0) {
        (true, true) => "mixed",
        (true, false) => "lf",
        (false, true) => "crlf",
        (false, false) => "none",
    }
}

/// Есть ли в тексте хоть один CRLF; двоичный файл — нет.
pub fn has_crlf(data: &[u8]) -> bool {
    let census = census(data);
    !census.is_binary() && census.crlf > 0
}

impl Conversion {
    /// Содержимое объекта `oid` в том виде, в каком git кладёт его в рабочее дерево.
    /// `None` — без изменений.
    pub fn to_file(&self, data: &[u8], oid: &Oid) -> Option<Vec<u8>> {
        let mut out: Option<Vec<u8>> = None;
        if self.ident && !self.is_whole {
            out = Some(with_streamed_ident(data, oid));
        } else if self.ident {
            out = with_ident(data);
        }
        let current = match &out {
            Some(changed) => changed.as_slice(),
            None => data,
        };
        if let Some(changed) = self.with_crlf(current) {
            out = Some(changed);
        }
        if let Some(name) = &self.encoding {
            let current = match &out {
                Some(changed) => changed.as_slice(),
                None => data,
            };
            // Что в кодировку не переводится, git оставляет в UTF-8.
            if let Some(changed) = encode::from_utf8(current, name.as_str()) {
                out = Some(changed);
            }
        }
        out
    }

    fn with_crlf(&self, data: &[u8]) -> Option<Vec<u8>> {
        let is_auto = match self.action {
            Action::TextCrlf => false,
            Action::AutoCrlf => true,
            _ => return None,
        };
        let census = census(data);
        if census.lone_lf == 0 {
            return None;
        }
        if is_auto && (census.crlf > 0 || census.is_binary()) {
            return None;
        }
        let mut out = Vec::with_capacity(data.len() + census.lone_lf);
        let mut previous = 0;
        for byte in data {
            if *byte == b'\n' && previous != b'\r' {
                out.push(b'\r');
            }
            out.push(*byte);
            previous = *byte;
        }
        Some(out)
    }

    /// Файл рабочего дерева в UTF-8.
    pub fn decoded(&self, data: Vec<u8>) -> Vec<u8> {
        if let Some(name) = &self.encoding {
            if let Some(changed) = encode::to_utf8(&data, name.as_str()) {
                return changed;
            }
        }
        data
    }

    pub fn is_auto(&self) -> bool {
        matches!(self.action, Action::AutoLf | Action::AutoCrlf)
    }

    /// То, что git сохранил бы: `data` — после `decoded`. `was_crlf` — есть ли CRLF в
    /// прежнем содержимом: тогда автоматическая замена не действует.
    pub fn to_object(&self, data: Vec<u8>, was_crlf: bool) -> Vec<u8> {
        let mut out = data;
        if self.action != Action::Binary {
            let census = census(&out);
            let is_kept = self.is_auto() && (census.is_binary() || was_crlf);
            if census.crlf > 0 && !is_kept {
                out = without_crlf(&out);
            }
        }
        if self.ident {
            out = without_ident(&out);
        }
        out
    }
}

fn without_crlf(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    for at in 0..data.len() {
        if data[at] != b'\r' || data.get(at + 1) != Some(&b'\n') {
            out.push(data[at]);
        }
    }
    out
}

fn find(data: &[u8], from: usize, byte: u8) -> Option<usize> {
    let rest = data.get(from..)?;
    let at = rest.iter().position(|other: &u8| *other == byte)?;
    Some(from + at)
}

/// `$Id$` раскрывается в `$Id: имя объекта $`. `None` — раскрывать нечего.
fn with_ident(data: &[u8]) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = Vec::new();
    let mut from = 0;
    let mut at = 0;
    let mut mark = String::new();
    while let Some(dollar) = find(data, at, b'$') {
        at = dollar + 1;
        let rest = &data[at..];
        let end = if rest.starts_with(b"Id$") {
            at + 3
        } else if rest.starts_with(b"Id:") {
            let close = match find(data, at + 3, b'$') {
                Some(close) => close,
                None => break,
            };
            // Перевод строки или пробел внутри: это не наша запись.
            let inner = &data[at + 3..close];
            let is_foreign = inner.contains(&b'\n')
                || match find(&data[..close], at + 4, b' ') {
                    Some(space) => space + 1 < close,
                    None => false,
                };
            if is_foreign {
                continue;
            }
            close + 1
        } else {
            continue;
        };
        if mark.is_empty() {
            mark = format!("Id: {} $", object_id("blob", data).to_hex());
        }
        out.extend_from_slice(&data[from..at]);
        out.extend_from_slice(mark.as_bytes());
        from = end;
        at = end;
    }
    if mark.is_empty() {
        return None;
    }
    out.extend_from_slice(&data[from..]);
    Some(out)
}

/// То же, но как `ident_filter_fn` в git. Второй знак доллара в `$$Id$` там обычный знак, а
/// запись без пробела после двоеточия всегда считается своей.
///
/// Ошибка git не повторяется: `$Idx$Id: a$` он записывает как `$Id: имя $`, теряя `$Idx`.
fn with_streamed_ident(data: &[u8], oid: &Oid) -> Vec<u8> {
    let head = b"$Id";
    let mark = format!(": {} $", oid.to_hex());
    let mut out: Vec<u8> = Vec::with_capacity(data.len());
    let mut matched = 0;
    let mut at = 0;
    while at < data.len() {
        let byte = data[at];
        at += 1;
        if matched < head.len() && head[matched] == byte {
            matched += 1;
            continue;
        }
        out.extend_from_slice(&head[..matched]);
        let is_whole = matched == head.len();
        matched = 0;
        if is_whole && byte == b'$' {
            out.extend_from_slice(mark.as_bytes());
        } else if is_whole && byte == b':' {
            let mut end = at;
            while end < data.len() && data[end] != b'$' && data[end] != b'\n' {
                end += 1;
            }
            if data.get(end) == Some(&b'$') && !is_foreign(&data[at..end]) {
                out.extend_from_slice(mark.as_bytes());
                at = end + 1;
            } else {
                let next = data.len().min(end + 1);
                out.push(byte);
                out.extend_from_slice(&data[at..next]);
                at = next;
            }
        } else {
            out.push(byte);
        }
    }
    out.extend_from_slice(&head[..matched]);
    out
}

/// Запись другой системы: внутри есть пробелы. `inner` — между двоеточием и долларом; git
/// смотрит до первого нулевого байта.
fn is_foreign(inner: &[u8]) -> bool {
    if inner.first() != Some(&b' ') {
        return false;
    }
    for at in 1..inner.len() {
        match inner[at] {
            0 => return false,
            b' ' | b'\t' | b'\r' if at + 1 < inner.len() => return true,
            _ => {}
        }
    }
    false
}

/// `$Id: … $` сворачивается в `$Id$`.
fn without_ident(data: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    let mut from = 0;
    let mut at = 0;
    while let Some(dollar) = find(data, at, b'$') {
        at = dollar + 1;
        if !data[at..].starts_with(b"Id:") {
            continue;
        }
        let close = match find(data, at + 3, b'$') {
            Some(close) => close,
            None => break,
        };
        if data[at + 3..close].contains(&b'\n') {
            continue;
        }
        out.extend_from_slice(&data[from..at]);
        out.extend_from_slice(b"Id$");
        from = close + 1;
        at = from;
    }
    out.extend_from_slice(&data[from..]);
    out
}
