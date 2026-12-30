//! Языки папок: из `daemon.toml` или по содержимому.

use crate::log;
use ci_config::{DaemonConfig, home, language};

/// Язык записи: заданный главнее определённого.
pub fn language_of(given: &Option<String>, root: &str) -> Option<String> {
    if let Some(language) = given {
        return Some(language.clone());
    }
    match ci_index::detect_language(root) {
        Some(language) => Some(language.to_string()),
        None => None,
    }
}

/// Определяет недостающие языки и дописывает их в `daemon.toml`. Неудача с одной папкой
/// остальным не мешает.
pub fn fill(config_file: &str, config: &mut DaemonConfig) {
    if !home::exists(config_file) {
        return;
    }
    for entry in config.paths.iter_mut() {
        if entry.language.is_some() {
            continue;
        }
        let root = home::canonical(entry.path.as_str());
        let Some(found) = language_of(&None, root.as_str()) else {
            log::warn(format!(
                "[migrate_languages] не удалось определить язык для {}: добавьте `language = \"...\"` вручную в {config_file}",
                entry.path
            ));
            continue;
        };
        match language::write_back(config_file, entry.path.as_str(), found.as_str()) {
            Ok(true) => log::info(format!(
                "[migrate_languages] {} → language=\"{found}\" (записано в {config_file})",
                entry.path
            )),
            Ok(false) => log::warn(format!(
                "[migrate_languages] язык определён ({found}) для {}, но запись в TOML не нашла такой [[paths]] — возможно canonical-путь и путь в конфиге расходятся",
                entry.path
            )),
            Err(error) => log::warn(format!(
                "[migrate_languages] не удалось записать language для {}: {error}",
                entry.path
            )),
        }
        entry.language = Some(found);
    }
}
