//! Что сейчас отдаёт code-index: каталоги, членство файлов, свежесть, исключения проекта.

use crate::config::Config;
use crate::note;
use crate::paths::{Hit, Root, Roots, fold_path};
use crate::recent::{News, Recent};
use ci_base::index::Index;
use ci_base::paths::{INDEX_FILE, LOCK_FILE, OS_LOCK_FILE, data_file, repo_file};
use ci_index::config::read_regular;
use ci_index::file_list::{FileList, Listed, is_readable};
use ci_json::Json;
use std::fs::File;
use std::path::Path;
use std::time::UNIX_EPOCH;

/// Бинарные расширения. В индексе таких файлов нет, поэтому запрет завёл бы в тупик.
pub const BINARY_EXT: &[&str] = &[
    ".epf", ".erf", ".cf", ".cfe", ".png", ".jpg", ".jpeg", ".gif", ".ico", ".bmp", ".zip", ".7z",
    ".gz", ".rar", ".exe", ".dll", ".bin", ".pdf", ".mxl", ".grs",
];

/// Каталоги, которые обход индексатора не посещает никогда.
const NEVER_INDEXED: &[&str] = &[
    ".git",
    "node_modules",
    ".code-index",
    "target",
    "__pycache__",
    ".venv",
];

/// Список файлов индекса. Открывается при первом вопросе о каталоге.
enum Files {
    Unopened,
    /// Индекса нет или он не читается: доказать, что файл отдаётся, нечем.
    Absent,
    List(FileList),
    Whole(Box<Index>),
}

/// `exclude_dirs` и `exclude_file_patterns` проекта, приведённые `fold_path`.
#[derive(Default)]
struct Exclusions {
    dirs: Vec<String>,
    patterns: Vec<String>,
}

pub struct Guard {
    /// Только каталоги, которые сейчас есть кому обслужить.
    pub roots: Roots,
    /// Домашний каталог в том же виде, что и пути команды.
    pub home: Option<String>,
    prefix: String,
    files: Vec<Files>,
    /// Изменения к `files`; открываются вместе с ними.
    recent: Vec<Option<Recent>>,
    exclusions: Vec<Option<Exclusions>>,
}

impl Guard {
    /// `prefix` — как у клиента начинаются имена инструментов code-index (`--mcp-prefix`).
    pub fn new(config: &Config, prefix: &str, home: Option<String>) -> Guard {
        let mut list: Vec<Root> = Vec::new();
        let mut files = Vec::new();
        let mut recent = Vec::new();
        let mut exclusions = Vec::new();
        for root in &config.roots {
            if is_served(root.path.as_str()) {
                list.push(root.clone());
                files.push(Files::Unopened);
                recent.push(None);
                exclusions.push(None);
            }
        }
        Guard {
            roots: Roots::new(list),
            home,
            prefix: prefix.to_string(),
            files,
            recent,
            exclusions,
        }
    }

    /// Имя инструмента code-index так, как его видит модель в этой сессии.
    pub fn tool(&self, name: &str) -> String {
        format!("{}{name}", self.prefix)
    }

    pub fn alias(&self, hit: &Hit) -> String {
        self.roots.list[hit.root].alias.clone()
    }

    /// Доказано ли, что `read_file` отдаст актуальный текст файла. Если файл на диске новее
    /// записи в индексе, наблюдатель ещё не догнал и инструмент вернул бы старое.
    pub fn is_blockable(&mut self, root: usize, rel: &str) -> bool {
        let listed = match self.listed(root, rel) {
            Some(listed) => listed,
            None => return false,
        };
        if !listed.is_served {
            return false;
        }
        let path = format!("{}/{rel}", self.roots.list[root].path);
        match file_mtime(path.as_str()) {
            Some(on_disk) => on_disk <= listed.mtime,
            None => true,
        }
    }

    fn listed(&mut self, root: usize, rel: &str) -> Option<Listed> {
        let path = self.roots.list[root].path.as_str();
        if let Files::Unopened = self.files[root] {
            self.files[root] = open_files(path);
            self.recent[root] = Recent::open(data_file(path, INDEX_FILE).as_str());
        }
        if let Some(recent) = &self.recent[root] {
            match recent.about(rel) {
                News::Changed(listed) => return Some(listed),
                News::Removed => return None,
                News::Nothing => {}
            }
        }
        match &self.files[root] {
            Files::Unopened | Files::Absent => None,
            Files::List(list) => match list.find(rel) {
                Ok(found) => found,
                Err(error) => {
                    note(format!("{path}: {error}").as_str());
                    None
                }
            },
            Files::Whole(index) => {
                let entry = index.file(rel)?;
                Some(Listed {
                    is_served: is_readable(entry),
                    mtime: entry.mtime,
                })
            }
        }
    }

