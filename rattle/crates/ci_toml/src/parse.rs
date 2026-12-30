//! Значения, таблицы и документ целиком.
//!
//! Устройство повторяет `toml_edit` 0.22: тело таблицы копится отдельно и ставится
//! на место, когда начинается следующая. От этого зависит, где и как сообщается
//! о повторных ключах.

use crate::error::Fail;
use crate::number::{read_float, read_int, read_number};
use crate::print::push_key;
use crate::scan::{
    Key, LIMIT, peek, read_key, read_line_end, read_newline, read_string, skip_blank, skip_comment,
    skip_space, starts,
};
use crate::table::{Field, Item, Table, Value};

/// Общий предел глубины: каждый уровень вложенности может добавить длинный
/// точечный ключ, а значения потом обходятся рекурсивно.
const DEPTH: usize = 400;

// ---- Значения

/// `level` — сколько массивов и встроенных таблиц уже открыто, `depth` — глубина
/// вместе с точечными ключами.
fn read_value(text: &str, at: &mut usize, level: usize, depth: usize) -> Result<Item, Fail> {
    let bytes = text.as_bytes();
    let start = *at;
    if start >= bytes.len() {
        return Err(Fail::new(start));
    }
    let value = match bytes[start] {
        b'"' | b'\'' => Value::Text(read_string(text, at)?),
        b'[' | b'{' => {
            if level + 1 >= LIMIT || depth >= DEPTH {
                return Err(too_deep(start).last());
            }
            if bytes[start] == b'[' {
                Value::Array(read_array(text, at, level + 1, depth + 1)?)
            } else {
                Value::Inline(read_inline(text, at, level + 1, depth + 1)?)
            }
        }
        b'+' | b'-' | b'0'..=b'9' => read_number(text, at)?,
        b'_' => match read_int(bytes, at) {
            Ok(number) => Value::Int(number),
            Err(fail) => return Err(fail.expecting("leading digit")),
        },
        b'.' => match read_float(text, at) {
            Ok(number) => Value::Float(number),
            Err(fail) => return Err(fail.expecting("leading digit")),
        },
        _ => read_word(bytes, at)?,
    };
    Ok(Item {
        value,
        start,
        end: *at,
    })
}

fn too_deep(at: usize) -> Fail {
    Fail::because(at, "recursion limit exceeded".to_string())
}

/// Слова `true`, `false`, `inf`, `nan`; на другом слове ждут строку в кавычках.
fn read_word(bytes: &[u8], at: &mut usize) -> Result<Value, Fail> {
    if starts(bytes, *at, b"true") {
        *at += 4;
        return Ok(Value::Bool(true));
    }
    if starts(bytes, *at, b"false") {
        *at += 5;
        return Ok(Value::Bool(false));
    }
    if starts(bytes, *at, b"inf") {
        *at += 3;
        return Ok(Value::Float(f64::INFINITY));
    }
    if starts(bytes, *at, b"nan") {
        *at += 3;
        return Ok(Value::Float(f64::NAN));
    }
    let first = peek(bytes, *at);
    let mut fail = Fail::new(*at)
        .labeled("string")
        .expecting("`\"`")
        .expecting("`'`");
    if first == b't' || first == b'f' {
        fail = fail.last();
    }
    Err(fail)
}

fn read_array(text: &str, at: &mut usize, level: usize, depth: usize) -> Result<Vec<Item>, Fail> {
    let bytes = text.as_bytes();
    let mut items: Vec<Item> = Vec::new();
    *at += 1;
    loop {
        // Если за запятой нет значения, запятая — замыкающая.
        let mut next = *at;
        if !items.is_empty() {
            if peek(bytes, *at) != b',' {
                break;
            }
            next += 1;
        }
        match read_array_item(text, &mut next, level, depth) {
            Ok(item) => items.push(item),
            Err(fail) if fail.is_final => return Err(fail),
            Err(_) => break,
        }
        *at = next;
    }
    if !items.is_empty() && peek(bytes, *at) == b',' {
        *at += 1;
    }
    if let Err(fail) = skip_blank(bytes, at) {
        return Err(fail.last());
    }
    if peek(bytes, *at) != b']' {
        return Err(Fail::new(*at).labeled("array").expecting("`]`").last());
    }
    *at += 1;
    Ok(items)
}

