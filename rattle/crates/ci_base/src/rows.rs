//! Записи одного файла индекса и их вид на диске.
//!
//! Тело функции — почти всегда участок текста файла, поэтому хранятся только его границы.
//! Вызовы лежат отдельно от остальных записей: их больше всего, а нужны они не всем.

use crate::lines::LineIndex;
use crate::types::{
    ParseIncomplete, ParseResult, ParsedCall, ParsedClass, ParsedFunction, ParsedImport,
    ParsedVariable,
};
use ci_words::bytes::{Read, Reader, put_flag, put_optional, put_signed, put_size, put_text};
use std::collections::HashMap;

/// Тело функции или класса.
#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    /// Участок текста файла в байтах.
    Part { start: usize, len: usize },
    /// В тексте файла такого участка нет.
    Text(String),
}

impl Default for Body {
    fn default() -> Body {
        Body::Part { start: 0, len: 0 }
    }
}

impl Body {
    pub fn len(&self) -> usize {
        match self {
            Body::Part { len, .. } => *len,
            Body::Text(text) => text.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Помещается ли тело в текст длиной `limit`.
    pub(crate) fn is_within(&self, limit: usize) -> bool {
        match self {
            Body::Part { start, len } => *start <= limit && *len <= limit - *start,
            Body::Text(_) => true,
        }
    }

    /// Тело в тексте файла `content`. `None` — границы не подходят к этому тексту.
    pub fn of<'a>(&'a self, content: &'a str) -> Option<&'a str> {
        match self {
            Body::Part { start, len } => content.get(*start..start.checked_add(*len)?),
            Body::Text(text) => Some(text.as_str()),
        }
    }
}

/// `ParsedFunction` без текста тела.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Function {
    pub name: String,
    pub qualified_name: Option<String>,
    pub line_start: usize,
    pub line_end: usize,
    pub args: Option<String>,
    pub return_type: Option<String>,
    pub docstring: Option<String>,
    pub body: Body,
    pub is_async: bool,
    pub node_hash: String,
    pub override_type: Option<String>,
    pub override_target: Option<String>,
}

/// `ParsedClass` без текста тела.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Class {
    pub name: String,
    pub line_start: usize,
    pub line_end: usize,
    pub bases: Option<String>,
    pub docstring: Option<String>,
    pub body: Body,
    pub node_hash: String,
}

/// Записи файла, кроме вызовов.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rows {
    pub functions: Vec<Function>,
    pub classes: Vec<Class>,
    pub imports: Vec<ParsedImport>,
    pub variables: Vec<ParsedVariable>,
    pub lines_total: usize,
    pub incomplete: Option<ParseIncomplete>,
}

/// Вызов: имена вызывающей и вызываемой — номера в `Calls::names`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Row {
    caller: u32,
    callee: u32,
    line: u32,
}

/// Вызов, записанный в файле.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Call<'a> {
    pub caller: &'a str,
    pub callee: &'a str,
    pub line: usize,
}

/// Вызовы файла. Каждое имя хранится один раз.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Calls {
    names: Vec<String>,
    rows: Vec<Row>,
}

impl Calls {
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn get(&self, at: usize) -> Option<Call<'_>> {
        let row = self.rows.get(at)?;
        Some(Call {
            caller: self.names[row.caller as usize].as_str(),
            callee: self.names[row.callee as usize].as_str(),
            line: row.line as usize,
        })
    }
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

fn packed_hash(text: &str) -> Option<[u8; 32]> {
    let bytes = text.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    let mut at = 0;
    while at < 32 {
        out[at] = hex_digit(bytes[2 * at])? << 4 | hex_digit(bytes[2 * at + 1])?;
        at += 1;
    }
    Some(out)
}

/// SHA-256 в виде текста занимает половину места, любой другой текст хранится как есть.
pub(crate) fn put_hash(out: &mut Vec<u8>, text: &str) {
    match packed_hash(text) {
        Some(bytes) => {
            put_flag(out, true);
            out.extend_from_slice(&bytes);
        }
        None => {
            put_flag(out, false);
            put_text(out, text);
        }
    }
}

