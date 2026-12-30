//! Текст модуля с диска: когда в индексе его нет или он там без текста.

use crate::BslRepo;
use ci_tools::stays_inside;

/// Больше этого не читается файл, которого индекс не знает: дальше индексатор по
/// умолчанию не хранит и код.
const UNKNOWN_MAX: u64 = 5 * 1_048_576;

/// Читает файл репозитория. Путь прислал клиент, поэтому годится только обычный файл
/// внутри корня, в том числе после разбора ссылок: чужие файлы, каналы и устройства не
/// открываются.
pub fn read_own(repo: &BslRepo, path: &str) -> Option<String> {
    let own = path.trim_start_matches("./");
    if repo.index.root.is_empty() || !stays_inside(own) {
        return None;
    }
    let root = match std::fs::canonicalize(repo.index.root.as_str()) {
        Ok(root) => root,
        Err(_) => return None,
    };
    let full = match std::fs::canonicalize(root.join(own)) {
        Ok(full) => full,
        Err(_) => return None,
    };
    if !full.starts_with(&root) {
        return None;
    }
    let meta = match std::fs::metadata(&full) {
        Ok(meta) => meta,
        Err(_) => return None,
    };
    // Файл из индекса индексатор уже прочитал целиком, какого бы размера тот ни был.
    if !meta.is_file() || (meta.len() > UNKNOWN_MAX && repo.index.find(path).is_none()) {
        return None;
    }
    std::fs::read_to_string(&full).ok()
}
