//! Конфиг хука и список индексированных каталогов.
//!
//! Конфиг — `code-index-guard.toml` рядом с программой или по пути из
//! `CODE_INDEX_GUARD_CONFIG`. Все поля необязательны:
//!   - `daemon_toml` — путь к `daemon.toml` индексатора, каталоги берутся оттуда;
//!   - `[[local]]`   — каталоги, добавленные вручную (`path` и `alias`);
//!   - `events_db`   — журнал решений хука, см. `journal`.

use crate::note;
use crate::paths::{Root, norm_prefix};
use ci_json::Json;

#[derive(Debug, Clone, Default)]
pub struct Config {
    /// Каталоги из `daemon.toml`, затем `[[local]]`, которых там не было.
    pub roots: Vec<Root>,
    pub events_db: Option<String>,
}

/// Конфиг этого запуска. Путь к `daemon.toml` из `CODE_INDEX_DAEMON_TOML` главнее ключа.
pub fn load() -> Config {
    read(config_path(), std::env::var("CODE_INDEX_DAEMON_TOML").ok())
}

/// Читает конфиг хука и `daemon.toml`. Чего нет или не разобралось, то пусто: хук без
/// каталогов ничего не перехватывает.
pub fn read(own: Option<String>, daemon: Option<String>) -> Config {
    let own = match own {
        Some(path) => read_toml(path.as_str()),
        None => Json::Null,
    };
    let daemon = match daemon {
        Some(path) => Some(path),
        None => setting(&own, "daemon_toml"),
    };
    let mut roots = Vec::new();
    if let Some(path) = daemon {
        add_roots(&mut roots, &read_toml(path.as_str()), "paths");
    }
    add_roots(&mut roots, &own, "local");
    Config {
        roots,
        events_db: setting(&own, "events_db"),
    }
}

fn config_path() -> Option<String> {
    if let Ok(path) = std::env::var("CODE_INDEX_GUARD_CONFIG") {
        return Some(path);
    }
    let program = std::env::current_exe().ok()?;
    let folder = program.parent()?;
    Some(
        folder
            .join("code-index-guard.toml")
            .to_string_lossy()
            .to_string(),
    )
}

fn read_toml(path: &str) -> Json {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(_) => return Json::Null,
    };
    let body = text.strip_prefix('\u{feff}').unwrap_or(text.as_str());
    match ci_toml::parse(body) {
        Ok(value) => value,
        Err(error) => {
            // Иначе хук выключился бы молча.
            note(format!("{path}: {error}").as_str());
            Json::Null
        }
    }
}

fn text_of(table: &Json, key: &str) -> Option<String> {
    Some(table.get(key)?.as_str()?.to_string())
}

/// Ключ верхнего уровня. Строка, дописанная в конец файла после `[[local]]`, для TOML
/// принадлежит последнему `[[local]]`, а оригинал её находил — находит и порт.
fn setting(config: &Json, key: &str) -> Option<String> {
    if let Some(text) = text_of(config, key) {
        return Some(text);
    }
    for table in config.get("local")?.as_array()? {
        if let Some(text) = text_of(table, key) {
            return Some(text);
        }
    }
    None
}

fn add_roots(roots: &mut Vec<Root>, config: &Json, key: &str) {
    let tables = match config.get(key).and_then(|value: &Json| value.as_array()) {
        Some(tables) => tables,
        None => return,
    };
    for table in tables {
        let path = match text_of(table, "path") {
            Some(path) => path,
            None => continue,
        };
        let prefix = norm_prefix(path.as_str());
        if prefix.is_empty() || roots.iter().any(|root: &Root| root.path == prefix) {
            continue;
        }
        let alias = match text_of(table, "alias") {
            Some(alias) => alias,
            None => default_alias(path.as_str()),
        };
        roots.push(Root {
            path: prefix,
            alias,
        });
    }
}

/// Последняя часть пути в нижнем регистре, пробелы заменены на `_`.
fn default_alias(path: &str) -> String {
    let path = path.replace('\\', "/");
    let path = path.trim_end_matches('/');
    let name = match path.rfind('/') {
        Some(at) => &path[at + 1..],
        None => path,
    };
    name.to_lowercase().replace(' ', "_")
}
