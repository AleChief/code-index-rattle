//! Имена файлов порта внутри репозитория.
//!
//! Папка общая с оригиналом (`.code-index`, там же `config.json`), а файлы свои: порт
//! и оригинал могут обслуживать один репозиторий одновременно и не мешать друг другу.

/// Папка индекса в корне репозитория.
pub const INDEX_DIR: &str = ".code-index";
/// Файл индекса: пишет `ci_index::save`, читает `ci_index::load`.
pub const INDEX_FILE: &str = "index.rattle";
/// Данные 1С: пишет и читает `ci_bsl`. Привязан к файлам конфигурации, а не к `INDEX_FILE`.
pub const BSL_FILE: &str = "bsl.rattle";
/// Что изменилось в данных 1С после записи `BSL_FILE`.
pub const BSL_CHANGES_FILE: &str = "bsl.rattle.changes";
/// PID владельца. Удаляется при остановке, поэтому без него индекс никто не обслуживает.
pub const LOCK_FILE: &str = "index.rattle.lock";
/// Рядом с PID: владелец держит на нём `File::try_lock` всё время работы.
/// Система снимает блокировку сама, даже если процесс завершился паникой.
pub const OS_LOCK_FILE: &str = "index.rattle.lock.lck";

/// Путь к файлу индекса или блокировки: `repo_file("/srv/repo", INDEX_FILE)`.
pub fn repo_file(root: &str, name: &str) -> String {
    let root = root.strip_suffix('/').unwrap_or(root);
    format!("{root}/{INDEX_DIR}/{name}")
}

/// Переменная окружения с папкой для индексов вне репозиториев. Тогда репозиторий можно
/// подключить только для чтения: индекс, блокировки и данные 1С лежат в этой папке, в
/// подпапке на каждый репозиторий. Настройки проекта (`config.json`) остаются в репозитории.
pub const DATA_DIR_VAR: &str = "CODE_INDEX_DATA_DIR";

/// Папка из `CODE_INDEX_DATA_DIR`, если она задана.
pub fn data_dir() -> Option<String> {
    match std::env::var(DATA_DIR_VAR) {
        Ok(dir) if !dir.is_empty() => Some(dir.trim_end_matches('/').to_string()),
        _ => None,
    }
}

/// Имя подпапки репозитория: путь, в котором `%` и `/` записаны как `%25` и `%2F`. Разные
/// пути дают разные имена.
pub fn folder_key(root: &str) -> String {
    let root = root.strip_suffix('/').unwrap_or(root);
    let mut out = String::with_capacity(root.len() + 8);
    for sign in root.chars() {
        match sign {
            '%' => out.push_str("%25"),
            '/' => out.push_str("%2F"),
            other => out.push(other),
        }
    }
    out
}

/// Путь к файлу, который пишет сам индекс (индекс, блокировки, данные 1С): в папке
/// `CODE_INDEX_DATA_DIR`, если она задана, иначе в `.code-index` репозитория.
pub fn data_file(root: &str, name: &str) -> String {
    match data_dir() {
        Some(dir) => format!("{dir}/{}/{name}", folder_key(root)),
        None => repo_file(root, name),
    }
}
