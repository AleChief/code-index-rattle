//! Функции `json_*` и таблицы `json_each`, `json_tree`.

use crate::error::{NO_OFFSET, Res, SqlError, check_time, run, unsupported};
use crate::exec::{Vals, no_memory, weight};
use crate::func::Func;
use crate::json::{self, Doc, Edit, Fail, Walk};
use crate::number::parse_int;
use crate::printf::{quote_text, real_text, until_nul};
use crate::value::{Value, json_value, text_value};
use std::rc::Rc;
use std::time::Instant;

/// Последние разобранные тексты: в одной строке ответа часто берут несколько полей.
#[derive(Default)]
pub struct Cache<'a> {
    docs: Vec<(Value<'a>, Rc<Doc>)>,
    /// Путей в одном вызове бывает тысяча, и ради каждого текст просматривается заново.
    deadline: Option<Instant>,
}

const MALFORMED: &str = "malformed JSON";

fn fail<T>(message: String) -> Res<T> {
    Err(SqlError::Run(message))
}

/// Похож ли blob на JSONB: такой вход порт не читает.
fn check_blob(value: &Value) -> Res<()> {
    if let Value::Blob(bytes) = value {
        let (from, to) = json::bounds(bytes, 0);
        let kind = json::kind(bytes, 0);
        let sized = kind > 2 || from == to;
        if !bytes.is_empty() && kind <= json::OBJECT && to == bytes.len() && sized {
            return unsupported("JSON в двоичном виде (JSONB)", NO_OFFSET);
        }
    }
    Ok(())
}

