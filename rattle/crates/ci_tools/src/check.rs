//! Проверка аргументов вызова до выполнения инструмента. Неверное значение не должно
//! превращаться в «ничего не нашлось»: ответом будет отказ, который называет параметр.

use crate::json::take;
use crate::paths::PathMatcher;
use ci_json::Json;

/// Столько знаков значения называет отказ.
const SHOWN: usize = 60;
/// Направления `get_call_tree`.
const DIRECTIONS: [&str; 4] = ["callees", "down", "callers", "up"];

fn shown(value: &Json) -> String {
    let text = value.to_text();
    let mut out = String::new();
    for (count, letter) in text.chars().enumerate() {
        if count == SHOWN {
            out.push('…');
            break;
        }
        out.push(letter);
    }
    out
}

/// Чего ждёт схема вместо этого значения; `None` — тип подходит. Решает доказанная
/// `ci_proved::judge` через `args::verdict`: значение другого вида не принимается.
fn wrong_type(kind: &str, value: &Json) -> Option<&'static str> {
    let (code, expected) = match kind {
        "string" => (1, "строка"),
        "integer" => (3, "целое число"),
        "boolean" => (4, "true или false"),
        "array" => (6, "список"),
        _ => return None,
    };
    match crate::args::verdict(code, Some(value)) {
        0 | 1 => None,
        _ => Some(expected),
    }
}

/// Есть ли значение в перечне схемы. Строку ищет доказанная `ci_proved::listed`.
fn is_listed(allowed: &[Json], value: &Json) -> bool {
    let mut texts = Vec::with_capacity(allowed.len());
    for item in allowed {
        match item {
            Json::String(text) => texts.push(text.as_str()),
            _ => return allowed.contains(value),
        }
    }
    match value {
        Json::String(text) => ci_proved::listed(text.as_str(), texts.as_slice()).is_some(),
        _ => false,
    }
}

/// Значения из перечня схемы, если это строки.
fn listed(allowed: &[Json]) -> String {
    let mut out = Vec::new();
    for value in allowed {
        if let Json::String(text) = value {
            out.push(text.as_str());
        }
    }
    out.join(", ")
}

/// Проверяет само значение: тип, перечень, нижнюю границу.
fn check_one(name: &str, spec: &Json, value: &Json) -> Result<(), String> {
    if let Some(Json::String(kind)) = spec.get("type")
        && let Some(expected) = wrong_type(kind.as_str(), value)
    {
        return Err(format!(
            "параметр '{name}': ожидается {expected}, передано {}",
            shown(value)
        ));
    }
    if let Some(Json::Array(allowed)) = spec.get("enum")
        && !is_listed(allowed, value)
    {
        return Err(format!(
            "параметр '{name}': неизвестное значение {}. Допустимые значения: {}",
            shown(value),
            listed(allowed)
        ));
    }
    if let (Some(Json::Int(least)), Json::Int(number)) = (spec.get("minimum"), value)
        && number < least
    {
        return Err(format!("{name} должен быть от {least}, передано {number}"));
    }
    Ok(())
}

/// Параметры по возрастанию имени: из нескольких неверных отказ называет первый.
fn by_name(fields: &[(String, Json)]) -> Vec<&(String, Json)> {
    let mut sorted: Vec<&(String, Json)> = fields.iter().collect();
    sorted.sort_by(|a: &&(String, Json), b: &&(String, Json)| a.0.cmp(&b.0));
    sorted
}

/// Сверяет аргументы инструмента языка с его схемой: тип, перечень значений, нижнюю границу
/// числа. `null` — параметр не передан, лишние ключи называет сервер, число выше предела
/// инструмент приводит к пределу.
pub fn schema(schema: &Json, args: &Json) -> Result<(), String> {
    let (Some(properties), Json::Object(fields)) = (schema.get("properties"), args) else {
        return Ok(());
    };
    for (name, value) in by_name(fields) {
        let spec = match properties.get(name) {
            Some(spec) if !value.is_null() => spec,
            _ => continue,
        };
        check_one(name, spec, value)?;
        if let (Json::Array(items), Some(spec)) = (value, spec.get("items")) {
            for item in items {
                check_one(name, spec, item)?;
            }
        }
    }
    Ok(())
}