fn read_array_item(text: &str, at: &mut usize, level: usize, depth: usize) -> Result<Item, Fail> {
    let bytes = text.as_bytes();
    skip_blank(bytes, at)?;
    let item = read_value(text, at, level, depth)?;
    skip_blank(bytes, at)?;
    Ok(item)
}

fn read_inline(text: &str, at: &mut usize, level: usize, depth: usize) -> Result<Table, Fail> {
    let bytes = text.as_bytes();
    let open = *at;
    let mut pairs: Vec<Pair> = Vec::new();
    *at += 1;
    let body = *at;
    loop {
        let mut next = *at;
        if !pairs.is_empty() {
            if peek(bytes, *at) != b',' {
                break;
            }
            next += 1;
        }
        match read_inline_pair(text, &mut next, level, depth) {
            Ok(pair) => pairs.push(pair),
            Err(fail) if fail.is_final => return Err(fail),
            Err(_) => break,
        }
        *at = next;
    }
    skip_space(bytes, at);
    let mut table = Table::new();
    for pair in pairs {
        if let Err(cause) = insert_inline(&mut table, pair) {
            return Err(Fail::because(body, cause).last());
        }
    }
    if peek(bytes, *at) != b'}' {
        return Err(Fail::new(*at)
            .labeled("inline table")
            .expecting("`}`")
            .last());
    }
    *at += 1;
    table.start = open;
    table.end = *at;
    table.body_end = *at - 1;
    Ok(table)
}

/// `a.b.c = значение`: путь `a.b`, ключ `c`.
struct Pair {
    path: Vec<Key>,
    key: Key,
    item: Item,
}

fn read_inline_pair(text: &str, at: &mut usize, level: usize, depth: usize) -> Result<Pair, Fail> {
    let pair = read_pair_body(text, at, level, depth)?;
    skip_space(text.as_bytes(), at);
    Ok(pair)
}

/// Ключ, `=` и значение. Отказ после ключа окончательный.
fn read_pair_body(text: &str, at: &mut usize, level: usize, depth: usize) -> Result<Pair, Fail> {
    let bytes = text.as_bytes();
    let begin = *at;
    let mut path = read_key(text, at)?;
    if peek(bytes, *at) != b'=' {
        return Err(Fail::new(*at).expecting("`.`").expecting("`=`").last());
    }
    *at += 1;
    skip_space(bytes, at);
    let item = match read_value(text, at, level, depth + path.len()) {
        Ok(item) => item,
        Err(fail) => return Err(fail.last()),
    };
    match path.pop() {
        Some(key) => Ok(Pair { path, key, item }),
        None => Err(Fail::new(begin)),
    }
}

// ---- Таблицы

fn duplicate(key: &str) -> String {
    format!("duplicate key `{}`", key)
}

fn duplicate_in(key: &str, table: &[Key]) -> String {
    if table.is_empty() {
        return format!("duplicate key `{}` in document root", key);
    }
    format!(
        "duplicate key `{}` in table `{}`",
        key,
        join(table, table.len())
    )
}

/// То же для заголовка таблицы: ключ пишется в кавычках, если без них нельзя.
fn duplicate_table(path: &[Key]) -> String {
    let last = path.len().saturating_sub(1);
    let mut name = String::new();
    push_key(&mut name, path[last].name.as_str());
    duplicate_in(name.as_str(), &path[..last])
}

/// Первые `count` ключей пути через точку.
fn join(path: &[Key], count: usize) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < count && i < path.len() {
        if i > 0 {
            out.push('.');
        }
        out.push_str(path[i].name.as_str());
        i += 1;
    }
    out
}

fn not_a_table(path: &[Key], place: usize, actual: &str) -> String {
    let name = join(path, place + 1);
    format!(
        "dotted key `{}` attempted to extend non-table type ({})",
        name, actual
    )
}

fn field(key: &Key, value: Value) -> Field {
    Field {
        key: key.name.clone(),
        start: key.start,
        end: key.end,
        item: Item {
            value,
            start: key.start,
            end: key.end,
        },
    }
}

