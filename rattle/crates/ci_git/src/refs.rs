//! Ссылки: отдельные файлы, `packed-refs`, символические ссылки и журналы.

use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::MetadataExt;
use std::time::SystemTime;

use crate::clock::Clock;
use crate::oid::Oid;

const MAX_SYMREF: usize = 5;
const MAX_PACKED: u64 = 512 * 1024 * 1024;
const MAX_REFLOG: u64 = 256 * 1024 * 1024;
const MAX_FOLDERS: usize = 64;
/// Сколько папок обойти: ссылки на папки образуют петли, и путей тогда не счесть.
const MAX_VISITS: usize = 1_000_000;

pub struct Refs {
    git_dir: String,
    common_dir: String,
    packed: BTreeMap<String, Oid>,
    /// Каким был `packed-refs`, когда его читали.
    stamp: Option<Stamp>,
    /// До какого момента можно работать.
    pub clock: Clock,
}

/// По чему видно, что файл заменили.
#[derive(Clone, PartialEq)]
struct Stamp {
    /// Устройство и номер файла; `None` — файла нет.
    file: Option<(u64, u64)>,
    len: u64,
    changed: Option<SystemTime>,
}

fn stamp(path: &str) -> Stamp {
    match std::fs::metadata(path) {
        Ok(meta) => Stamp {
            file: Some((meta.dev(), meta.ino())),
            len: meta.len(),
            changed: meta.modified().ok(),
        },
        Err(_) => Stamp {
            file: None,
            len: 0,
            changed: None,
        },
    }
}

/// Содержимое одной ссылки без перехода по ней.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Raw {
    Direct(Oid),
    Symbolic(String),
    Missing,
    Broken,
}

/// Запись журнала ссылки.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEntry {
    pub old: Oid,
    pub new: Oid,
    pub time: u64,
    pub message: String,
}

impl Refs {
    pub fn new(git_dir: &str, common_dir: &str) -> Refs {
        Refs {
            git_dir: git_dir.to_string(),
            common_dir: common_dir.to_string(),
            packed: BTreeMap::new(),
            stamp: None,
            clock: Clock::default(),
        }
    }

    /// Файл ссылки или её журнала: часть ссылок своя у каждого рабочего дерева.
    fn path(&self, name: &str, folder: &str) -> String {
        // Общие ссылки (`main-worktree/refs/heads/main`) git под таким именем не находит.
        if let Some(rest) = name.strip_prefix("main-worktree/") {
            if is_own(rest) {
                return format!("{}/{folder}{rest}", self.common_dir);
            }
        }
        if let Some(rest) = name.strip_prefix("worktrees/") {
            if let Some((tree, rest)) = rest.split_once('/') {
                return format!("{}/worktrees/{tree}/{folder}{rest}", self.common_dir);
            }
        }
        if is_own(name) {
            return format!("{}/{folder}{name}", self.git_dir);
        }
        format!("{}/{folder}{name}", self.common_dir)
    }

    /// `git pack-refs` сначала пишет новый `packed-refs`, а потом удаляет отдельные файлы.
    /// Поэтому, не найдя файла ссылки, прежнему содержимому верить нельзя.
    fn packed(&mut self) -> &BTreeMap<String, Oid> {
        let path = format!("{}/packed-refs", self.common_dir);
        let found = stamp(&path);
        if self.stamp.as_ref() != Some(&found) {
            self.packed = read_packed(&path);
            self.stamp = Some(found);
        }
        &self.packed
    }

    fn packed_ref(&mut self, name: &str) -> Raw {
        match self.packed().get(name) {
            Some(oid) => Raw::Direct(*oid),
            None => Raw::Missing,
        }
    }

