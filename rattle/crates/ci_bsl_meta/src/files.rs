//! Чтение репозитория: каталоги, тексты в кодировках выгрузки, обход дерева.

use crate::{exclude, paths};
use ci_bsl_base::nfc::nfc;
use std::collections::{BTreeMap, HashMap};
use std::io::{self, Read};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::UNIX_EPOCH;

/// Запись каталога. Символическая ссылка — ни папка, ни файл, как в обходе оригинала.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    pub is_file: bool,
}

/// Чем было место на диске. Ссылки раскрыты.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Place {
    /// Ничего нет или лежит то, что читать нельзя: канал, устройство.
    Missing,
    /// Время — наносекунды Unix.
    Folder(u64),
    /// Размер и время.
    File(u64, u64),
}

/// Что запомнил репозиторий о чтении.
#[derive(Default)]
struct Notes {
    /// Папка → заходит ли в неё обход.
    walked: HashMap<String, bool>,
    /// Места, которых обход не видит, какими они были при первом обращении.
    visits: BTreeMap<String, Place>,
}

/// Репозиторий: корень на диске и исключённые из обхода каталоги.
/// Все пути в методах — от корня.
///
/// Обход не заходит в исключённые папки и по ссылкам, а разбор читает и оттуда: путь он
/// берёт из описаний. Все такие места запоминаются, и по ним видно, что данные устарели.
/// Поэтому разбор обращается к диску только через этот тип. Копии помнят общее.
#[derive(Clone)]
pub struct Repo {
    pub root: String,
    /// `exclude_dirs` из `.code-index/config.json`.
    excluded: Vec<String>,
    notes: Arc<Mutex<Notes>>,
}

impl Repo {
    /// Нечитаемый `config.json` фильтр не отменяет: действует встроенный список.
    pub fn open(root: &str) -> Repo {
        let mut repo = Repo {
            root: root.to_string(),
            excluded: Vec::new(),
            notes: Arc::new(Mutex::new(Notes::default())),
        };
        let config = repo.full(".code-index/config.json");
        // Чтение канала на месте файла ждало бы вечно.
        if std::fs::metadata(config.as_str()).is_ok_and(|meta| meta.is_file()) {
            if let Ok(text) = std::fs::read_to_string(config.as_str()) {
                repo.excluded = exclude::own_list(text.as_str());
            }
        }
        repo
    }

