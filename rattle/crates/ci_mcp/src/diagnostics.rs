//! Нераспознанные ключи и конфликт ключей поиска: сервер дописывает их в ответ,
//! чтобы молча отброшенный параметр не выглядел применённым.

use crate::fields::{field, set, texts};
use ci_json::Json;

const PREFIX: &str = "failed to deserialize parameters: ";
const PREVIEW: usize = 256;

#[derive(Debug, Clone, Default)]
pub struct Diagnostics {
    /// Нераспознанные ключи по возрастанию.
    pub unknown: Vec<String>,
    /// Ключи, которые инструмент принимает, по возрастанию.
    pub allowed: Vec<String>,
    pub conflict: Option<Json>,
    /// Подсказка о языке, которого в репозитории нет.
    pub language: Option<String>,
}

pub fn inspect(tool: &str, allowed: Option<&Vec<String>>, arguments: Option<&Json>) -> Diagnostics {
    let mut found = Diagnostics::default();
    let (allowed, arguments) = match (allowed, arguments) {
        (Some(allowed), Some(arguments)) => (allowed, arguments),
        _ => return found,
    };
    if let Some(fields) = arguments.as_object() {
        for (name, _) in fields {
            if !allowed.contains(name) {
                found.unknown.push(name.clone());
            }
        }
    }
    found.unknown.sort_by(|a, b| a.cmp(b));
    found.allowed = allowed.clone();
    found.conflict = search_conflict(tool, arguments);
    found
}

fn preview(key: &str, value: &str) -> Json {
    let mut shown = String::new();
    let mut count = 0;
    for letter in value.chars() {
        if count == PREVIEW {
            break;
        }
        shown.push(letter);
        count += 1;
    }
    let is_cut = shown.len() < value.len();
    Json::Object(vec![
        field("key", Json::text(key)),
        field("value", Json::String(shown)),
        field("value_truncated", Json::Bool(is_cut)),
    ])
}

/// Какой из одновременно заданных ключей поиска применён, а какие отброшены.
fn search_conflict(tool: &str, arguments: &Json) -> Option<Json> {
    // По порядку применения: первый заполненный и действует.
    let keys = match tool {
        "grep_code" | "grep_text" => ["regex", "query", "pattern"],
        "grep_body" => ["pattern", "regex", "query"],
        _ => return None,
    };
    let mut supplied: Vec<(&str, &str)> = Vec::new();
    for key in keys {
        match arguments.get(key) {
            None | Some(Json::Null) => {}
            Some(Json::String(value)) => {
                if !value.trim().is_empty() {
                    supplied.push((key, value.as_str()));
                }
            }
            // Неверный тип отвергнет сам инструмент.
            Some(_) => return None,
        }
    }
    if supplied.len() < 2 {
        return None;
    }
    let mut ignored = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut i = 1;
    while i < supplied.len() {
        ignored.push(preview(supplied[i].0, supplied[i].1));
        names.push(supplied[i].0.to_string());
        i += 1;
    }
    let note = format!(
        "Одновременно заданы ключи поиска. Использован {}=; проигнорированы: {}. Передайте один \
         ключ поиска.",
        supplied[0].0,
        names.join(", ")
    );
    Some(Json::Object(vec![
        field("used", preview(supplied[0].0, supplied[0].1)),
        field("ignored", Json::Array(ignored)),
        field("note", Json::String(note)),
    ]))
}

impl Diagnostics {
    pub fn is_empty(&self) -> bool {
        self.unknown.is_empty() && self.conflict.is_none() && self.language.is_none()
    }

    pub fn allowed_note(&self) -> String {
        if self.allowed.is_empty() {
            return "Инструмент не принимает параметров.".to_string();
        }
        format!(
            "Допустимые ключи этого инструмента: {}.",
            self.allowed.join(", ")
        )
    }

    /// Дописывает замечания в ответ-объект.
    pub fn annotate(&self, payload: &mut Json) {
        if !self.unknown.is_empty() {
            let note = format!(
                "Ключ(и) не распознаны сервером и не применены: {}. Ответ мог быть построен без \
                 запрошенного отбора. {}",
                self.unknown.join(", "),
                self.allowed_note()
            );
            set(payload, "unknown_params", texts(self.unknown.as_slice()));
            set(payload, "unknown_params_note", Json::String(note));
        }
        if let Some(conflict) = &self.conflict {
            set(payload, "search_param_conflict", conflict.clone());
        }
        if let Some(note) = &self.language {
            set(payload, "unknown_language", Json::text(note.as_str()));
        }
    }

    /// Дополняет ошибку разбора аргументов: новый текст и данные для
    /// `structuredContent`. `None` — дополнять нечего.
    pub fn explain(&self, error: &str) -> Option<(String, Json)> {
        if self.unknown.is_empty() {
            return None;
        }
        let reason = error.strip_prefix(PREFIX)?;
        let note = format!(
            "Ключ(и) не распознаны сервером: {}. {}",
            self.unknown.join(", "),
            self.allowed_note()
        );
        let mut message = format!("{error}. {note}");
        let mut suggestions = Vec::new();
        if let Some(missing) = self.missing_field(reason) {
            for key in &self.unknown {
                if has_word(key.as_str(), missing.as_str()) {
                    message.push_str(format!(" Используйте `{missing}` вместо `{key}`.").as_str());
                    suggestions.push(field(key.as_str(), Json::text(missing.as_str())));
                }
            }
        }
        let mut data = vec![
            field("error", Json::text(message.as_str())),
            field("unknown_params", texts(self.unknown.as_slice())),
            field("unknown_params_note", Json::String(note)),
            field("allowed_params", texts(self.allowed.as_slice())),
        ];
        if !suggestions.is_empty() {
            data.push(field("did_you_mean", Json::Object(suggestions)));
        }
        let mut data = Json::Object(data);
        data.sort_keys();
        Some((message, data))
    }

    fn missing_field(&self, reason: &str) -> Option<String> {
        let rest = reason.strip_prefix("missing field `")?;
        let (name, _) = rest.split_once('`')?;
        let name = name.to_string();
        if self.allowed.contains(&name) {
            Some(name)
        } else {
            None
        }
    }
}

/// Есть ли `word` среди частей ключа, разделённых подчёркиванием.
fn has_word(key: &str, word: &str) -> bool {
    for part in key.split('_') {
        if part == word {
            return true;
        }
    }
    false
}