/// Номер поля `key`; если его нет, добавляется попутная таблица.
fn place_of(table: &mut Table, key: &Key, is_inline: bool, is_dotted: bool) -> usize {
    match table.position(key.name.as_str()) {
        Some(place) => place,
        None => {
            let child = Table::implicit(is_dotted);
            let value = if is_inline {
                Value::Inline(child)
            } else {
                Value::Table(child)
            };
            table.push(field(key, value))
        }
    }
}

/// Спускается по `path[..count]`, создавая недостающие таблицы.
fn descend<'a>(
    root: &'a mut Table,
    path: &[Key],
    count: usize,
    is_dotted: bool,
) -> Result<&'a mut Table, String> {
    let mut table = root;
    let mut i = 0;
    while i < count && i < path.len() {
        let place = place_of(table, &path[i], false, is_dotted);
        table = match &mut table.fields[place].item.value {
            Value::Table(child) => {
                // Точечный ключ не дополняет таблицу, у которой был свой заголовок.
                if is_dotted && !child.is_implicit {
                    return Err(duplicate(path[i].name.as_str()));
                }
                child
            }
            Value::Tables(list) => match list.last_mut() {
                Some(child) => child,
                None => return Err(duplicate_in(path[i].name.as_str(), &path[..i])),
            },
            other => return Err(not_a_table(path, i, other.type_name())),
        };
        i += 1;
    }
    Ok(table)
}

/// `descend` для встроенной таблицы: в ней все таблицы встроенные.
fn descend_inline<'a>(root: &'a mut Table, path: &[Key]) -> Result<&'a mut Table, String> {
    let mut table = root;
    let mut i = 0;
    while i < path.len() {
        let place = place_of(table, &path[i], true, true);
        table = match &mut table.fields[place].item.value {
            Value::Inline(child) => {
                if !child.is_implicit {
                    return Err(duplicate(path[i].name.as_str()));
                }
                child
            }
            other => return Err(not_a_table(path, i, other.type_name())),
        };
        i += 1;
    }
    Ok(table)
}

fn insert_inline(root: &mut Table, pair: Pair) -> Result<(), String> {
    let is_plain = pair.path.is_empty();
    let table = descend_inline(root, pair.path.as_slice())?;
    if table.is_dotted == is_plain || table.position(pair.key.name.as_str()).is_some() {
        return Err(duplicate(pair.key.name.as_str()));
    }
    table.push(new_field(pair.key, pair.item));
    Ok(())
}

fn new_field(key: Key, item: Item) -> Field {
    Field {
        key: key.name,
        start: key.start,
        end: key.end,
        item,
    }
}

// ---- Документ

struct State {
    root: Table,
    /// Таблица, тело которой сейчас читается; в `root` на её месте стоит пустая.
    current: Table,
    /// Путь этой таблицы; пуст у корня.
    path: Vec<Key>,
    is_array: bool,
}

pub(crate) fn document(text: &str) -> Result<Table, Fail> {
    let bytes = text.as_bytes();
    let mut at = 0;
    if starts(bytes, 0, b"\xEF\xBB\xBF") {
        at = 3;
    }
    let mut state = State {
        root: Table::new(),
        current: Table::new(),
        path: Vec::new(),
        is_array: false,
    };
    state.current.body_end = at;
    skip_space(bytes, &mut at);
    while at < bytes.len() {
        let next = bytes[at];
        if next == b'#' {
            skip_comment(bytes, &mut at);
            if at < bytes.len() && read_newline(bytes, &mut at).is_err() {
                return Err(Fail::new(at));
            }
        } else if next == b'[' {
            if let Err(fail) = read_header(text, &mut at, &mut state) {
                return Err(fail.labeled("table header"));
            }
        } else if next == b'\n' || next == b'\r' {
            if read_newline(bytes, &mut at).is_err() {
                return Err(Fail::new(at));
            }
        } else {
            read_line(text, &mut at, &mut state)?;
        }
        skip_space(bytes, &mut at);
    }
    finish_table(&mut state).map_err(|cause: String| Fail::because(at, cause))?;
    Ok(state.root)
}