    fn notes(&self) -> MutexGuard<'_, Notes> {
        match self.notes.lock() {
            Ok(notes) => notes,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    /// Лежит ли место там, куда обход не заходит. Сама ссылка на папку обходу видна.
    pub fn is_outside(&self, path: &str) -> bool {
        self.is_beyond(path, &mut self.notes().walked)
    }

    fn is_beyond(&self, path: &str, walked: &mut HashMap<String, bool>) -> bool {
        if self.is_excluded(paths::file_name(path).unwrap_or("")) {
            return true;
        }
        // Папки, о которых ещё неизвестно, от ближней к дальней.
        let mut unknown: Vec<&str> = Vec::new();
        let mut is_walked = true;
        let mut dir = paths::parent(path).unwrap_or("");
        while !dir.is_empty() {
            if let Some(known) = walked.get(dir) {
                is_walked = *known;
                break;
            }
            unknown.push(dir);
            dir = paths::parent(dir).unwrap_or("");
        }
        while let Some(dir) = unknown.pop() {
            is_walked = is_walked
                && !self.is_excluded(paths::file_name(dir).unwrap_or(""))
                && !self.is_link(dir);
            walked.insert(dir.to_string(), is_walked);
        }
        !is_walked
    }

    fn is_link(&self, path: &str) -> bool {
        match std::fs::symlink_metadata(self.full(path).as_str()) {
            Ok(meta) => meta.file_type().is_symlink(),
            Err(_) => false,
        }
    }

    /// Отмечает обращение к месту, которого обход не видит.
    fn visit(&self, path: &str) {
        let mut notes = self.notes();
        if self.is_beyond(path, &mut notes.walked) && !notes.visits.contains_key(path) {
            let place = self.look(path);
            notes.visits.insert(path.to_string(), place);
        }
    }

    /// Места, где обход не был, а разбор был, по возрастанию пути.
    pub fn visits(&self) -> Vec<(String, Place)> {
        let mut out: Vec<(String, Place)> = Vec::new();
        for (path, place) in &self.notes().visits {
            out.push((path.clone(), *place));
        }
        out
    }

    /// Что сейчас лежит по этому пути.
    pub fn look(&self, path: &str) -> Place {
        let meta = match std::fs::metadata(self.full(path).as_str()) {
            Ok(meta) => meta,
            Err(_) => return Place::Missing,
        };
        let time = match meta.modified() {
            Ok(time) => match time.duration_since(UNIX_EPOCH) {
                Ok(passed) => u64::try_from(passed.as_nanos()).unwrap_or(0),
                Err(_) => 0,
            },
            Err(_) => 0,
        };
        if meta.is_dir() {
            Place::Folder(time)
        } else if meta.is_file() {
            Place::File(meta.len(), time)
        } else {
            Place::Missing
        }
    }

    /// Путь для системы.
    pub fn full(&self, path: &str) -> String {
        if path.is_empty() {
            self.root.clone()
        } else {
            paths::join(self.root.as_str(), path)
        }
    }

    pub fn is_excluded(&self, name: &str) -> bool {
        if exclude::is_built_in(name) {
            return true;
        }
        for own in &self.excluded {
            if own.as_str() == name {
                return true;
            }
        }
        false
    }

    pub fn is_file(&self, path: &str) -> bool {
        self.visit(path);
        match std::fs::metadata(self.full(path).as_str()) {
            Ok(meta) => meta.is_file(),
            Err(_) => false,
        }
    }

    pub fn is_dir(&self, path: &str) -> bool {
        self.visit(path);
        match std::fs::metadata(self.full(path).as_str()) {
            Ok(meta) => meta.is_dir(),
            Err(_) => false,
        }
    }

    pub fn exists(&self, path: &str) -> bool {
        self.visit(path);
        std::fs::metadata(self.full(path).as_str()).is_ok()
    }

    pub fn size(&self, path: &str) -> Option<u64> {
        self.visit(path);
        match std::fs::metadata(self.full(path).as_str()) {
            Ok(meta) => Some(meta.len()),
            Err(_) => None,
        }
    }

    /// Текст файла или причина отказа без пути: она попадает в `parse_issues`.
    pub fn read(&self, path: &str) -> Result<String, String> {
        decode_text(&self.bytes(path)?)
    }

    /// Файл целиком, как он лежит на диске.
    pub fn bytes(&self, path: &str) -> Result<Vec<u8>, String> {
        self.visit(path);
        match std::fs::read(self.full(path).as_str()) {
            Ok(bytes) => Ok(bytes),
            Err(error) => Err(error.to_string()),
        }
    }

    /// Первые `limit` байтов файла; пусто, если он не читается.
    pub fn head(&self, path: &str, limit: usize) -> Vec<u8> {
        self.visit(path);
        let mut bytes = vec![0u8; limit];
        let mut filled = 0usize;
        if let Ok(mut file) = std::fs::File::open(self.full(path).as_str()) {
            while filled < limit {
                match file.read(&mut bytes[filled..]) {
                    Ok(0) => break,
                    Ok(count) => filled += count,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => return Vec::new(),
                }
            }
        }
        bytes.truncate(filled);
        bytes
    }

    /// Содержимое каталога по возрастанию имён. Оригинал берёт порядок файловой
    /// системы; здесь он закреплён, чтобы индекс не зависел от машины.
    pub fn list(&self, path: &str) -> io::Result<Vec<Entry>> {
        self.visit(path);
        self.entries(path)
    }

    /// То же для обхода: он в чужие места не заходит, и отмечать ему нечего.
    pub fn entries(&self, path: &str) -> io::Result<Vec<Entry>> {
        let mut entries: Vec<Entry> = Vec::new();
        for entry in std::fs::read_dir(self.full(path).as_str())? {
            let entry = match entry {
                Ok(entry) => entry,
                Err(_) => continue,
            };
            let kind = match entry.file_type() {
                Ok(kind) => kind,
                Err(_) => continue,
            };
            let raw = entry.file_name();
            if let Some(name) = raw.to_str() {
                entries.push(Entry {
                    name: name.to_string(),
                    is_dir: kind.is_dir(),
                    is_file: kind.is_file(),
                });
            }
        }
        entries.sort_by(|a: &Entry, b: &Entry| a.name.as_bytes().cmp(b.name.as_bytes()));
        Ok(entries)
    }

    /// Обычные файлы под папкой `start` в порядке обхода в глубину. `prune` —
    /// не заходить внутрь выгрузок: так ищут только `Configuration.xml`.
    pub fn walk(&self, start: &str, prune: bool) -> Vec<String> {
        let mut files: Vec<String> = Vec::new();
        // Записи, до которых обход ещё не дошёл; следующая — последняя.
        let mut pending: Vec<(String, bool)> = vec![(start.to_string(), true)];
        while let Some((path, is_dir)) = pending.pop() {
            if !is_dir {
                files.push(path);
                continue;
            }
            let entries = match self.entries(path.as_str()) {
                Ok(entries) => entries,
                Err(_) => continue,
            };
            if start.is_empty() {
                self.notes().walked.insert(path.clone(), true);
            }
            let area = prune && self.is_area(path.as_str());
            for entry in entries.iter().rev() {
                let name = entry.name.as_str();
                let skipped = entry.is_dir
                    && (self.is_excluded(name) || (area && crate::common::is_dump_folder(name)));
                if (entry.is_dir && !skipped) || entry.is_file {
                    pending.push((paths::join(path.as_str(), name), entry.is_dir));
                }
            }
        }
        files
    }

    /// Папка — корень выгрузки Конфигуратора или проекта EDT.
    fn is_area(&self, path: &str) -> bool {
        self.is_file(paths::join(path, "Configuration.xml").as_str())
            || self.is_file(paths::join(path, "Configuration/Configuration.mdo").as_str())
    }

    /// Путь как он записан на диске: имя могло сохраниться в другой форме
    /// Unicode. Когда равнозначных имён несколько, выбирать нельзя.
    pub fn equivalent(&self, path: &str) -> Option<String> {
        if self.exists(path) {
            return Some(path.to_string());
        }
        let wanted = nfc(paths::file_name(path)?);
        let dir = paths::parent(path)?;
        let mut found: Option<String> = None;
        for entry in self.list(dir).ok()? {
            if nfc(entry.name.as_str()) == wanted {
                if found.is_some() {
                    return None;
                }
                found = Some(paths::join(dir, entry.name.as_str()));
            }
        }
        found
    }
}

fn decode_utf16(body: &[u8], big: bool, name: &str) -> Result<String, String> {
    if body.len() % 2 != 0 {
        return Err(format!("{name}: нечётное число байтов, файл оборван"));
    }
    let mut units: Vec<u16> = Vec::with_capacity(body.len() / 2);
    let mut at = 0usize;
    while at + 1 < body.len() {
        let first = body[at] as u16;
        let second = body[at + 1] as u16;
        units.push(if big {
            first * 256 + second
        } else {
            second * 256 + first
        });
        at += 2;
    }
    match String::from_utf16(&units) {
        Ok(text) => Ok(text),
        Err(error) => Err(format!("{name}: {error}")),
    }
}

/// Текст файла выгрузки по метке порядка байтов: UTF-8 с меткой и без, UTF-16LE
/// и UTF-16BE с меткой. Метка в текст не попадает.
pub fn decode_text(bytes: &[u8]) -> Result<String, String> {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return match std::str::from_utf8(&bytes[3..]) {
            Ok(text) => Ok(text.to_string()),
            Err(error) => Err(format!("UTF-8: {error}")),
        };
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return decode_utf16(&bytes[2..], false, "UTF-16LE");
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return decode_utf16(&bytes[2..], true, "UTF-16BE");
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => Ok(text.to_string()),
        Err(error) => Err(format!("не UTF-8 и нет метки UTF-16: {error}")),
    }
}
