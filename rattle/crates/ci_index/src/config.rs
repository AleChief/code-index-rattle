//! Настройки проекта: `.code-index/config.json` плюс параметры вызова.
//! Соответствует `indexer/config.rs`; читаются только поля, от которых зависит состав индекса.

use crate::{Options, Problem};
use ci_json::Json;
use ci_match::{Glob, GlobSet};
use std::io;

pub const DEFAULT_MAX_TEXT_SIZE: u64 = 1_048_576;
pub const DEFAULT_MAX_CODE_SIZE: u64 = 5 * 1_048_576;

const LANGUAGES: [&str; 14] = [
    "python",
    "javascript",
    "typescript",
    "java",
    "rust",
    "go",
    "bsl",
    "php",
    "c",
    "cpp",
    "csharp",
    "ruby",
    "swift",
    "html",
];

#[derive(Debug, Clone)]
pub struct Settings {
    pub exclude_dirs: Vec<String>,
    pub exclude_files: GlobSet,
    pub extra_text_extensions: Vec<String>,
    pub max_text_size: u64,
    pub max_code_size: u64,
    /// 0 — без предела.
    pub max_files: u64,
    pub languages: Vec<String>,
    /// Решает судьбу `.h`. Не задан — определяется по папке.
    pub repo_language: Option<String>,
}

fn invalid(path: &str, message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("{path}: {message}"))
}

/// Число из настроек: целое и не отрицательное, как `usize` у serde.
fn number(json: &Json, key: &str, default: u64) -> Result<u64, String> {
    let value = match json.get(key) {
        Some(value) => value,
        None => return Ok(default),
    };
    if let Some(number) = value.as_i64() {
        if let Ok(number) = u64::try_from(number) {
            return Ok(number);
        }
    }
    Err(format!(
        "поле `{key}`: ожидалось целое неотрицательное число"
    ))
}

fn strings(json: &Json, key: &str) -> Result<Option<Vec<String>>, String> {
    let value = match json.get(key) {
        Some(value) => value,
        None => return Ok(None),
    };
    let wrong = format!("поле `{key}`: ожидался список строк");
    let items = match value.as_array() {
        Some(items) => items,
        None => return Err(wrong),
    };
    let mut texts = Vec::new();
    for item in items {
        match item.as_str() {
            Some(text) => texts.push(text.to_string()),
            None => return Err(wrong),
        }
    }
    Ok(Some(texts))
}

fn optional_text(json: &Json, key: &str) -> Result<Option<String>, String> {
    let value = match json.get(key) {
        Some(value) => value,
        None => return Ok(None),
    };
    if value.is_null() {
        return Ok(None);
    }
    match value.as_str() {
        Some(text) => Ok(Some(text.to_string())),
        None => Err(format!("поле `{key}`: ожидалась строка")),
    }
}

/// Текст обычного файла. Чтение канала на его месте ждало бы вечно.
///
/// # Ошибки
///
/// Файл не читается, или это не обычный файл.
pub fn read_regular(path: &str) -> io::Result<String> {
    if std::fs::metadata(path)?.is_file() {
        std::fs::read_to_string(path)
    } else {
        Err(io::Error::other("это не обычный файл"))
    }
}

/// Настройки папки `root`. Испорченный `config.json` — ошибка, отсутствующий —
/// умолчания. Предел размера кода из `options` главнее файла, если он отличается
/// от умолчания; шаблоны исключений складываются.
pub fn load(root: &str, options: &Options, problems: &mut Vec<Problem>) -> io::Result<Settings> {
    let path = format!("{root}/.code-index/config.json");
    let json = match read_regular(path.as_str()) {
        Ok(text) => {
            let body = text.strip_prefix('\u{feff}').unwrap_or(text.as_str());
            match Json::parse(body) {
                Ok(json) => json,
                Err(error) => return Err(invalid(&path, error.describe(body))),
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Json::Object(Vec::new()),
        Err(error) => return Err(io::Error::new(error.kind(), format!("{path}: {error}"))),
    };
    if json.as_object().is_none() {
        return Err(invalid(&path, "ожидался объект JSON".to_string()));
    }
    match from_json(&json, options, problems) {
        Ok(settings) => Ok(settings),
        Err(message) => Err(invalid(&path, message)),
    }
}

fn from_json(
    json: &Json,
    options: &Options,
    problems: &mut Vec<Problem>,
) -> Result<Settings, String> {
    let mut patterns = strings(json, "exclude_file_patterns")?.unwrap_or_default();
    for pattern in &options.exclude {
        patterns.push(pattern.clone());
    }
    let mut exclude_files = GlobSet::new();
    for pattern in &patterns {
        match Glob::new(pattern.as_str()) {
            Ok(glob) => exclude_files.add(glob),
            // Как в оригинале: негодный шаблон пропускается, а не останавливает индексацию.
            Err(error) => problems.push(Problem {
                path: ".code-index/config.json".to_string(),
                message: format!("некорректный exclude_file_pattern '{pattern}': {error}"),
            }),
        }
    }
    let languages = match strings(json, "languages")? {
        Some(languages) => languages,
        None => {
            let mut all = Vec::new();
            for language in &LANGUAGES {
                all.push(language.to_string());
            }
            all
        }
    };
    let configured = number(json, "max_code_file_size_bytes", DEFAULT_MAX_CODE_SIZE)?;
    let max_code_size = if options.max_code_file_size == DEFAULT_MAX_CODE_SIZE {
        configured
    } else {
        options.max_code_file_size
    };
    Ok(Settings {
        exclude_dirs: strings(json, "exclude_dirs")?.unwrap_or_default(),
        exclude_files,
        extra_text_extensions: strings(json, "extra_text_extensions")?.unwrap_or_default(),
        max_text_size: number(json, "max_file_size", DEFAULT_MAX_TEXT_SIZE)?,
        max_code_size,
        max_files: number(json, "max_files", 0)?,
        languages,
        repo_language: optional_text(json, "repo_language")?,
    })
}
