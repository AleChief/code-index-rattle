//! Уборка в папке индекса. Файлы пишутся под временным именем рядом с будущим, и у процесса,
//! который остановили посреди записи, такой файл — иногда на сотни мегабайт — остаётся.

use ci_base::paths::{BSL_CHANGES_FILE, BSL_FILE, INDEX_FILE};
use std::path::Path;

/// Приписки к имени индекса: сам индекс, список его файлов и изменения после него.
const INDEX_PARTS: [&str; 3] = ["", ".files", ".changes"];

/// Число, записанное так, как его пишет `format!`.
fn number(text: &str) -> Option<u32> {
    let value = text.parse::<u32>().ok()?;
    if value.to_string() == text {
        Some(value)
    } else {
        None
    }
}

/// Чей это временный файл: PID из имени `ФАЙЛ.PID-НОМЕР.tmp`. `None` — файл не наш.
fn owner_of(name: &str) -> Option<u32> {
    let (rest, attempt) = name.strip_suffix(".tmp")?.rsplit_once('-')?;
    let (file, pid) = rest.rsplit_once('.')?;
    number(attempt)?;
    let mut is_known = file == BSL_FILE || file == BSL_CHANGES_FILE;
    if let Some(part) = file.strip_prefix(INDEX_FILE) {
        for known in &INDEX_PARTS {
            is_known = is_known || part == *known;
        }
    }
    if is_known { number(pid) } else { None }
}

/// Удаляет из папки `folder` недописанные файлы индекса и данных 1С. Вызывает тот, кто только
/// что получил право их писать: прежний владелец уже завершился.
///
/// Без этого права пишут `index --out` и `ci_copy`, поэтому файлы живых процессов остаются.
/// Свой PID в имени живым не считается: этот процесс ещё ничего не писал, а в контейнере
/// демон после каждого запуска получает тот же номер.
pub fn remove_leftovers(folder: &Path) {
    let own = std::process::id();
    // Без `/proc` не узнать, жив ли процесс.
    if !Path::new(format!("/proc/{own}").as_str()).exists() {
        return;
    }
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    for entry in entries {
        let Ok(entry) = entry else {
            continue;
        };
        let name = entry.file_name();
        let owner = match name.to_str() {
            Some(name) => owner_of(name),
            None => None,
        };
        let is_dead = match owner {
            Some(pid) => pid == own || !Path::new(format!("/proc/{pid}").as_str()).exists(),
            None => false,
        };
        if is_dead {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}
