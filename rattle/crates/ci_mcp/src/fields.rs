//! Правка объектов JSON.

use ci_json::Json;

pub fn field(name: &str, value: Json) -> (String, Json) {
    (name.to_string(), value)
}

pub fn get_mut<'a>(object: &'a mut Json, name: &str) -> Option<&'a mut Json> {
    if let Json::Object(fields) = object {
        let mut i = 0;
        while i < fields.len() {
            if fields[i].0 == name {
                return Some(&mut fields[i].1);
            }
            i += 1;
        }
    }
    None
}

/// Заменяет поле или дописывает его. Не у объекта ничего не делает.
pub fn set(object: &mut Json, name: &str, value: Json) {
    if let Json::Object(fields) = object {
        set_field(fields, name, value);
    }
}

/// То же для ещё не собранного объекта.
pub fn set_field(fields: &mut Vec<(String, Json)>, name: &str, value: Json) {
    for known in fields.iter_mut() {
        if known.0 == name {
            known.1 = value;
            return;
        }
    }
    fields.push((name.to_string(), value));
}

pub fn remove(object: &mut Json, name: &str) {
    if let Json::Object(fields) = object {
        let mut i = 0;
        while i < fields.len() {
            if fields[i].0 == name {
                fields.remove(i);
                return;
            }
            i += 1;
        }
    }
}

/// Убирает строку `text` из массива строк.
pub fn remove_text(array: &mut Json, text: &str) {
    if let Json::Array(items) = array {
        let mut i = 0;
        while i < items.len() {
            if items[i].as_str() == Some(text) {
                items.remove(i);
            } else {
                i += 1;
            }
        }
    }
}

pub fn has_text(array: Option<&Json>, text: &str) -> bool {
    if let Some(Json::Array(items)) = array {
        for item in items {
            if item.as_str() == Some(text) {
                return true;
            }
        }
    }
    false
}

pub fn texts(items: &[String]) -> Json {
    let mut values = Vec::new();
    for item in items {
        values.push(Json::text(item.as_str()));
    }
    Json::Array(values)
}
