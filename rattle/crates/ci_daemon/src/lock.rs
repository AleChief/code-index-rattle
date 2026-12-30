//! Блокировки: один демон на папку состояния и один писатель на индекс.
//!
//! Владение подтверждает блокировка ОС на `<pid-файл>.lck`, а не живость PID: система
//! повторно выдаёт номера процессов. Сам PID-файл — только сведения для людей и для
//! `ci_guard`, который по нему узнаёт, что репозиторий обслуживается.

use ci_base::paths::{INDEX_DIR, LOCK_FILE, data_dir, data_file, repo_file};
use std::fmt;
use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::time::Duration;

/// Сколько раз пробовать, если блокировка занята: `ci_guard` держит её на время своей
/// проверки, а новый владелец мог ещё не успеть записать PID.
const ATTEMPTS: usize = 5;
const PAUSE: Duration = Duration::from_millis(20);

/// Блокировка держится, пока открыт файл, и сама снимается с концом процесса.
#[derive(Debug)]
pub struct Lock {
    pid_file: String,
    file: File,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LockError {
    /// Место занял живой процесс.
    Busy {
        who: String,
        /// `None` — PID прочитать не удалось.
        pid: Option<u32>,
        pid_file: String,
    },
    Failed(String),
}

impl fmt::Display for LockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LockError::Busy {
                who,
                pid: Some(pid),
                pid_file,
            } => write!(f, "{who} уже запущен (PID {pid}). PID-файл: {pid_file}"),
            LockError::Busy {
                who,
                pid: None,
                pid_file,
            } => write!(
                f,
                "{who} уже запущен (PID не прочитан). PID-файл: {pid_file}"
            ),
            LockError::Failed(message) => f.write_str(message.as_str()),
        }
    }
}

pub fn acquire(pid_file: &str, who: &str) -> Result<Lock, LockError> {
    let path = format!("{pid_file}.lck");
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    let file = match options.open(path.as_str()) {
        Ok(file) => file,
        Err(error) => {
            return Err(LockError::Failed(format!(
                "Не удалось открыть файл блокировки {path}: {error}"
            )));
        }
    };
    let mut attempt = 1;
    loop {
        match file.try_lock() {
            Ok(()) => break,
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(error)) => {
                return Err(LockError::Failed(format!(
                    "Не удалось заблокировать {path}: {error}"
                )));
            }
        }
        if attempt == ATTEMPTS {
            return Err(LockError::Busy {
                who: who.to_string(),
                pid: read_pid(pid_file),
                pid_file: pid_file.to_string(),
            });
        }
        attempt += 1;
        std::thread::sleep(PAUSE);
    }
    // Блокировка наша, значит прежний PID, если он остался, устарел.
    if let Err(error) = std::fs::write(pid_file, std::process::id().to_string()) {
        return Err(LockError::Failed(format!("{pid_file}: {error}")));
    }
    // Остатки оборванных записей лежат рядом с блокировкой.
    if let Some(folder) = std::path::Path::new(pid_file).parent() {
        ci_index::remove_leftovers(folder);
    }
    Ok(Lock {
        pid_file: pid_file.to_string(),
        file,
    })
}

/// Право писать индекс репозитория. Создаёт папку индекса, если её нет, но не сам репозиторий.
pub fn acquire_index(root: &str) -> Result<Lock, LockError> {
    if data_dir().is_some() {
        // Папка индексов вне репозитория: сам репозиторий должен быть, но писать в него нельзя.
        if !std::path::Path::new(root).is_dir() {
            return Err(LockError::Failed(format!("Нет папки {root}")));
        }
        let folder = data_file(root, "");
        if let Err(error) = std::fs::create_dir_all(folder.as_str()) {
            return Err(LockError::Failed(format!("Создание {folder}: {error}")));
        }
    } else {
        match std::fs::create_dir(repo_file(root, "")) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => {
                return Err(LockError::Failed(format!("Создание {INDEX_DIR}/: {error}")));
            }
            _ => {}
        }
    }
    acquire(data_file(root, LOCK_FILE).as_str(), "Индексация пути")
}

/// Закончился ли владелец: блокировка снимается вместе с его процессом. Файла блокировки нет или
/// его не открыть — неизвестно, и ответ `false`. Блокировка общая: проверки, которые идут
/// одновременно, не мешают друг другу. Новому владельцу она мешает на миг, `acquire` повторит.
pub fn is_abandoned(pid_file: &str) -> bool {
    match File::open(format!("{pid_file}.lck")) {
        Ok(file) => file.try_lock_shared().is_ok(),
        Err(_) => false,
    }
}

pub fn read_pid(pid_file: &str) -> Option<u32> {
    match std::fs::read_to_string(pid_file) {
        Ok(text) => text.trim().parse::<u32>().ok(),
        Err(_) => None,
    }
}

impl Lock {
    /// На месте ли заблокированный файл. Нет — папку удалили или заменили другой, и блокировка
    /// ничего в ней не защищает.
    pub fn is_in_place(&self) -> bool {
        let Ok(held) = self.file.metadata() else {
            return true;
        };
        match std::fs::metadata(format!("{}.lck", self.pid_file)) {
            Ok(found) => found.dev() == held.dev() && found.ino() == held.ino(),
            // Прочие ошибки проходят сами: сетевая папка вернётся с тем же файлом.
            Err(error) => {
                error.kind() != io::ErrorKind::NotFound
                    && error.kind() != io::ErrorKind::NotADirectory
            }
        }
    }

    /// Убирает PID, пока блокировка ещё наша, и освобождает её.
    pub fn release(self) {
        if self.is_in_place() {
            let _ = std::fs::remove_file(self.pid_file.as_str());
        }
        drop(self.file);
    }
}
