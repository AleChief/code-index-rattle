//! Состояние папок демона: его меняют потоки папок, а читают HTTP и журнал.

use crate::clock;
use crate::human;
use crate::ipc::{PathInfo, PathStatus, Progress, UnreadFiles};
use std::sync::{Mutex, MutexGuard};
use std::time::{Instant, SystemTime};

/// Сколько неготовых папок перечислять в журнале поимённо.
const MAX_PULSE_LINES: usize = 10;

struct Entry {
    info: PathInfo,
    /// Когда состояние менялось последний раз.
    changed: Instant,
}

pub struct State {
    pub started: SystemTime,
    /// В порядке `daemon.toml`.
    paths: Mutex<Vec<Entry>>,
}

/// Чем отличается новый список папок от прежнего.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Change {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub unchanged: Vec<String>,
}

fn new_entry(path: &str) -> Entry {
    Entry {
        info: PathInfo {
            path: path.to_string(),
            status: PathStatus::NotStarted,
            progress: None,
            error: None,
            last_ready_at: None,
            unread_files: None,
        },
        changed: Instant::now(),
    }
}

impl State {
    pub fn new() -> State {
        State {
            started: SystemTime::now(),
            paths: Mutex::new(Vec::new()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Entry>> {
        match self.paths.lock() {
            Ok(paths) => paths,
            Err(error) => error.into_inner(),
        }
    }

    /// Задаёт список папок. Состояние тех, что уже были, сохраняется.
    pub fn apply(&self, wanted: &[String]) -> Change {
        let mut paths = self.lock();
        let mut change = Change::default();
        let mut kept: Vec<Entry> = Vec::new();
        for path in wanted {
            let mut is_repeat = false;
            for entry in &kept {
                if entry.info.path == *path {
                    is_repeat = true;
                }
            }
            if is_repeat {
                continue;
            }
            let mut at = 0;
            while at < paths.len() && paths[at].info.path != *path {
                at += 1;
            }
            if at < paths.len() {
                kept.push(paths.remove(at));
                change.unchanged.push(path.clone());
            } else {
                kept.push(new_entry(path.as_str()));
                change.added.push(path.clone());
            }
        }
        for entry in paths.iter() {
            change.removed.push(entry.info.path.clone());
        }
        *paths = kept;
        change
    }

    /// Готова ли папка. Убранной из настроек состояние уже не нужно.
    pub fn is_ready(&self, path: &str) -> bool {
        for entry in self.lock().iter() {
            if entry.info.path == path {
                return entry.info.status == PathStatus::Ready;
            }
        }
        true
    }

    /// Меняет состояние папки. Убранная из настроек папка не возвращается. Вызывает это только
    /// поток самой папки: чужая запись осталась бы навсегда, если тот решит, что менять нечего.
    pub fn set_status(&self, path: &str, status: PathStatus) {
        let mut paths = self.lock();
        for entry in paths.iter_mut() {
            if entry.info.path == path {
                entry.info.status = status;
                entry.info.error = None;
                entry.changed = Instant::now();
                if status == PathStatus::Ready {
                    entry.info.progress = None;
                    entry.info.last_ready_at = Some(clock::rfc3339(SystemTime::now()));
                }
            }
        }
    }

    /// Ход работы. Вне построения и обработки изменений не меняется.
    pub fn set_progress(&self, path: &str, files_done: usize, files_total: usize) {
        let mut paths = self.lock();
        for entry in paths.iter_mut() {
            let status = entry.info.status;
            let is_working =
                status == PathStatus::InitialIndexing || status == PathStatus::ReindexingBatch;
            if entry.info.path == path && is_working {
                entry.info.progress = Some(Progress {
                    files_done,
                    files_total,
                });
                entry.changed = Instant::now();
            }
        }
    }

    /// То же: только из потока папки или вместо него, если он не запустился.
    pub fn set_error(&self, path: &str, message: &str) {
        let mut paths = self.lock();
        for entry in paths.iter_mut() {
            if entry.info.path == path {
                entry.info.status = PathStatus::Error;
                entry.info.progress = None;
                entry.info.error = Some(message.to_string());
                entry.changed = Instant::now();
            }
        }
    }

    /// Какие файлы папки не прочитаны; `None` — прочитаны все.
    pub fn set_unread(&self, path: &str, unread: Option<UnreadFiles>) {
        for entry in self.lock().iter_mut() {
            if entry.info.path == path && entry.info.unread_files != unread {
                entry.info.unread_files = unread.clone();
            }
        }
    }

    pub fn get(&self, path: &str) -> Option<PathInfo> {
        for entry in self.lock().iter() {
            if entry.info.path == path {
                return Some(entry.info.clone());
            }
        }
        None
    }

    pub fn all(&self) -> Vec<PathInfo> {
        let mut out = Vec::new();
        for entry in self.lock().iter() {
            out.push(entry.info.clone());
        }
        out
    }

    /// Отслеживаемая папка, которой принадлежит `input`: она сама или ближайший родитель.
    pub fn tracked(&self, input: &str) -> Option<String> {
        let paths = self.lock();
        let mut names = Vec::new();
        for entry in paths.iter() {
            names.push(entry.info.path.as_str());
        }
        match nearest(input, &names) {
            Some(at) => Some(paths[at].info.path.clone()),
            None => None,
        }
    }

    /// Строки журнала о папках, которые сейчас не готовы. Пусто — работать не над чем.
    pub fn pulse(&self) -> Vec<String> {
        let paths = self.lock();
        let mut ready = 0;
        let mut working = 0;
        let mut errors = 0;
        let mut waiting = 0;
        let mut lines = Vec::new();
        for entry in paths.iter() {
            match entry.info.status {
                PathStatus::Ready => {
                    ready += 1;
                    continue;
                }
                PathStatus::Error => errors += 1,
                PathStatus::NotStarted => waiting += 1,
                _ => working += 1,
            }
            if lines.len() < MAX_PULSE_LINES {
                lines.push(describe(entry));
            }
        }
        let pending = paths.len() - ready;
        if pending == 0 {
            return Vec::new();
        }
        let age = match self.started.elapsed() {
            Ok(time) => time.as_secs(),
            Err(_) => 0,
        };
        let mut out = vec![format!(
            "[состояние демона] запущен {} назад, память демона {}, папок {}: готовы {ready}, в работе {working}, ошибок {errors}, не начаты {waiting}",
            human::duration(age),
            human::memory(),
            paths.len()
        )];
        out.append(&mut lines);
        if pending > MAX_PULSE_LINES {
            out.push(format!(
                "[состояние демона] …и ещё {} папок не готовы (перечислены первые {MAX_PULSE_LINES})",
                pending - MAX_PULSE_LINES
            ));
        }
        out
    }
}

fn describe(entry: &Entry) -> String {
    let status = match entry.info.status {
        PathStatus::NotStarted => "не начата",
        PathStatus::InitialIndexing => "индексация при старте",
        PathStatus::Ready => "готова",
        PathStatus::ReindexingBatch => "обработка пакета изменений",
        PathStatus::ReindexingExtras => "досчёт надстройки после пачки",
        PathStatus::Error => "ошибка",
    };
    let mut line = format!("[состояние демона] {} — {status}", entry.info.path);
    if let Some(error) = &entry.info.error {
        line.push_str(format!(" ({error})").as_str());
    }
    if let Some(progress) = &entry.info.progress {
        if progress.files_done > 0 {
            line.push_str(
                format!(
                    ", {}/{} файлов ({:.1}%)",
                    progress.files_done,
                    progress.files_total,
                    progress.percent().unwrap_or(0.0)
                )
                .as_str(),
            );
        }
    }
    line.push_str(
        format!(
            ", в этом состоянии {}",
            human::duration(entry.changed.elapsed().as_secs())
        )
        .as_str(),
    );
    line
}

/// Ключ сравнения путей, как у оригинала: без `\\?\`, без хвостового разделителя,
/// без учёта регистра.
fn key(path: &str) -> String {
    let path = path.strip_prefix("\\\\?\\").unwrap_or(path);
    let path = path.replace('/', "\\");
    path.trim_end_matches('\\').to_lowercase()
}

/// Номер папки, которой принадлежит `input`: она сама или самый длинный из родителей.
pub fn nearest(input: &str, paths: &[&str]) -> Option<usize> {
    let mut at = 0;
    while at < paths.len() {
        if paths[at] == input {
            return Some(at);
        }
        at += 1;
    }
    let target = key(input);
    let mut found = None;
    let mut longest = 0;
    let mut at = 0;
    while at < paths.len() {
        let folder = key(paths[at]);
        if target == folder {
            return Some(at);
        }
        let is_inside = match target.strip_prefix(folder.as_str()) {
            Some(rest) => rest.starts_with('\\'),
            None => false,
        };
        if is_inside && paths[at].len() >= longest {
            found = Some(at);
            longest = paths[at].len();
        }
        at += 1;
    }
    found
}
