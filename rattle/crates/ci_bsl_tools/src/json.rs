//! Сборка ответов. Объекты держат ключи по возрастанию байтов: так их печатает
//! `serde_json` оригинала, и в том же порядке их обходят урезание и свёртка.

use ci_bsl_base::Name;
use ci_json::Json;

/// Глубже этого значения ответов не вкладываются.
pub const MAX_DEPTH: usize = 128;

pub fn text(value: &str) -> Json {
    Json::String(value.to_string())
}

pub fn name_or_null(value: &Option<Name>) -> Json {
    match value {
        Some(value) => text(value.as_str()),
        None => Json::Null,
    }
}

pub fn text_or_null(value: &Option<String>) -> Json {
    match value {
        Some(value) => Json::String(value.clone()),
        None => Json::Null,
    }
}

pub fn count(value: usize) -> Json {
    Json::Int(i64::try_from(value).unwrap_or(i64::MAX))
}

pub fn texts(values: &[String]) -> Json {
    let mut out = Vec::with_capacity(values.len());
    for value in values {
        out.push(Json::String(value.clone()));
    }
    Json::Array(out)
}

pub fn object(fields: Vec<(&str, Json)>) -> Json {
    let mut out = Json::Object(Vec::with_capacity(fields.len()));
    for (key, value) in fields {
        set(&mut out, key, value);
    }
    out
}

/// Место ключа в отсортированном объекте: `Ok` — он есть, `Err` — куда вставить.
fn place(fields: &[(String, Json)], key: &str) -> Result<usize, usize> {
    let mut low = 0;
    let mut high = fields.len();
    while low < high {
        let middle = low + (high - low) / 2;
        let found = fields[middle].0.as_str();
        if found == key {
            return Ok(middle);
        }
        if found.as_bytes() < key.as_bytes() {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    Err(low)
}

/// Записать поле. `Null` вместо объекта становится объектом, как `value["ключ"] = …`.
pub fn set(target: &mut Json, key: &str, value: Json) {
    if target.is_null() {
        *target = Json::Object(Vec::new());
    }
    if let Json::Object(fields) = target {
        match place(fields, key) {
            Ok(at) => fields[at].1 = value,
            Err(at) => fields.insert(at, (key.to_string(), value)),
        }
    }
}

/// Записать поле, если его ещё нет.
pub fn set_new(target: &mut Json, key: &str, value: Json) {
    if target.get(key).is_none() {
        set(target, key, value);
    }
}

pub fn remove(target: &mut Json, key: &str) -> Option<Json> {
    if let Json::Object(fields) = target {
        if let Ok(at) = place(fields, key) {
            return Some(fields.remove(at).1);
        }
    }
    None
}

pub fn get_mut<'a>(target: &'a mut Json, key: &str) -> Option<&'a mut Json> {
    if let Json::Object(fields) = target {
        if let Ok(at) = place(fields, key) {
            return Some(&mut fields[at].1);
        }
    }
    None
}

pub fn str_of<'a>(value: &'a Json, key: &str) -> Option<&'a str> {
    match value.get(key) {
        Some(found) => found.as_str(),
        None => None,
    }
}

pub fn bool_of(value: &Json, key: &str) -> Option<bool> {
    match value.get(key) {
        Some(found) => found.as_bool(),
        None => None,
    }
}

/// Неотрицательное целое, как `as_u64`.
pub fn usize_of(value: &Json, key: &str) -> Option<usize> {
    match value.get(key) {
        Some(found) => as_usize(found),
        None => None,
    }
}

pub fn as_usize(value: &Json) -> Option<usize> {
    match value.as_i64() {
        Some(number) => usize::try_from(number).ok(),
        None => None,
    }
}

pub fn array_of<'a>(value: &'a Json, key: &str) -> &'a [Json] {
    match value.get(key) {
        Some(Json::Array(items)) => items.as_slice(),
        _ => &[],
    }
}

/// Текст JSON из колонки: `None` — пусто или повреждено. Ключи отсортированы.
pub fn parse(source: &str) -> Option<Json> {
    match Json::parse(source) {
        Ok(mut value) => {
            value.sort_keys();
            Some(value)
        }
        Err(_) => None,
    }
}

/// Список строк из колонки JSON; повреждённый текст — пустой список.
pub fn parse_texts(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(Json::Array(items)) = parse(source) {
        for item in items {
            match item {
                Json::String(value) => out.push(value),
                _ => return Vec::new(),
            }
        }
    }
    out
}

fn text_len(value: &str) -> usize {
    let mut len = 2;
    for &byte in value.as_bytes() {
        len += match byte {
            b'"' | b'\\' | 0x08 | 0x0c | b'\n' | b'\r' | b'\t' => 2,
            0x00..=0x1f => 6,
            _ => 1,
        };
    }
    len
}

fn len_within(value: &Json, depth: usize) -> usize {
    match value {
        Json::Null => 4,
        Json::Bool(true) => 4,
        Json::Bool(false) => 5,
        Json::String(value) => text_len(value.as_str()),
        Json::Array(items) if depth > 0 => {
            let mut len = if items.is_empty() { 2 } else { items.len() + 1 };
            for item in items {
                len += len_within(item, depth - 1);
            }
            len
        }
        Json::Object(fields) if depth > 0 => {
            let mut len = if fields.is_empty() {
                2
            } else {
                fields.len() + 1
            };
            for field in fields {
                len += text_len(field.0.as_str()) + 1 + len_within(&field.1, depth - 1);
            }
            len
        }
        _ => value.to_text().len(),
    }
}

/// Длина печатного JSON в байтах.
pub fn printed_len(value: &Json) -> usize {
    len_within(value, MAX_DEPTH)
}
