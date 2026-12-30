//! Сборка ответов из `Json`.

use ci_json::Json;

/// Объект с полями в заданном порядке; перед печатью ключи сортирует `ordered`.
pub fn object(fields: Vec<(&str, Json)>) -> Json {
    let mut out = Vec::new();
    for (key, value) in fields {
        out.push((key.to_string(), value));
    }
    Json::Object(out)
}

pub fn count(value: usize) -> Json {
    match i64::try_from(value) {
        Ok(value) => Json::Int(value),
        Err(_) => Json::Int(i64::MAX),
    }
}

/// Строка или `null`.
pub fn maybe(value: &Option<String>) -> Json {
    match value {
        Some(text) => Json::text(text.as_str()),
        None => Json::Null,
    }
}

pub fn texts(values: &[String]) -> Json {
    let mut out = Vec::new();
    for value in values {
        out.push(Json::text(value.as_str()));
    }
    Json::Array(out)
}

/// Ставит поле объекта: заменяет одноимённое или дописывает.
pub fn set(target: &mut Vec<(String, Json)>, key: &str, value: Json) {
    let mut at = 0;
    while at < target.len() {
        if target[at].0 == key {
            target[at].1 = value;
            return;
        }
        at += 1;
    }
    target.push((key.to_string(), value));
}

/// Поле объекта для правки.
pub fn get_mut<'a>(target: &'a mut Json, key: &str) -> Option<&'a mut Json> {
    if let Json::Object(fields) = target {
        for field in fields.iter_mut() {
            if field.0 == key {
                return Some(&mut field.1);
            }
        }
    }
    None
}

/// Вынимает поле объекта.
pub fn take(target: &mut Vec<(String, Json)>, key: &str) -> Option<Json> {
    let mut at = 0;
    while at < target.len() {
        if target[at].0 == key {
            return Some(target.remove(at).1);
        }
        at += 1;
    }
    None
}

/// Дописывает в объект поля другого объекта.
pub fn merge(target: &mut Vec<(String, Json)>, extra: Vec<(String, Json)>) {
    for (key, value) in extra {
        set(target, key.as_str(), value);
    }
}

/// `{"error": …}` из готового текста.
pub fn error(text: &str) -> Json {
    object(vec![("error", Json::text(text))])
}

/// Ошибка инструмента с названием места.
pub fn failed(prefix: &str, message: &str) -> Json {
    error(format!("{prefix}: {message}").as_str())
}

/// `{"result": …}` с дополнительными полями рядом.
pub fn wrap(result: Json, extra: Vec<(String, Json)>) -> Json {
    let mut out = vec![("result".to_string(), result)];
    merge(&mut out, extra);
    Json::Object(out)
}

/// Текст с ключами по возрастанию байтов, как у `serde_json::Value`.
pub fn ordered(mut value: Json) -> String {
    value.sort_keys();
    value.to_text()
}