pub(crate) fn take_hash(reader: &mut Reader) -> Read<String> {
    if !reader.flag()? {
        return reader.string();
    }
    const DIGITS: [u8; 16] = *b"0123456789abcdef";
    let mut text = String::with_capacity(64);
    for byte in reader.take(32)? {
        text.push(DIGITS[(byte >> 4) as usize] as char);
        text.push(DIGITS[(byte & 15) as usize] as char);
    }
    Ok(text)
}

/// Дальше от начала строки тело не ищется.
const BODY_WINDOW: usize = 64 * 1024;

fn find_near(content: &[u8], body: &[u8], from: usize) -> Option<usize> {
    let first = *body.first()?;
    let last = content.len().checked_sub(body.len())?;
    let mut at = from;
    while at <= last && at - from <= BODY_WINDOW {
        if content[at] == first && content[at..].starts_with(body) {
            return Some(at);
        }
        at += 1;
    }
    None
}

/// Находит тела в тексте файла.
struct BodyFinder<'a> {
    content: &'a str,
    lines: LineIndex,
    /// Начало прежнего тела: в однострочном файле искать от начала строки слишком долго.
    last: usize,
    /// Найденные тела: начало и конец.
    found: Vec<(usize, usize)>,
}

impl<'a> BodyFinder<'a> {
    fn put(&mut self, out: &mut Vec<u8>, body: &str, line: usize) {
        let content = self.content.as_bytes();
        let from = self.lines.start_of(line);
        let mut found = find_near(content, body.as_bytes(), from.max(self.last));
        if found.is_none() && self.last > from {
            found = find_near(content, body.as_bytes(), from);
        }
        match found {
            Some(start) => {
                self.last = start;
                self.found.push((start, start + body.len()));
                put_size(out, start + 1);
                put_size(out, body.len());
            }
            None => {
                put_size(out, 0);
                put_text(out, body);
            }
        }
    }
}

fn take_body(reader: &mut Reader) -> Read<Body> {
    let start = reader.size()?;
    if start == 0 {
        return Ok(Body::Text(reader.string()?));
    }
    Ok(Body::Part {
        start: start - 1,
        len: reader.size()?,
    })
}

fn put_function(out: &mut Vec<u8>, item: &ParsedFunction, bodies: &mut BodyFinder) {
    put_text(out, item.name.as_str());
    put_optional(out, &item.qualified_name);
    put_size(out, item.line_start);
    put_size(out, item.line_end);
    put_optional(out, &item.args);
    put_optional(out, &item.return_type);
    put_optional(out, &item.docstring);
    bodies.put(out, item.body.as_str(), item.line_start);
    put_flag(out, item.is_async);
    put_hash(out, item.node_hash.as_str());
    put_optional(out, &item.override_type);
    put_optional(out, &item.override_target);
}

fn take_function(reader: &mut Reader) -> Read<Function> {
    Ok(Function {
        name: reader.string()?,
        qualified_name: reader.optional()?,
        line_start: reader.small()?,
        line_end: reader.small()?,
        args: reader.optional()?,
        return_type: reader.optional()?,
        docstring: reader.optional()?,
        body: take_body(reader)?,
        is_async: reader.flag()?,
        node_hash: take_hash(reader)?,
        override_type: reader.optional()?,
        override_target: reader.optional()?,
    })
}

fn put_class(out: &mut Vec<u8>, item: &ParsedClass, bodies: &mut BodyFinder) {
    put_text(out, item.name.as_str());
    put_size(out, item.line_start);
    put_size(out, item.line_end);
    put_optional(out, &item.bases);
    put_optional(out, &item.docstring);
    bodies.put(out, item.body.as_str(), item.line_start);
    put_hash(out, item.node_hash.as_str());
}

fn take_class(reader: &mut Reader) -> Read<Class> {
    Ok(Class {
        name: reader.string()?,
        line_start: reader.small()?,
        line_end: reader.small()?,
        bases: reader.optional()?,
        docstring: reader.optional()?,
        body: take_body(reader)?,
        node_hash: take_hash(reader)?,
    })
}

