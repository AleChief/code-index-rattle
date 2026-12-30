//! Журнал: stderr и, у долгих программ, файл рядом с `daemon.toml`.
//!
//! Файл больше 10 МБ переименовывается в `.1`, прежний `.1` — в `.2`, и так до `.3`.

use crate::clock;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::sync::Mutex;
use std::time::SystemTime;

pub const DEFAULT_LEVEL: &str = "info";
const MAX_BYTES: u64 = 10 * 1024 * 1024;
const KEPT_FILES: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Error,
    Warn,
    Info,
    Debug,
}

/// Файл журнала. Потерянная строка лучше остановленной программы, поэтому ошибки
/// записи не сообщаются.
///
/// Файл открывается на каждую строку: открытый файл Rattle не даёт держать в `static`.
pub struct Journal {
    path: String,
    max_bytes: u64,
}

fn appended(path: &str) -> io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

impl Journal {
    pub fn open(path: &str, max_bytes: u64) -> io::Result<Journal> {
        appended(path)?;
        Ok(Journal {
            path: path.to_string(),
            max_bytes,
        })
    }

    pub fn write(&mut self, line: &str) {
        if self.is_full(line) {
            self.rotate_if_full(line);
        }
        if let Ok(mut file) = appended(self.path.as_str()) {
            let _ = file.write_all(line.as_bytes());
        }
    }

    /// Размер каждый раз берётся с диска: в тот же файл пишут и другие процессы, и кто-то из
    /// них мог его уже сдвинуть.
    fn is_full(&self, line: &str) -> bool {
        let written = match std::fs::metadata(self.path.as_str()) {
            Ok(metadata) => metadata.len(),
            Err(_) => 0,
        };
        written > 0 && written + line.len() as u64 > self.max_bytes
    }

    /// Сдвигают по одному: лишний сдвиг вытолкнул бы старые записи.
    fn rotate_if_full(&mut self, line: &str) {
        // Без блокировки журнал тоже работает: в худшем случае лишний сдвиг.
        let guard = appended(format!("{}.lock", self.path).as_str());
        if let Ok(guard) = &guard {
            let _ = guard.lock();
        }
        if self.is_full(line) {
            self.rotate();
        }
    }

    fn rotate(&mut self) {
        let mut number = KEPT_FILES;
        while number > 1 {
            let _ = std::fs::rename(
                format!("{}.{}", self.path, number - 1),
                format!("{}.{number}", self.path),
            );
            number -= 1;
        }
        let _ = std::fs::rename(self.path.as_str(), format!("{}.1", self.path));
    }
}

struct Setup {
    level: Level,
    journal: Option<Journal>,
}

static SETUP: Mutex<Setup> = Mutex::new(Setup {
    level: Level::Info,
    journal: None,
});

/// `RUST_LOG` сильнее настройки, как и в оригинале. Незнакомое слово — обычный уровень.
fn level_of(setting: &str) -> Level {
    let word = match std::env::var("RUST_LOG") {
        Ok(value) if !value.trim().is_empty() => value,
        _ => setting.to_string(),
    };
    match word.trim().to_lowercase().as_str() {
        "error" => Level::Error,
        "warn" => Level::Warn,
        "debug" | "trace" => Level::Debug,
        _ => Level::Info,
    }
}

/// Задаёт уровень и файл журнала. Без вызова журнал идёт только в stderr.
///
/// # Ошибки
///
/// Файл не открылся. Журнал всё равно работает, но только в stderr.
pub fn start(file: Option<&str>, level: &str) -> Result<(), String> {
    let mut failure = None;
    let journal = match file {
        Some(path) => match Journal::open(path, MAX_BYTES) {
            Ok(journal) => Some(journal),
            Err(error) => {
                failure = Some(format!(
                    "не удалось открыть файл журнала {path}: {error} — вывод только в stderr"
                ));
                None
            }
        },
        None => None,
    };
    let mut setup = match SETUP.lock() {
        Ok(setup) => setup,
        Err(error) => error.into_inner(),
    };
    setup.level = level_of(level);
    setup.journal = journal;
    match failure {
        Some(message) => Err(message),
        None => Ok(()),
    }
}

fn write(level: Level, name: &str, message: String) {
    let mut setup = match SETUP.lock() {
        Ok(setup) => setup,
        Err(error) => error.into_inner(),
    };
    if level > setup.level {
        return;
    }
    let line = format!("{} {name} {message}\n", clock::journal(SystemTime::now()));
    // `eprintln!` паниковал бы на закрытом stderr и остановил программу.
    let _ = io::stderr().lock().write_all(line.as_bytes());
    if let Some(journal) = &mut setup.journal {
        journal.write(line.as_str());
    }
}

pub fn error(message: String) {
    write(Level::Error, "ERROR", message);
}

pub fn warn(message: String) {
    write(Level::Warn, " WARN", message);
}

pub fn info(message: String) {
    write(Level::Info, " INFO", message);
}

pub fn debug(message: String) {
    write(Level::Debug, "DEBUG", message);
}
