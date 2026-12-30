//! Выбор репозиториев пятью поисковыми инструментами: алиас, маска или список.

use crate::fields::{remove, set, texts};
use crate::schema::format_repo_list;
use ci_json::Json;
use ci_match::Glob;

const MAX_REPOS: usize = 8;
const MAX_MASK: usize = 256;

#[derive(Debug, Clone, PartialEq)]
pub enum Selection {
    /// Ни `repo`, ни `repos` не переданы.
    None,
    /// Точный алиас: инструмент отвечает прежней, одиночной формой.
    One(String),
    /// Маска или список, даже из одного алиаса: ответ набора.
    Many(Vec<String>),
}

fn refusal(message: &str, aliases: &[String]) -> String {
    format!("{message} Available: {}", format_repo_list(aliases))
}

fn is_known(aliases: &[String], alias: &str) -> bool {
    for known in aliases {
        if known.as_str() == alias {
            return true;
        }
    }
    false
}

pub fn select(arguments: &Json, aliases: &[String]) -> Result<Selection, String> {
    let repo = arguments.get("repo");
    let repos = arguments.get("repos");
    if repo.is_some() && repos.is_some() {
        let message = "'repo' и 'repos' одновременно — выберите один селектор.";
        return Err(refusal(message, aliases));
    }
    if let Some(value) = repos {
        return Ok(Selection::Many(from_list(value, aliases)?));
    }
    let value = match repo {
        Some(value) => value,
        None => return Ok(Selection::None),
    };
    let mask = match value.as_str() {
        Some(text) => text.trim(),
        None => {
            let message = "'repo' должен быть строковым алиасом либо маской алиасов.";
            return Err(refusal(message, aliases));
        }
    };
    if mask.is_empty() {
        return Err(refusal("'repo' пуст — передайте алиас или маску.", aliases));
    }
    if is_known(aliases, mask) {
        return Ok(Selection::One(mask.to_string()));
    }
    Ok(Selection::Many(from_mask(mask, aliases)?))
}

fn from_list(value: &Json, aliases: &[String]) -> Result<Vec<String>, String> {
    let not_texts = "'repos' должен быть массивом строковых алиасов.";
    let items = match value.as_array() {
        Some(items) => items,
        None => return Err(refusal(not_texts, aliases)),
    };
    if items.len() > MAX_REPOS {
        return Err(refusal("в repos больше восьми элементов.", aliases));
    }
    if items.is_empty() {
        return Err(refusal(
            "'repos' пуст — перечислите хотя бы один алиас.",
            aliases,
        ));
    }
    let mut selected: Vec<String> = Vec::new();
    for item in items {
        let alias = match item.as_str() {
            Some(text) => text.trim(),
            None => return Err(refusal(not_texts, aliases)),
        };
        if alias.is_empty() {
            return Err(refusal("'repos' содержит пустой элемент.", aliases));
        }
        if !is_known(aliases, alias) {
            return Err(refusal(
                format!("неизвестный алиас '{alias}'.").as_str(),
                aliases,
            ));
        }
        if !is_known(selected.as_slice(), alias) {
            selected.push(alias.to_string());
        }
    }
    Ok(selected)
}

fn from_mask(mask: &str, aliases: &[String]) -> Result<Vec<String>, String> {
    let mut has_space = false;
    let mut has_wildcard = false;
    let mut has_letter = false;
    for letter in mask.chars() {
        if letter.is_whitespace() {
            has_space = true;
        }
        if letter == '*' || letter == '?' {
            has_wildcard = true;
        } else {
            has_letter = true;
        }
    }
    if has_space || mask.contains('/') || mask.contains('\\') || mask.contains(':') {
        let message =
            format!("'{mask}' не является маской алиасов: путь или адрес селектором не бывает.");
        return Err(refusal(message.as_str(), aliases));
    }
    if !has_wildcard {
        return Err(refusal(
            format!("неизвестный алиас '{mask}'.").as_str(),
            aliases,
        ));
    }
    if !has_letter {
        return Err(refusal(
            "маска слишком широкая: добавьте часть алиаса.",
            aliases,
        ));
    }
    // Скобки в маске буквальны, но незакрытую оригинал отвергает заодно с globset.
    if mask.len() > MAX_MASK || Glob::new(mask).is_err() {
        return Err(refusal("неправильная маска алиасов.", aliases));
    }
    let mut selected: Vec<String> = Vec::new();
    for alias in aliases {
        if matches(mask, alias.as_str()) {
            selected.push(alias.clone());
        }
    }
    if selected.is_empty() {
        let message = format!("маска '{mask}' не покрывает ни одного репозитория.");
        return Err(refusal(message.as_str(), aliases));
    }
    if selected.len() > MAX_REPOS {
        let message =
            format!("маска '{mask}' покрывает больше {MAX_REPOS} репозиториев — сузьте её.");
        return Err(refusal(message.as_str(), aliases));
    }
    Ok(selected)
}

/// `*` — любая последовательность, `?` — один символ, остальное буквально.
fn matches(mask: &str, text: &str) -> bool {
    let mask: Vec<char> = mask.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let mut m = 0;
    let mut t = 0;
    // Место после последней `*` и начало текста, с которого она пробует снова.
    let mut retry: Option<(usize, usize)> = None;
    while t < text.len() {
        if m < mask.len() && mask[m] == '*' {
            m += 1;
            retry = Some((m, t));
        } else if m < mask.len() && (mask[m] == '?' || mask[m] == text[t]) {
            m += 1;
            t += 1;
        } else {
            match retry {
                Some((after, from)) => {
                    m = after;
                    t = from + 1;
                    retry = Some((after, t));
                }
                None => return false,
            }
        }
    }
    while m < mask.len() && mask[m] == '*' {
        m += 1;
    }
    m == mask.len()
}

/// Аргументы с уже раскрытым выбором: `ci_tools` видит либо `repo` с точным алиасом,
/// либо `repos` с точными алиасами.
pub fn apply(arguments: &mut Json, selection: Selection) {
    match selection {
        Selection::None => {}
        Selection::One(alias) => set(arguments, "repo", Json::String(alias)),
        Selection::Many(aliases) => {
            remove(arguments, "repo");
            set(arguments, "repos", texts(aliases.as_slice()));
        }
    }
}

/// Пределы ответа набора. Их оригинал проверяет до вызова инструмента.
pub fn check_limits(tool: &str, arguments: &Json) -> Result<(), String> {
    if let Some(value) = arguments.get("max_response_bytes") {
        if !is_within(value, None) {
            return Err("max_response_bytes должен быть положительным целым".to_string());
        }
    }
    let maximum = if tool == "get_object_structure" {
        50
    } else {
        500
    };
    if let Some(value) = arguments.get("limit") {
        if !is_within(value, Some(maximum)) {
            return Err(format!("limit: допустимо 1–{maximum}"));
        }
    }
    Ok(())
}

fn is_within(value: &Json, maximum: Option<i64>) -> bool {
    match (value.as_i64(), maximum) {
        (Some(value), Some(maximum)) => value > 0 && value <= maximum,
        (Some(value), None) => value > 0,
        (None, _) => false,
    }
}