fn put_incomplete(out: &mut Vec<u8>, incomplete: &Option<ParseIncomplete>) {
    let issue = match incomplete {
        Some(issue) => issue,
        None => return put_flag(out, false),
    };
    put_flag(out, true);
    put_text(out, issue.reason.as_str());
    match issue.line {
        Some(line) => {
            put_flag(out, true);
            put_size(out, line);
        }
        None => put_flag(out, false),
    }
    put_size(out, issue.missing.len());
    for name in &issue.missing {
        put_text(out, name.as_str());
    }
}

fn take_incomplete(reader: &mut Reader) -> Read<Option<ParseIncomplete>> {
    if !reader.flag()? {
        return Ok(None);
    }
    let reason = reader.string()?;
    let line = if reader.flag()? {
        Some(reader.small()?)
    } else {
        None
    };
    let count = reader.count(1)?;
    let mut missing = Vec::new();
    while missing.len() < count {
        missing.push(reader.string()?);
    }
    Ok(Some(ParseIncomplete {
        reason,
        line,
        missing,
    }))
}

/// Записи файла с текстом `content`, кроме вызовов. Возвращает места тел, найденных в тексте.
pub(crate) fn put_rows(
    out: &mut Vec<u8>,
    content: &str,
    parsed: &ParseResult,
) -> Vec<(usize, usize)> {
    let mut bodies = BodyFinder {
        content,
        lines: LineIndex::new(
            if parsed.functions.is_empty() && parsed.classes.is_empty() {
                ""
            } else {
                content
            },
        ),
        last: 0,
        found: Vec::new(),
    };
    put_size(out, parsed.functions.len());
    for item in &parsed.functions {
        put_function(out, item, &mut bodies);
    }
    bodies.last = 0;
    put_size(out, parsed.classes.len());
    for item in &parsed.classes {
        put_class(out, item, &mut bodies);
    }
    put_size(out, parsed.imports.len());
    for item in &parsed.imports {
        put_optional(out, &item.module);
        put_optional(out, &item.name);
        put_optional(out, &item.alias);
        put_size(out, item.line);
        put_text(out, item.kind.as_str());
    }
    put_size(out, parsed.variables.len());
    for item in &parsed.variables {
        put_text(out, item.name.as_str());
        put_optional(out, &item.value);
        put_size(out, item.line);
    }
    put_size(out, parsed.lines_total);
    put_incomplete(out, &parsed.incomplete);
    bodies.found
}

pub(crate) fn take_rows(bytes: &[u8]) -> Read<Rows> {
    let mut reader = Reader::new(bytes);
    let mut out = Rows::default();
    let count = reader.count(9)?;
    while out.functions.len() < count {
        out.functions.push(take_function(&mut reader)?);
    }
    let count = reader.count(7)?;
    while out.classes.len() < count {
        out.classes.push(take_class(&mut reader)?);
    }
    let count = reader.count(5)?;
    while out.imports.len() < count {
        out.imports.push(ParsedImport {
            module: reader.optional()?,
            name: reader.optional()?,
            alias: reader.optional()?,
            line: reader.small()?,
            kind: reader.string()?,
        });
    }
    let count = reader.count(3)?;
    while out.variables.len() < count {
        out.variables.push(ParsedVariable {
            name: reader.string()?,
            value: reader.optional()?,
            line: reader.small()?,
        });
    }
    out.lines_total = reader.small()?;
    out.incomplete = take_incomplete(&mut reader)?;
    if !reader.is_done() {
        return Err("после записей файла есть лишнее");
    }
    Ok(out)
}

/// Имена по порядку появления: новое — ноль и текст, известное — номер с единицы.
#[derive(Default)]
struct NameTable<'a> {
    known: HashMap<&'a str, usize>,
}