fn same_text(a: &Value, b: &Value) -> bool {
    match (a.text(), b.text()) {
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

impl<'a> Cache<'a> {
    pub fn new(deadline: Option<Instant>) -> Cache<'a> {
        Cache {
            docs: Vec::new(),
            deadline,
        }
    }

    /// Разобранный аргумент; `None` — NULL.
    fn doc(&mut self, value: &Value<'a>) -> Res<Option<Rc<Doc>>> {
        if value.is_null() {
            return Ok(None);
        }
        check_blob(value)?;
        let value = value.to_text();
        for (text, doc) in &self.docs {
            if same_text(text, &value) {
                return Ok(Some(doc.clone()));
            }
        }
        let doc = match json::parse(value.text().unwrap_or("")) {
            Ok(doc) => Rc::new(doc),
            Err(_) => return run(MALFORMED),
        };
        if self.docs.len() >= 4 {
            self.docs.remove(0);
        }
        self.docs.push((value, doc.clone()));
        Ok(Some(doc))
    }
}

fn bad_path<T>(path: &str, why: Fail) -> Res<T> {
    let quoted = quote_text(path, false);
    fail(match why {
        Fail::NotArray => format!("not an array element: {quoted}"),
        Fail::TooDeep => "JSON path too deep".to_string(),
        _ => format!("bad JSON path: {quoted}"),
    })
}

/// Путь из аргумента; `None` — NULL.
fn path_text(value: &Value) -> Option<String> {
    if value.is_null() {
        return None;
    }
    let text = value.to_owned_text();
    Some(until_nul(text.as_str()).to_string())
}

/// Найти узел по пути после `$`.
fn find(doc: &Rc<Doc>, path: &str, shown: &str) -> Res<Option<(usize, usize)>> {
    // Правки нет, но обход общий с правкой и просит изменяемый вид.
    if path.is_empty() {
        return Ok(Some((0, 0)));
    }
    let mut bytes = doc.bytes.clone();
    let mut walk = Walk {
        z: &mut bytes,
        edit: Edit::Find,
        new: &[],
        label: 0,
    };
    match walk.step(0, path.as_bytes(), 0, 0, 0) {
        Ok(at) => Ok(Some((at, walk.label))),
        Err(Fail::NotFound) => Ok(None),
        Err(why) => bad_path(shown, why),
    }
}

fn text_of(z: &[u8], at: usize) -> Res<String> {
    json::to_text(z, at).or_else(fail)
}

fn value_of<'a>(z: &[u8], at: usize) -> Res<Value<'a>> {
    json::to_value(z, at).or_else(fail)
}

/// Дописать значение SQL текстом JSON.
pub fn push_value(out: &mut Vec<u8>, value: &Value) -> Res<()> {
    match value {
        Value::Null => out.extend_from_slice(b"null"),
        Value::Real(r) => {
            out.extend_from_slice(real_text(b'g', 17, true, true, 0, *r).as_bytes());
        }
        Value::Json(text) => out.extend_from_slice(text.as_bytes()),
        Value::Blob(_) => {
            check_blob(value)?;
            return run("JSON cannot hold BLOB values");
        }
        value => match value.text() {
            Some(text) => json::push_quoted(out, text.as_bytes()),
            None => out.extend_from_slice(value.to_owned_text().as_bytes()),
        },
    }
    Ok(())
}

fn finish<'a>(out: Vec<u8>) -> Value<'a> {
    json_value(String::from_utf8_lossy(&out).to_string())
}

/// Значение SQL узлом.
fn new_node(value: &Value) -> Res<Vec<u8>> {
    Ok(match value {
        Value::Null => vec![json::NULL],
        Value::Blob(_) => {
            check_blob(value)?;
            return run("JSON cannot hold BLOB values");
        }
        Value::Json(text) => match json::parse(text.as_str()) {
            Ok(doc) => doc.bytes,
            Err(_) => return run(MALFORMED),
        },
        Value::Int(i) => json::node(json::INT, i.to_string().as_bytes()),
        Value::Real(r) if r.is_infinite() => {
            json::node(json::FLOAT, if *r < 0.0 { b"-9e999" } else { b"9e999" })
        }
        Value::Real(_) => json::node(json::FLOAT, value.to_owned_text().as_bytes()),
        value => json::node(json::RAW, value.text().unwrap_or("").as_bytes()),
    })
}

fn extract<'a>(cache: &mut Cache<'a>, args: &[Value<'a>]) -> Res<Value<'a>> {
    if args.len() < 2 {
        return Ok(Value::Null);
    }
    let doc = match cache.doc(&args[0])? {
        Some(doc) => doc,
        None => return Ok(Value::Null),
    };
    let many = args.len() > 2;
    let mut out = vec![b'['];
    for arg in &args[1..] {
        check_time(cache.deadline)?;
        let path = match path_text(arg) {
            Some(path) => path,
            None => return Ok(Value::Null),
        };
        let steps = match path.strip_prefix('$') {
            Some(steps) => steps,
            None => return bad_path(path.as_str(), Fail::Path),
        };
        let found = find(&doc, steps, path.as_str())?;
        if !many {
            return match found {
                Some((at, _)) => value_of(&doc.bytes, at),
                None => Ok(Value::Null),
            };
        }
        if out.len() > 1 {
            out.push(b',');
        }
        match found {
            Some((at, _)) => out.extend_from_slice(text_of(&doc.bytes, at)?.as_bytes()),
            None => out.extend_from_slice(b"null"),
        }
    }
    out.push(b']');
    Ok(finish(out))
}

/// `->` и `->>`: путь без `$` — ключ или номер.
fn arrow<'a>(cache: &mut Cache<'a>, args: &[Value<'a>], text: bool) -> Res<Value<'a>> {
    let doc = match cache.doc(&args[0])? {
        Some(doc) => doc,
        None => return Ok(Value::Null),
    };
    let path = match path_text(&args[1]) {
        Some(path) => path,
        None => return Ok(Value::Null),
    };
    let word = path.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    let steps = if let Some(steps) = path.strip_prefix('$') {
        steps.to_string()
    } else if let Value::Int(number) = &args[1] {
        format!("[{}{number}]", if *number < 0 { "#" } else { "" })
    } else if word {
        format!(".{path}")
    } else if path.starts_with('[') && path.len() >= 3 && path.ends_with(']') {
        path.clone()
    } else {
        format!(".\"{path}\"")
    };
    let at = match find(&doc, steps.as_str(), path.as_str())? {
        Some((at, _)) => at,
        None => return Ok(Value::Null),
    };
    if !text {
        return Ok(json_value(text_of(&doc.bytes, at)?));
    }
    Ok(match value_of(&doc.bytes, at)? {
        Value::Json(text) => Value::Str(text),
        value => value,
    })
}

fn edit<'a>(cache: &mut Cache<'a>, args: &[Value<'a>], edit: Edit, name: &str) -> Res<Value<'a>> {
    if args.is_empty() {
        return Ok(Value::Null);
    }
    if args.len() % 2 == 0 {
        return fail(format!("json_{name}() needs an odd number of arguments"));
    }
    let mut bytes = match cache.doc(&args[0])? {
        Some(doc) => doc.bytes.clone(),
        None => return Ok(Value::Null),
    };
    let mut at = 1;
    while at + 1 < args.len() {
        check_time(cache.deadline)?;
        let path = path_text(&args[at]);
        let value = &args[at + 1];
        at += 2;
        let path = match path {
            Some(path) => path,
            None => continue,
        };
        let steps = match path.strip_prefix('$') {
            Some(steps) => steps,
            None => return bad_path(path.as_str(), Fail::Path),
        };
        let new = new_node(value)?;
        if steps.is_empty() {
            if matches!(edit, Edit::Replace | Edit::Set) {
                bytes = new;
            }
            continue;
        }
        let mut walk = Walk {
            z: &mut bytes,
            edit,
            new: &new,
            label: 0,
        };
        match walk.step(0, steps.as_bytes(), 0, 0, 0) {
            Ok(_) | Err(Fail::NotFound) => {}
            Err(why) => return bad_path(path.as_str(), why),
        }
    }
    Ok(json_value(text_of(&bytes, 0)?))
}

/// `json()` и `json_remove()`.
fn remove<'a>(cache: &mut Cache<'a>, args: &[Value<'a>]) -> Res<Value<'a>> {
    let doc = match args.first() {
        Some(value) => cache.doc(value)?,
        None => None,
    };
    let doc = match doc {
        Some(doc) => doc,
        None => return Ok(Value::Null),
    };
    let mut bytes = doc.bytes.clone();
    for arg in &args[1..] {
        check_time(cache.deadline)?;
        let path = match path_text(arg) {
            Some(path) => path,
            None => return Ok(Value::Null),
        };
        let steps = match path.strip_prefix('$') {
            Some("") => return Ok(Value::Null),
            Some(steps) => steps,
            None => return bad_path(path.as_str(), Fail::Path),
        };
        let mut walk = Walk {
            z: &mut bytes,
            edit: Edit::Remove,
            new: &[],
            label: 0,
        };
        match walk.step(0, steps.as_bytes(), 0, 0, 0) {
            Ok(_) | Err(Fail::NotFound) => {}
            Err(why) => return bad_path(path.as_str(), why),
        }
    }
    Ok(json_value(text_of(&bytes, 0)?))
}

/// `json_type()` и `json_array_length()`.
fn inspect<'a>(cache: &mut Cache<'a>, args: &[Value<'a>], length: bool) -> Res<Value<'a>> {
    let doc = match cache.doc(&args[0])? {
        Some(doc) => doc,
        None => return Ok(Value::Null),
    };
    let mut at = 0;
    if let Some(arg) = args.get(1) {
        let path = match path_text(arg) {
            Some(path) => path,
            None => return Ok(Value::Null),
        };
        let steps = match path.strip_prefix('$') {
            Some(steps) => steps,
            None => return bad_path(path.as_str(), Fail::Path),
        };
        at = match find(&doc, steps, path.as_str())? {
            Some((at, _)) => at,
            None => return Ok(Value::Null),
        };
    }
    let kind = json::kind(&doc.bytes, at);
    if !length {
        return Ok(Value::Text(json::type_name(kind)));
    }
    let count = if kind == json::ARRAY {
        json::array_length(&doc.bytes, at)
    } else {
        0
    };
    Ok(Value::Int(count as i64))
}

fn valid<'a>(args: &[Value<'a>]) -> Res<Value<'a>> {
    let flags = args.get(1).map_or(1, |flags| flags.as_int());
    if !(1..=15).contains(&flags) {
        return run("FLAGS parameter to json_valid() must be between 1 and 15");
    }
    if args[0].is_null() {
        return Ok(Value::Null);
    }
    check_blob(&args[0])?;
    let ok = match json::parse(args[0].to_owned_text().as_str()) {
        Ok(doc) => flags & 2 != 0 || (flags & 1 != 0 && !doc.loose),
        Err(_) => false,
    };
    Ok(Value::Int(ok as i64))
}

fn error_position<'a>(value: &Value) -> Res<Value<'a>> {
    if value.is_null() {
        return Ok(Value::Null);
    }
    check_blob(value)?;
    let text = value.to_owned_text();
    Ok(Value::Int(match json::parse(text.as_str()) {
        Ok(_) => 0,
        Err(at) => text.bytes().take(at).filter(|b| b & 0xc0 != 0x80).count() as i64 + 1,
    }))
}

pub fn call<'a>(cache: &mut Cache<'a>, func: Func, args: &[Value<'a>]) -> Res<Value<'a>> {
    match func {
        Func::JsonExtract => extract(cache, args),
        Func::JsonArrow => arrow(cache, args, false),
        Func::JsonArrowText => arrow(cache, args, true),
        Func::JsonRemove => remove(cache, args),
        Func::JsonReplace => edit(cache, args, Edit::Replace, "replace"),
        Func::JsonInsert => edit(cache, args, Edit::Insert, "insert"),
        Func::JsonSet => edit(cache, args, Edit::Set, "set"),
        Func::JsonArrayInsert => edit(cache, args, Edit::ArrayInsert, "array_insert"),
        Func::JsonType => inspect(cache, args, false),
        Func::JsonArrayLength => inspect(cache, args, true),
        Func::JsonValid => valid(args),
        Func::JsonErrorPosition => error_position(&args[0]),
        Func::JsonQuote => {
            let mut out = Vec::new();
            push_value(&mut out, &args[0])?;
            Ok(finish(out))
        }
        Func::JsonArray => {
            let mut out = vec![b'['];
            for arg in args {
                if out.len() > 1 {
                    out.push(b',');
                }
                push_value(&mut out, arg)?;
            }
            out.push(b']');
            Ok(finish(out))
        }
        Func::JsonObject => {
            if args.len() % 2 == 1 {
                return run("json_object() requires an even number of arguments");
            }
            let mut out = vec![b'{'];
            for pair in args.chunks(2) {
                let label = match pair[0].text() {
                    Some(label) => label,
                    None => return run("json_object() labels must be TEXT"),
                };
                if out.len() > 1 {
                    out.push(b',');
                }
                json::push_quoted(&mut out, label.as_bytes());
                out.push(b':');
                push_value(&mut out, &pair[1])?;
            }
            out.push(b'}');
            Ok(finish(out))
        }
        Func::JsonPatch => {
            // Без цели SQLite заплату не разбирает, и ошибки в ней не видно.
            let target = match cache.doc(&args[0])? {
                Some(target) => target,
                None => return Ok(Value::Null),
            };
            let patch = match cache.doc(&args[1])? {
                Some(patch) => patch,
                None => return Ok(Value::Null),
            };
            let mut bytes = target.bytes.clone();
            if !json::merge(&mut bytes, 0, &patch.bytes, 0, 0, cache.deadline)? {
                return run("JSON nested too deep");
            }
            Ok(json_value(text_of(&bytes, 0)?))
        }
        Func::JsonPretty => {
            let doc = match cache.doc(&args[0])? {
                Some(doc) => doc,
                None => return Ok(Value::Null),
            };
            let indent = args
                .get(1)
                .and_then(path_text)
                .unwrap_or_else(|| "    ".to_string());
            Ok(text_value(
                json::to_pretty(&doc.bytes, indent.as_str()).or_else(fail)?,
            ))
        }
        _ => run("внутренняя ошибка: это не функция JSON"),
    }
}

// ── json_each, json_tree ─────────────────────────────────────────────────

/// Открытый контейнер.
struct Parent {
    head: usize,
    value: usize,
    end: usize,
    key: i64,
    path: usize,
}

struct Cursor<'d> {
    z: &'d [u8],
    at: usize,
    end: usize,
    /// Вид контейнера вокруг текущего места; 0 — корень.
    kind: u8,
    parents: Vec<Parent>,
    path: Vec<u8>,
    root: usize,
    tree: bool,
    first: bool,
}

/// Нужны ли ключу кавычки в пути.
fn needs_quotes(key: &[u8]) -> bool {
    !key.first().is_some_and(|b| b.is_ascii_alphabetic())
        || !key.iter().all(|b| b.is_ascii_alphanumeric())
}

fn own_text<'a>(bytes: &[u8]) -> Value<'a> {
    text_value(String::from_utf8_lossy(bytes).to_string())
}

impl<'d> Cursor<'d> {
    fn value_at(&self) -> usize {
        if self.kind == json::OBJECT {
            json::bounds(self.z, self.at).1
        } else {
            self.at
        }
    }

    fn push_name(&mut self) {
        if self.kind == json::ARRAY {
            let key = self.parents.last().map_or(0, |parent| parent.key);
            self.path.extend_from_slice(format!("[{key}]").as_bytes());
            return;
        }
        let (from, to) = json::bounds(self.z, self.at);
        let key = self.z.get(from..to).unwrap_or(&[]);
        self.path.push(b'.');
        let quotes = needs_quotes(key);
        if quotes {
            self.path.push(b'"');
        }
        self.path.extend_from_slice(key);
        if quotes {
            self.path.push(b'"');
        }
    }

    fn next(&mut self) {
        let value = self.value_at();
        let (from, to) = json::bounds(self.z, value);
        if !self.tree {
            self.at = to;
        } else {
            let mut changed = false;
            if json::kind(self.z, value) >= json::ARRAY {
                changed = true;
                let path = self.path.len();
                if self.kind != 0 && !self.parents.is_empty() {
                    self.push_name();
                }
                self.parents.push(Parent {
                    head: self.at,
                    value,
                    end: to,
                    key: -1,
                    path,
                });
                self.at = from;
            } else {
                self.at = to;
            }
            while self
                .parents
                .last()
                .is_some_and(|parent| self.at >= parent.end)
            {
                if let Some(parent) = self.parents.pop() {
                    self.path.truncate(parent.path);
                }
                changed = true;
            }
            if changed {
                self.kind = self
                    .parents
                    .last()
                    .map_or(0, |p| json::kind(self.z, p.value));
            }
        }
        if self.kind == json::ARRAY {
            if let Some(parent) = self.parents.last_mut() {
                parent.key += 1;
            }
        }
        self.first = false;
    }

    /// Длина пути к родителю: в первой строке `json_tree` он вырезается из корня.
    fn path_length(&self) -> usize {
        let mut length = self.path.len();
        if !self.first || !self.tree {
            return length;
        }
        while length > 1 {
            length -= 1;
            if !matches!(self.path[length], b'[' | b'.') {
                continue;
            }
            let mut bytes = self.z.to_vec();
            let mut walk = Walk {
                z: &mut bytes,
                edit: Edit::Find,
                new: &[],
                label: 0,
            };
            if let Ok(at) = walk.step(0, &self.path[1..length], 0, 0, 0) {
                if json::bounds(self.z, at).0 == self.at {
                    break;
                }
            }
        }
        length
    }

    fn key<'a>(&self) -> Res<Value<'a>> {
        if let Some(parent) = self.parents.last() {
            if self.kind == json::OBJECT {
                return value_of(self.z, self.at);
            }
            return Ok(Value::Int(parent.key));
        }
        let name = &self.path[self.path_length()..self.root];
        if self.root == 1 || name.is_empty() {
            return Ok(Value::Null);
        }
        if name[0] == b'[' {
            return Ok(Value::Int(parse_int(&name[1..]).0));
        }
        if name.len() > 2 && name[1] == b'"' {
            return Ok(own_text(&name[2..name.len() - 1]));
        }
        Ok(own_text(&name[1..]))
    }

    fn row<'a>(&mut self, text: &Value<'a>) -> Res<Vec<Value<'a>>> {
        let at = self.value_at();
        let kind = json::kind(self.z, at);
        let value = value_of(self.z, at)?;
        let atom = if kind < json::ARRAY {
            value.clone()
        } else {
            Value::Null
        };
        let parent = match self.parents.last() {
            Some(parent) if self.tree => Value::Int(parent.head as i64),
            _ => Value::Null,
        };
        let key = self.key()?;
        let path = own_text(&self.path[..self.path_length()]);
        let base = self.path.len();
        if !self.parents.is_empty() {
            self.push_name();
        }
        let full = own_text(&self.path);
        self.path.truncate(base);
        let root = own_text(&self.path[..self.root]);
        let id = Value::Int(self.at as i64);
        let kind = Value::Text(json::type_name(kind));
        Ok(vec![
            key,
            value,
            kind,
            atom,
            id,
            parent,
            full,
            path,
            text.clone(),
            root,
        ])
    }
}

/// Строки `json_each` или `json_tree` и их размер, не больше `room`; за восемью
/// столбцами идут оба аргумента.
pub fn each<'a>(args: &[Value<'a>], tree: bool, room: usize) -> Res<(Vec<Vals<'a>>, usize)> {
    let text = match args.first() {
        Some(text) if !text.is_null() => text,
        _ => return Ok((Vec::new(), 0)),
    };
    check_blob(text)?;
    let text = match text.to_text() {
        Value::Json(text) => Value::Str(text),
        text => text,
    };
    let doc = match json::parse(text.text().unwrap_or("")) {
        Ok(doc) => Rc::new(doc),
        Err(_) => return run(MALFORMED),
    };
    let path = match args.get(1) {
        None => "$".to_string(),
        Some(path) => match path_text(path) {
            Some(path) => path,
            None => return Ok((Vec::new(), 0)),
        },
    };
    let steps = match path.strip_prefix('$') {
        Some(steps) => steps,
        None => return bad_path(path.as_str(), Fail::Path),
    };
    let (value, label) = match find(&doc, steps, path.as_str()) {
        Ok(Some(found)) => found,
        Ok(None) => return Ok((Vec::new(), 0)),
        Err(_) => return bad_path(path.as_str(), Fail::Path),
    };
    let (from, end) = json::bounds(&doc.bytes, value);
    let mut cursor = Cursor {
        z: &doc.bytes,
        at: if label > 0 { label } else { value },
        end,
        kind: match steps {
            "" => 0,
            _ if label > 0 => json::OBJECT,
            _ => json::ARRAY,
        },
        parents: Vec::new(),
        path: path.as_bytes().to_vec(),
        root: path.len(),
        tree,
        first: true,
    };
    let kind = json::kind(&doc.bytes, value);
    if kind >= json::ARRAY && !tree {
        cursor.at = from;
        cursor.kind = kind;
        cursor.parents.push(Parent {
            head: from,
            value,
            end,
            key: 0,
            path: 0,
        });
    }
    let mut out = Vec::new();
    let mut size = 0;
    while cursor.at < cursor.end {
        let row = cursor.row(&text)?;
        // Аргументы у всех строк общие.
        size += weight(&row[..8]) + 48;
        if size > room {
            return no_memory();
        }
        out.push(Rc::new(row));
        cursor.next();
    }
    Ok((out, size))
}
