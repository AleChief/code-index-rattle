//! Перенос индекса исходника в копию.

use crate::paths;
use crate::report::Report;
use ci_base::index::Index;
use ci_base::paths::{BSL_CHANGES_FILE, BSL_FILE, data_file};
use ci_daemon::changes;
use ci_daemon::extra::Extra;
use std::collections::BTreeSet;
use std::io;

/// Подпись модели, от которой получены слова процедур.
const SIGNATURE_FILE: &str = "enrichment.json";

/// Читает индекс исходника вместе с файлом изменений. `None` — индекса нет.
///
/// Писатель меняет файл переименованием, поэтому работающий демон чтению не мешает. На
/// диск копии здесь ничего не попадает: там не должно быть следов лишних файлов.
pub fn transfer(root: &str, report: &mut Report) -> Result<Option<Index>, String> {
    if changes::stamp(changes::index_file(root).as_str()).is_none() {
        report.db_note = Some("у исходника нет базы, индекс копии построится с нуля".to_string());
        return Ok(None);
    }
    match changes::load(root) {
        Ok(loaded) => {
            report.db_transferred = true;
            Ok(Some(loaded.index))
        }
        Err(error) => Err(error.to_string()),
    }
}

/// Пишет индекс копии без файлов, которых в ней нет, и без файлов `stale` — в копии другое
/// содержимое, чем в индексе: их прочитает демон копии.
pub fn cleanup(
    index: &Index,
    root: &str,
    dest: &str,
    language: Option<&str>,
    stale: &BTreeSet<String>,
    report: &mut Report,
) -> Result<(), String> {
    let mut stale_found = 0;
    let mut gone = Vec::new();
    for entry in &index.files {
        let path = paths::join(dest, entry.path.as_str());
        let is_present = match std::fs::symlink_metadata(path.as_str()) {
            Ok(meta) => meta.is_file(),
            Err(_) => false,
        };
        if is_present {
            if !stale.contains(entry.path.as_str()) {
                continue;
            }
            stale_found += 1;
        }
        gone.push(entry.path.clone());
    }
    report.db_paths_stale = stale_found;
    report.db_paths_removed = gone.len() - stale_found;
    let file = changes::index_file(dest);
    let mut index = match index.without(&gone) {
        Ok(index) => index,
        Err(error) => return Err(format!("{}: {error}", changes::index_file(root))),
    };
    index.root = paths::real(dest)?;
    // Папка индекса копии: в `.code-index` её создаёт перенос `config.json`, а в CODE_INDEX_DATA_DIR — никто.
    let folder = data_file(dest, "");
    if let Err(error) = std::fs::create_dir_all(folder.as_str()) {
        return Err(format!("{folder}: {error}"));
    }
    if let Err(error) = ci_index::save(&index, file.as_str()) {
        return Err(format!("{file}: {error}"));
    }
    carry(root, dest, SIGNATURE_FILE)?;
    let has_extra = carry(root, dest, BSL_FILE)?;
    let has_changes = carry(root, dest, BSL_CHANGES_FILE)?;
    if has_extra && (has_changes || !gone.is_empty()) {
        rebuild_extra(&index, dest, language)?;
    }
    Ok(())
}

/// Копирует файл из папки индекса; `false` — у исходника его нет.
fn carry(root: &str, dest: &str, name: &str) -> Result<bool, String> {
    let to = data_file(dest, name);
    match std::fs::copy(data_file(root, name).as_str(), to.as_str()) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("{to}: {error}")),
    }
}

/// Данные 1С без удалённых файлов одним файлом: изменения лежат рядом с прежними данными, а в
/// них есть и удалённое. Прежние файлы убираются до записи нового: если сохранить данные
/// нельзя, в копии не останется и старых.
fn rebuild_extra(index: &Index, dest: &str, language: Option<&str>) -> Result<(), String> {
    let language = match language {
        Some(language) => Some(language),
        None => ci_index::detect_language(dest),
    };
    let mut extra = Extra::open(index, dest, language)?.whole()?;
    let file = data_file(dest, BSL_FILE);
    if let Err(error) = std::fs::remove_file(file.as_str()) {
        return Err(format!("{file}: {error}"));
    }
    let _ = std::fs::remove_file(data_file(dest, BSL_CHANGES_FILE).as_str());
    match extra.save(index) {
        Ok(()) => Ok(()),
        Err(error) => Err(format!("{file}: {error}")),
    }
}