    /// Исключён ли путь или маска из индекса — встроенным списком или настройками проекта.
    /// Сравнение по частям пути, а не подстрокой: в командах пути обычно относительные.
    pub fn is_excluded(&mut self, root: usize, target: &str) -> bool {
        let folded = fold_path(target.replace('\\', "/").as_str());
        for part in folded.split('/') {
            for name in NEVER_INDEXED {
                if part == *name {
                    return true;
                }
            }
        }
        // О существующем файле спрашиваем сам индекс: какие типы он не берёт, снаружи не видно
        // (`.env`, `Dockerfile`, `.svg`).
        if !folded.contains('*') && !folded.contains('?') {
            let full = format!("{}/{folded}", self.roots.list[root].path);
            if Path::new(full.as_str()).is_file() && !self.is_blockable(root, target) {
                return true;
            }
        }
        if self.exclusions[root].is_none() {
            let path = self.roots.list[root].path.as_str();
            self.exclusions[root] = Some(load_exclusions(path));
        }
        match &self.exclusions[root] {
            Some(exclusions) => is_listed(exclusions, folded.as_str()),
            None => false,
        }
    }
}

fn is_listed(exclusions: &Exclusions, path: &str) -> bool {
    for part in path.split('/') {
        if part.is_empty() {
            continue;
        }
        for dir in &exclusions.dirs {
            if dir.as_str() == part {
                return true;
            }
        }
        for pattern in &exclusions.patterns {
            if glob_match(pattern.as_str(), part) {
                return true;
            }
        }
    }
    false
}

fn load_exclusions(root: &str) -> Exclusions {
    let path = repo_file(root, "config.json");
    let text = read_regular(path.as_str()).unwrap_or_default();
    let body = text.strip_prefix('\u{feff}').unwrap_or(text.as_str());
    match Json::parse(body) {
        Ok(config) => Exclusions {
            dirs: folded_list(&config, "exclude_dirs"),
            patterns: folded_list(&config, "exclude_file_patterns"),
        },
        Err(_) => Exclusions::default(),
    }
}

fn folded_list(config: &Json, key: &str) -> Vec<String> {
    let mut texts = Vec::new();
    if let Some(items) = config.get(key).and_then(|value: &Json| value.as_array()) {
        for item in items {
            if let Some(text) = item.as_str() {
                texts.push(fold_path(text));
            }
        }
    }
    texts
}

/// Простейшая маска: `*` — любой отрезок, остальное буквально.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == text;
    }
    let mut rest = text;
    let mut i = 0;
    while i < parts.len() {
        let part = parts[i];
        if i == 0 {
            rest = match rest.strip_prefix(part) {
                Some(rest) => rest,
                None => return false,
            };
        } else if !part.is_empty() {
            rest = match rest.find(part) {
                Some(at) => &rest[at + part.len()..],
                None => return false,
            };
        }
        i += 1;
    }
    text.ends_with(parts[parts.len() - 1])
}

/// Держит ли индекс каталога работающий владелец. Когда он остановлен, инструменты
/// code-index отвечают отказом, и запрет закрыл бы последний способ прочитать файл.
/// Проверить нечем (индекса или блокировки здесь нет) — считаем, что да.
pub fn is_served(root: &str) -> bool {
    let index = data_file(root, INDEX_FILE);
    let guard = data_file(root, OS_LOCK_FILE);
    if !Path::new(index.as_str()).exists() || !Path::new(guard.as_str()).exists() {
        return true;
    }
    if !Path::new(data_file(root, LOCK_FILE).as_str()).exists() {
        return false;
    }
    // Файл остаётся и после аварии: живого владельца выдаёт только блокировка.
    match File::open(guard.as_str()) {
        Ok(file) => file.try_lock_shared().is_err(),
        Err(_) => true,
    }
}

fn open_files(root: &str) -> Files {
    let index = data_file(root, INDEX_FILE);
    if !Path::new(index.as_str()).exists() {
        return Files::Absent;
    }
    if let Ok(list) = FileList::open(ci_index::file_list_path(index.as_str()).as_str()) {
        return Files::List(list);
    }
    match ci_index::load(index.as_str()) {
        Ok(index) => Files::Whole(Box::new(index)),
        Err(error) => {
            note(error.to_string().as_str());
            Files::Absent
        }
    }
}

/// Unix-секунды или `None`: файл недоступен, и свежесть проверить нельзя.
fn file_mtime(path: &str) -> Option<i64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    let passed = modified.duration_since(UNIX_EPOCH).ok()?;
    Some(passed.as_secs() as i64)
}