    pub fn raw(&mut self, name: &str) -> Raw {
        let path = self.path(name, "");
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(_) => return self.packed_ref(name),
        };
        if meta.file_type().is_symlink() {
            if let Ok(target) = std::fs::read_link(&path) {
                if let Some(target) = target.to_str() {
                    if target.starts_with("refs/") && is_valid_name(target) {
                        return Raw::Symbolic(target.to_string());
                    }
                }
            }
        }
        if meta.is_dir() {
            return self.packed_ref(name);
        }
        match crate::config::read_small(&path) {
            Some(raw) => parse_loose(&raw),
            // Файл могли удалить только что: тогда ссылка уже в `packed-refs`.
            None if std::fs::symlink_metadata(&path).is_err() => self.packed_ref(name),
            None => Raw::Broken,
        }
    }

    /// Дойти до объекта. Возвращает имя последней ссылки и объект.
    pub fn resolve(&mut self, name: &str) -> Option<(String, Oid)> {
        if !is_valid_name(name) {
            return None;
        }
        let mut current = name.to_string();
        for _ in 0..MAX_SYMREF {
            match self.raw(&current) {
                Raw::Direct(oid) => return Some((current, oid)),
                Raw::Symbolic(next) => {
                    if !is_valid_name(&next) {
                        return None;
                    }
                    current = next;
                }
                Raw::Missing | Raw::Broken => return None,
            }
        }
        None
    }

    pub fn exists(&mut self, name: &str) -> bool {
        self.resolve(name).is_some()
    }

    /// Полное имя текущей ветки; `None` — HEAD отсоединён.
    pub fn head_branch(&mut self) -> Option<String> {
        let mut current = "HEAD".to_string();
        for _ in 0..MAX_SYMREF {
            match self.raw(&current) {
                Raw::Symbolic(next) => current = next,
                Raw::Direct(_) | Raw::Missing | Raw::Broken => break,
            }
        }
        if current == "HEAD" {
            None
        } else {
            Some(current)
        }
    }

    /// Исправные ссылки, имя которых начинается с `prefix`, по возрастанию имён.
    pub fn list(&mut self, prefix: &str) -> Vec<(String, Oid)> {
        let mut out = Vec::new();
        for (name, oid) in self.list_all(prefix) {
            if let Some(oid) = oid {
                out.push((name, oid));
            }
        }
        out
    }

    /// То же вместе с повреждёнными: у них нет объекта.
    pub fn list_all(&mut self, prefix: &str) -> Vec<(String, Option<Oid>)> {
        let mut names = BTreeSet::new();
        for (name, _) in self.packed().range(prefix.to_string()..) {
            if !name.starts_with(prefix) {
                break;
            }
            names.insert(name.clone());
        }
        let folder = prefix.trim_end_matches('/').to_string();
        for root in [self.common_dir.clone(), self.git_dir.clone()] {
            let mut stack = vec![(folder.clone(), 0usize)];
            let mut left = MAX_VISITS;
            while let Some((name, depth)) = stack.pop() {
                // Ссылки на папки образуют петли: путей тогда не счесть.
                if self.clock.is_over() || left == 0 {
                    break;
                }
                left -= 1;
                for child in crate::odb::list_names(&format!("{root}/{name}")) {
                    let full = format!("{name}/{child}");
                    if crate::odb::is_dir(&format!("{root}/{full}")) {
                        if depth < MAX_FOLDERS {
                            stack.push((full, depth + 1));
                        }
                    } else if !child.ends_with(".lock") {
                        names.insert(full);
                    }
                }
            }
        }
        let mut out = Vec::new();
        for name in names.into_iter() {
            if self.clock.is_over() {
                break;
            }
            let oid = match self.resolve(&name) {
                Some((_, oid)) => Some(oid),
                None => None,
            };
            out.push((name, oid));
        }
        out
    }

    pub fn has_log(&self, name: &str) -> bool {
        crate::odb::is_file(&self.path(name, "logs/"))
    }

    /// Журнал ссылки, от старых записей к новым.
    pub fn log(&self, name: &str) -> Vec<LogEntry> {
        let path = self.path(name, "logs/");
        let mut out = Vec::new();
        if self.clock.is_over() {
            return out;
        }
        match std::fs::metadata(&path) {
            Ok(meta) if meta.is_file() && meta.len() <= MAX_REFLOG => {}
            _ => return out,
        }
        let raw = match std::fs::read(&path) {
            Ok(raw) => raw,
            Err(_) => return out,
        };
        for line in raw.split(|byte| *byte == b'\n') {
            if let Some(entry) = parse_log(line) {
                out.push(entry);
            }
        }
        out
    }
}