/// Отрицательных значений нет ни у одного параметра: это пределы, глубины, смещения и номера.
/// Ключи `unknown` инструменту не известны, о них говорит сервер.
pub fn negative(args: &Json, unknown: &[String]) -> Result<(), String> {
    let Json::Object(fields) = args else {
        return Ok(());
    };
    for (name, value) in by_name(fields) {
        let number = match value {
            Json::Int(number) if *number < 0 && !unknown.contains(name) => *number,
            _ => continue,
        };
        let tail = match name.as_str() {
            "limit" | "max_response_bytes" => {
                " Нужен ответ побольше — передайте большое число, например 1000000: \
                 сервер применит свой потолок. Остаток забирается страницами, готовый \
                 вызов следующей — в page.next_call"
            }
            _ => "",
        };
        return Err(format!(
            "параметр '{name}' не может быть отрицательным, передано {number}. \
             Укажите число от 0 или не передавайте параметр: действует значение по \
             умолчанию.{tail}"
        ));
    }
    Ok(())
}

/// Приводит аргументы к виду, в котором их сравнивает индекс: язык — в нижнем регистре.
pub fn normalize(args: &mut Json) {
    if let Json::Object(fields) = args {
        for (name, value) in fields.iter_mut() {
            if name == "language"
                && let Json::String(language) = value
            {
                *language = language.trim().to_lowercase();
            }
        }
    }
}

fn text_of<'a>(args: &'a Json, name: &str) -> Option<&'a str> {
    match args.get(name) {
        Some(Json::String(text)) => Some(text.as_str()),
        _ => None,
    }
}

/// Проверки общих инструментов: `limit` от 1, маски путей разбираются, направление дерева
/// вызовов — из известных.
pub fn core(tool: &str, args: &Json) -> Result<(), String> {
    // У инструментов git своя проверка числа с тем же смыслом.
    if !tool.starts_with("git_") && args.get("limit") == Some(&Json::Int(0)) {
        return Err("limit должен быть от 1, передано 0".to_string());
    }
    for key in ["path_glob", "glob", "callee_path_glob", "pattern"] {
        // В остальных инструментах `pattern` — не маска.
        if key == "pattern" && tool != "list_files" {
            continue;
        }
        if let Some(mask) = text_of(args, key)
            && let Err(message) = PathMatcher::new(mask)
        {
            return Err(format!("{key}: {message}"));
        }
    }
    if tool == "get_call_tree"
        && let Some(value) = text_of(args, "direction")
        && !value.is_empty()
        && ci_proved::listed(value, &DIRECTIONS).is_none()
    {
        return Err(format!(
            "параметр 'direction': неизвестное значение \"{value}\". Допустимые значения: {}",
            DIRECTIONS.join(", ")
        ));
    }
    Ok(())
}

/// Ключи, которые именем объекта не считаются, даже если инструмент их не знает.
const MODIFIERS: [&str; 12] = [
    "depth",
    "limit",
    "direction",
    "sections",
    "language",
    "max_depth",
    "name_like",
    "meta_type",
    "names_only",
    "max_response_bytes",
    "path_glob",
    "repos",
];

fn is_blank(value: &Json) -> bool {
    match value {
        Json::Null => true,
        Json::String(text) => text.trim().is_empty(),
        _ => false,
    }
}

/// Переносит имя объекта в объявленный параметр `key`, если его назвали иначе (`name`,
/// `document`): объект у такого инструмента один. Объявленный параметр главнее, а
/// собственные параметры инструмента именем объекта не считаются.
pub fn adopt_name(schema: &Json, key: &str, args: &mut Json) {
    match args.get(key) {
        Some(value) if !is_blank(value) => return,
        _ => {}
    }
    let Json::Object(fields) = args else {
        return;
    };
    let mut found: Option<String> = None;
    for (name, value) in fields.iter() {
        let is_own = match schema.get("properties") {
            Some(properties) => properties.get(name).is_some(),
            None => false,
        };
        let is_name = matches!(value, Json::String(_)) && !is_blank(value);
        if is_own || !is_name || MODIFIERS.contains(&name.as_str()) {
            continue;
        }
        // Оригинал перебирает ключи по возрастанию.
        let is_first = match &found {
            Some(first) => name.as_bytes() < first.as_bytes(),
            None => true,
        };
        if is_first {
            found = Some(name.clone());
        }
    }
    if let Some(name) = found {
        rename(fields, name.as_str(), key);
    }
}

/// Отдаёт значение ключа `from` ключу `to`.
pub fn rename(fields: &mut Vec<(String, Json)>, from: &str, to: &str) {
    if let Some(value) = take(fields, from) {
        take(fields, to);
        fields.push((to.to_string(), value));
    }
}
