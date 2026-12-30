//! Папка состояния `CODE_INDEX_HOME`: `daemon.toml`, `serve.toml`, `daemon.pid`,
//! `daemon.json` и журналы.

use std::path::Path;

pub const HOME_ENV: &str = "CODE_INDEX_HOME";

const MISSING: &str = "Переменная окружения CODE_INDEX_HOME не задана. Пример установки:
Windows:  setx CODE_INDEX_HOME \"C:\\tools\\code-index\"
Linux:    export CODE_INDEX_HOME=\"$HOME/.local/code-index\"
macOS:    launchctl setenv CODE_INDEX_HOME /Users/you/code-index
MCP:      \"env\": { \"CODE_INDEX_HOME\": \"...\" } в .mcp.json";

pub fn directory() -> Result<String, String> {
    match std::env::var(HOME_ENV) {
        Ok(value) if !value.trim().is_empty() => Ok(value),
        _ => Err(MISSING.to_string()),
    }
}

/// Создаёт папку состояния, если её ещё нет.
pub fn ensure_directory() -> Result<String, String> {
    let folder = directory()?;
    match std::fs::create_dir_all(folder.as_str()) {
        Ok(()) => Ok(folder),
        Err(error) => Err(format!("Не удалось создать {folder}: {error}")),
    }
}

pub fn file(name: &str) -> Result<String, String> {
    Ok(join(directory()?.as_str(), name))
}

pub fn config_file() -> Result<String, String> {
    file("daemon.toml")
}

pub fn serve_config_file() -> Result<String, String> {
    file("serve.toml")
}

pub fn pid_file() -> Result<String, String> {
    file("daemon.pid")
}

/// Адрес, порт и PID работающего демона.
pub fn runtime_file() -> Result<String, String> {
    file("daemon.json")
}

pub fn daemon_log() -> Result<String, String> {
    file("daemon.log")
}

pub fn serve_log() -> Result<String, String> {
    file("serve.log")
}

pub fn exists(path: &str) -> bool {
    Path::new(path).exists()
}

pub fn read(path: &str) -> Result<String, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) => Err(format!("Не удалось прочитать {path}: {error}")),
    }
}

/// Путь после разрешения ссылок и `..`; недоступный — как записан.
pub fn canonical(path: &str) -> String {
    if let Ok(found) = std::fs::canonicalize(path) {
        if let Some(text) = found.to_str() {
            return text.to_string();
        }
    }
    path.to_string()
}

pub fn join(folder: &str, name: &str) -> String {
    if folder.ends_with('/') {
        format!("{folder}{name}")
    } else {
        format!("{folder}/{name}")
    }
}