/// Строка `ключ = значение`.
fn read_line(text: &str, at: &mut usize, state: &mut State) -> Result<(), Fail> {
    let start = *at;
    let depth = state.path.len();
    let pair = read_pair_body(text, at, 0, depth)?;
    read_line_end(text.as_bytes(), at)?;
    let end = pair.item.end;
    if let Err(cause) = insert_line(state, pair) {
        return Err(Fail::because(start, cause));
    }
    state.current.end = end;
    state.current.body_end = *at;
    Ok(())
}

fn insert_line(state: &mut State, pair: Pair) -> Result<(), String> {
    let count = pair.path.len();
    let table = descend(&mut state.current, pair.path.as_slice(), count, true)?;
    if table.is_dotted == pair.path.is_empty() {
        return Err(duplicate(pair.key.name.as_str()));
    }
    if table.position(pair.key.name.as_str()).is_some() {
        return Err(duplicate_in(pair.key.name.as_str(), state.path.as_slice()));
    }
    table.push(new_field(pair.key, pair.item));
    Ok(())
}

/// Заголовок `[a.b]` или `[[a.b]]` вместе с концом строки.
fn read_header(text: &str, at: &mut usize, state: &mut State) -> Result<(), Fail> {
    let bytes = text.as_bytes();
    let start = *at;
    if start + 1 >= bytes.len() {
        return Err(Fail::new(start));
    }
    let is_array = starts(bytes, start, b"[[");
    *at += if is_array { 2 } else { 1 };
    let path = read_key(text, at)?;
    if is_array {
        if !starts(bytes, *at, b"]]") {
            return Err(Fail::new(*at).expecting("`.`").expecting("`]]`"));
        }
        *at += 2;
    } else {
        if peek(bytes, *at) != b']' {
            return Err(Fail::new(*at).expecting("`.`").expecting("`]`"));
        }
        *at += 1;
    }
    let end = *at;
    read_line_end(bytes, at)?;
    if let Err(cause) = start_table(state, path, is_array) {
        return Err(Fail::because(start, cause));
    }
    state.current.start = start;
    state.current.end = end;
    state.current.body_end = *at;
    Ok(())
}

/// Ставит прочитанную таблицу на место и начинает новую.
fn start_table(state: &mut State, path: Vec<Key>, is_array: bool) -> Result<(), String> {
    finish_table(state)?;
    let last = path.len().saturating_sub(1);
    let parent = descend(&mut state.root, path.as_slice(), last, false)?;
    let key = &path[last];
    match parent.position(key.name.as_str()) {
        None => {
            // Место занимается сразу: порядок таблиц — порядок заголовков.
            let value = if is_array {
                Value::Tables(Vec::new())
            } else {
                Value::Table(Table::implicit(false))
            };
            parent.push(field(key, value));
        }
        Some(place) => match &mut parent.fields[place].item.value {
            Value::Tables(_) if is_array => {}
            Value::Table(table) if !is_array && table.is_implicit && !table.is_dotted => {
                // `[a]` после `[a.b]`: таблица уже есть, заголовок её дополняет.
                state.current = std::mem::replace(table, Table::implicit(false));
            }
            _ => return Err(duplicate_table(path.as_slice())),
        },
    }
    state.current.is_implicit = false;
    state.current.is_dotted = false;
    state.path = path;
    state.is_array = is_array;
    Ok(())
}

fn finish_table(state: &mut State) -> Result<(), String> {
    let table = std::mem::replace(&mut state.current, Table::new());
    let path = std::mem::replace(&mut state.path, Vec::new());
    if path.is_empty() {
        state.root = table;
        return Ok(());
    }
    let last = path.len() - 1;
    let parent = descend(&mut state.root, path.as_slice(), last, false)?;
    let name = path[last].name.as_str();
    let place = match parent.position(name) {
        Some(place) => place,
        None => return Err(duplicate_table(path.as_slice())),
    };
    let item = &mut parent.fields[place].item;
    match &mut item.value {
        Value::Tables(list) if state.is_array => {
            if list.is_empty() {
                item.start = table.start;
            }
            item.end = table.end;
            list.push(table);
        }
        Value::Table(slot) if !state.is_array => {
            item.start = table.start;
            item.end = table.end;
            *slot = table;
        }
        _ => return Err(duplicate_table(path.as_slice())),
    }
    Ok(())
}