/// Своя ли ссылка у каждого рабочего дерева.
fn is_own(name: &str) -> bool {
    if name.starts_with("refs/worktree/")
        || name.starts_with("refs/bisect/")
        || name.starts_with("refs/rewritten/")
    {
        return true;
    }
    name.bytes()
        .all(|byte| byte.is_ascii_uppercase() || byte == b'-' || byte == b'_')
}

fn is_space(byte: u8) -> bool {
    byte == b' ' || byte == b'\t' || byte == b'\n' || byte == b'\r'
}

pub fn parse_loose(raw: &[u8]) -> Raw {
    let mut end = raw.len();
    while end > 0 && is_space(raw[end - 1]) {
        end -= 1;
    }
    let raw = &raw[..end];
    if let Some(rest) = raw.strip_prefix(b"ref:") {
        let mut start = 0;
        while start < rest.len() && is_space(rest[start]) {
            start += 1;
        }
        return match std::str::from_utf8(&rest[start..]) {
            Ok(name) => Raw::Symbolic(name.to_string()),
            Err(_) => Raw::Broken,
        };
    }
    if raw.len() < 40 || (raw.len() > 40 && !is_space(raw[40])) {
        return Raw::Broken;
    }
    match Oid::from_hex(&raw[..40]) {
        Some(oid) => Raw::Direct(oid),
        None => Raw::Broken,
    }
}

fn read_packed(path: &str) -> BTreeMap<String, Oid> {
    let mut out = BTreeMap::new();
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() && meta.len() <= MAX_PACKED => {}
        _ => return out,
    }
    let raw = match std::fs::read(path) {
        Ok(raw) => raw,
        Err(_) => return out,
    };
    for line in raw.split(|byte| *byte == b'\n') {
        // `#` — заголовок, `^` — объект, на который указывает тег из прошлой строки.
        if line.len() < 42 || line[0] == b'#' || line[0] == b'^' || line[40] != b' ' {
            continue;
        }
        let oid = match Oid::from_hex(&line[..40]) {
            Some(oid) => oid,
            None => continue,
        };
        if let Ok(name) = std::str::from_utf8(&line[41..]) {
            if is_valid_name(name) {
                out.insert(name.to_string(), oid);
            }
        }
    }
    out
}

fn parse_log(line: &[u8]) -> Option<LogEntry> {
    let old = Oid::from_hex(line.get(..40)?)?;
    let new = Oid::from_hex(line.get(41..81)?)?;
    if line[40] != b' ' || *line.get(81)? != b' ' {
        return None;
    }
    let close = line.iter().position(|byte| *byte == b'>')?;
    let mut at = close + 1;
    if *line.get(at)? != b' ' {
        return None;
    }
    at += 1;
    let mut time = 0u64;
    let start = at;
    while at < line.len() && line[at].is_ascii_digit() {
        time = time
            .checked_mul(10)?
            .checked_add((line[at] - b'0') as u64)?;
        at += 1;
    }
    if at == start || time == 0 {
        return None;
    }
    let message = match line.iter().position(|byte| *byte == b'\t') {
        Some(tab) => String::from_utf8_lossy(&line[tab + 1..]).to_string(),
        None => String::new(),
    };
    Some(LogEntry {
        old,
        new,
        time,
        message,
    })
}

/// Допустимо ли имя ссылки (имя из одной части тоже подходит).
pub fn is_valid_name(name: &str) -> bool {
    if name.is_empty() || name == "@" || name.ends_with('.') {
        return false;
    }
    for part in name.split('/') {
        if part.is_empty() || part.starts_with('.') || part.ends_with(".lock") {
            return false;
        }
        let bytes = part.as_bytes();
        for index in 0..bytes.len() {
            let byte = bytes[index];
            let previous = if index > 0 { bytes[index - 1] } else { 0 };
            let bad = byte < 33
                || byte == 127
                || matches!(byte, b':' | b'?' | b'[' | b'\\' | b'^' | b'~' | b'*')
                || (byte == b'.' && previous == b'.')
                || (byte == b'{' && previous == b'@');
            if bad {
                return false;
            }
        }
    }
    true
}
