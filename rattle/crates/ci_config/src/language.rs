//! Запись определённого языка обратно в `daemon.toml`.

use crate::home;
use ci_toml::{EditError, set_in_tables};
use std::fs;
use std::io;

/// Дописывает `language` в запись `[[paths]]` с таким `path`. Комментарии и порядок
/// строк сохраняются. `false` — такой записи нет, файл не тронут.
pub fn write_back(config_file: &str, path: &str, language: &str) -> Result<bool, String> {
    let text = match std::fs::read_to_string(config_file) {
        Ok(text) => text,
        Err(_) => return Err(format!("Не удалось прочитать {config_file}")),
    };
    let changed = match set_in_tables(text.as_str(), "paths", "path", path, "language", language) {
        Ok(Some(changed)) => changed,
        Ok(None) => return Ok(false),
        Err(EditError::Syntax(_)) => return Err(format!("Невалидный TOML в {config_file}")),
        Err(EditError::NoList) => return Err(format!("В {config_file} отсутствует [[paths]]")),
        Err(EditError::NotTables) => {
            return Err(format!(
                "В {config_file} ключ `paths` не является массивом таблиц"
            ));
        }
        Err(EditError::KeyIsTable) => {
            return Err(format!("В {config_file} ключ `language` занят таблицей"));
        }
    };
    match replace(config_file, changed.as_str()) {
        Ok(()) => Ok(true),
        Err(_) => Err(format!("Не удалось записать {config_file}")),
    }
}

/// Меняет файл целиком: если места на диске не хватит, прежние настройки останутся.
fn replace(file: &str, text: &str) -> io::Result<()> {
    // Настройки могут быть ссылкой на файл в другом месте.
    let file = home::canonical(file);
    let fresh = format!("{file}.{}.new", std::process::id());
    match fs::write(fresh.as_str(), text) {
        Ok(()) => {}
        // В папку писать нельзя, а в сам файл, возможно, можно.
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            return fs::write(file.as_str(), text);
        }
        Err(error) => {
            let _ = fs::remove_file(fresh.as_str());
            return Err(error);
        }
    }
    let outcome = match fs::metadata(file.as_str()) {
        Ok(found) => match fs::set_permissions(fresh.as_str(), found.permissions()) {
            Ok(()) => fs::rename(fresh.as_str(), file.as_str()),
            Err(error) => Err(error),
        },
        Err(error) => Err(error),
    };
    if outcome.is_err() {
        let _ = fs::remove_file(fresh.as_str());
    }
    outcome
}
