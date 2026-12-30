//! Исключённые из обхода папки: встроенный список и `exclude_dirs` из
//! `.code-index/config.json`.

use ci_json::Json;

/// Папки, которые не обходит и файловый индекс (`EXCLUDE_DIRS` оригинала).
const EXCLUDED: [&str; 19] = [
    "node_modules",
    ".venv",
    "__pycache__",
    ".git",
    ".code-index",
    "target",
    ".mypy_cache",
    ".pytest_cache",
    ".tox",
    "dist",
    "build",
    "obj",
    "out",
    "publish",
    ".vs",
    ".worktrees",
    "venv",
    "env",
    ".env",
];

fn strings(value: &Json) -> Option<Vec<String>> {
    let mut texts: Vec<String> = Vec::new();
    for item in value.as_array()? {
        texts.push(item.as_str()?.to_string());
    }
    Some(texts)
}

/// Подходит ли тип значения. `None` — поле оригиналу незнакомо и не проверяется.
fn suits(name: &str, value: &Json) -> Option<bool> {
    match name {
        "exclude_dirs" | "exclude_file_patterns" | "extra_text_extensions" | "languages" => {
            Some(strings(value).is_some())
        }
        "max_file_size"
        | "max_code_file_size_bytes"
        | "max_files"
        | "bulk_threshold"
        | "batch_size"
        | "chunk_budget_bytes"
        | "debounce_ms"
        | "quick_window_ms"
        | "batch_ms"
        | "bulk_batch_threshold"
        | "flush_interval_sec" => match value {
            Json::Int(number) => Some(*number >= 0),
            _ => Some(false),
        },
        "memory_max_percent" => match value {
            Json::Int(number) => Some(*number >= 0 && *number <= 255),
            _ => Some(false),
        },
        "memory_estimate_factor" => match value {
            Json::Int(_) | Json::Float(_) => Some(true),
            _ => Some(false),
        },
        "grep_code_trigram" | "defer_fts" => Some(value.as_bool().is_some()),
        "storage_mode" => Some(value.as_str().is_some()),
        "repo_language" => Some(value.is_null() || value.as_str().is_some()),
        _ => None,
    }
}

/// `exclude_dirs` из текста настроек. Одно негодное поле отменяет файл целиком,
/// как в оригинале.
pub fn own_list(text: &str) -> Vec<String> {
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    let fields = match Json::parse(body) {
        Ok(Json::Object(fields)) => fields,
        _ => return Vec::new(),
    };
    let mut names: Vec<String> = Vec::new();
    for (name, value) in &fields {
        if suits(name.as_str(), value) == Some(false) {
            return Vec::new();
        }
        if name == "exclude_dirs" {
            names = strings(value).unwrap_or_default();
        }
    }
    names
}

pub fn is_built_in(name: &str) -> bool {
    for excluded in EXCLUDED {
        if excluded == name {
            return true;
        }
    }
    false
}