impl<'a> NameTable<'a> {
    fn put(&mut self, out: &mut Vec<u8>, name: &'a str) {
        if let Some(at) = self.known.get(name) {
            put_size(out, *at);
            return;
        }
        let next = self.known.len() + 1;
        self.known.insert(name, next);
        put_size(out, 0);
        put_text(out, name);
    }
}

fn take_name(reader: &mut Reader, names: &mut Vec<String>) -> Read<u32> {
    let at = reader.size()?;
    if at > names.len() {
        return Err("номер имени за пределами таблицы");
    }
    if at > 0 {
        return Ok(at as u32 - 1);
    }
    names.push(reader.string()?);
    Ok(names.len() as u32 - 1)
}

/// Вызовы отрезками с одной вызывающей; строки — разницей с прежней.
pub(crate) fn put_calls(out: &mut Vec<u8>, calls: &[ParsedCall]) {
    let mut names = NameTable::default();
    put_size(out, calls.len());
    let mut at = 0;
    let mut line = 0i64;
    while at < calls.len() {
        let caller = calls[at].caller.as_str();
        let mut end = at;
        while end < calls.len() && calls[end].caller == caller {
            end += 1;
        }
        names.put(out, caller);
        put_size(out, end - at);
        while at < end {
            names.put(out, calls[at].callee.as_str());
            let next = (calls[at].line as u64).min(u32::MAX as u64) as i64;
            put_signed(out, next - line);
            line = next;
            at += 1;
        }
    }
}

pub(crate) fn take_calls(bytes: &[u8]) -> Read<Calls> {
    let mut reader = Reader::new(bytes);
    let count = reader.count(2)?;
    let mut out = Calls {
        names: Vec::new(),
        rows: Vec::with_capacity(count),
    };
    let mut line = 0i64;
    while out.rows.len() < count {
        let caller = take_name(&mut reader, &mut out.names)?;
        let size = reader.count(2)?;
        if size == 0 || size > count - out.rows.len() {
            return Err("неверное число вызовов");
        }
        let end = out.rows.len() + size;
        while out.rows.len() < end {
            let callee = take_name(&mut reader, &mut out.names)?;
            line = line.saturating_add(reader.signed()?);
            let line = match u32::try_from(line) {
                Ok(line) => line,
                Err(_) => return Err("неверный номер строки"),
            };
            out.rows.push(Row {
                caller,
                callee,
                line,
            });
        }
    }
    if !reader.is_done() {
        return Err("после вызовов файла есть лишнее");
    }
    Ok(out)
}

/// Снова собирает разбор файла. `None` — границы тел не подходят к тексту.
pub(crate) fn parsed_of(rows: &Rows, calls: &Calls, content: &str) -> Option<ParseResult> {
    let mut out = ParseResult {
        imports: rows.imports.clone(),
        variables: rows.variables.clone(),
        lines_total: rows.lines_total,
        incomplete: rows.incomplete.clone(),
        ..ParseResult::default()
    };
    for item in &rows.functions {
        out.functions.push(ParsedFunction {
            name: item.name.clone(),
            qualified_name: item.qualified_name.clone(),
            line_start: item.line_start,
            line_end: item.line_end,
            args: item.args.clone(),
            return_type: item.return_type.clone(),
            docstring: item.docstring.clone(),
            body: item.body.of(content)?.to_string(),
            is_async: item.is_async,
            node_hash: item.node_hash.clone(),
            override_type: item.override_type.clone(),
            override_target: item.override_target.clone(),
        });
    }
    for item in &rows.classes {
        out.classes.push(ParsedClass {
            name: item.name.clone(),
            line_start: item.line_start,
            line_end: item.line_end,
            bases: item.bases.clone(),
            docstring: item.docstring.clone(),
            body: item.body.of(content)?.to_string(),
            node_hash: item.node_hash.clone(),
        });
    }
    let mut at = 0;
    while let Some(call) = calls.get(at) {
        out.calls.push(ParsedCall {
            caller: call.caller.to_string(),
            callee: call.callee.to_string(),
            line: call.line,
        });
        at += 1;
    }
    Some(out)
}
