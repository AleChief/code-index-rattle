//! Пути: абсолютная запись, вложенность, пустота каталога.

use std::fs::{File, TryLockError};
use std::path::Path;

/// Абсолютный путь без обращения к диску, как `std::path::absolute`: `..` остаётся.
pub fn absolute(path: &str) -> Result<String, String> {
    if path.is_empty() {
        return Err("cannot make an empty path absolute".to_string());
    }
    let mut out = String::new();
    if !path.starts_with('/') {
        match std::env::current_dir() {
            Ok(folder) => match folder.to_str() {
                Some(folder) => out.push_str(folder.trim_end_matches('/')),
                None => return Err("текущий каталог не в UTF-8".to_string()),
            },
            Err(error) => return Err(error.to_string()),
        }
    }
    for part in path.split('/') {
        if !part.is_empty() && part != "." {
            out.push('/');
            out.push_str(part);
        }
    }
    if out.is_empty() || (path.ends_with('/') && !out.ends_with('/')) {
        out.push('/');
    }
    Ok(out)
}

/// Настоящий путь: ссылки раскрыты, `..` отсчитано так же, как его отсчитает система, то
/// есть от цели ссылки. Чего на диске ещё нет, дописывается как есть.
pub fn normalized(path: &str) -> Result<String, String> {
    let absolute = absolute(path)?;
    let mut out = "/".to_string();
    for part in absolute.split('/') {
        match part {
            "" => continue,
            ".." => out = parent(out.as_str()).to_string(),
            _ => out = join(out.as_str(), part),
        }
        if Path::new(out.as_str()).exists() {
            out = real(out.as_str())?;
        }
    }
    Ok(out)
}

pub fn real(path: &str) -> Result<String, String> {
    match std::fs::canonicalize(path) {
        Ok(real) => match real.to_str() {
            Some(real) => Ok(real.to_string()),
            None => Err(format!("{path}: путь не в UTF-8")),
        },
        Err(error) => Err(error.to_string()),
    }
}

/// Лежит ли `path` в `folder` или совпадает с ней.
pub fn is_inside(path: &str, folder: &str) -> bool {
    match path.strip_prefix(folder) {
        Some(rest) => rest.is_empty() || rest.starts_with('/') || folder.ends_with('/'),
        None => false,
    }
}

pub fn join(folder: &str, name: &str) -> String {
    if folder.ends_with('/') {
        format!("{folder}{name}")
    } else {
        format!("{folder}/{name}")
    }
}

/// Создаёт папку, которой ещё нет; родителей — если нужно.
pub fn make_new(path: &str) -> Result<(), String> {
    let place = normalized(path)?;
    let made = match std::fs::create_dir_all(parent(place.as_str())) {
        Ok(()) => std::fs::create_dir(place.as_str()),
        Err(error) => Err(error),
    };
    made.map_err(|error: std::io::Error| format!("{path}: {error}"))
}

/// Занимает пустую папку: пока файл не закрыт, другой запуск её не возьмёт.
pub fn hold_empty(path: &str) -> Result<File, String> {
    let folder = match File::open(path) {
        Ok(folder) => folder,
        Err(error) => return Err(format!("{path}: {error}")),
    };
    // Бывают файловые системы без блокировок: там остаётся только проверка, что папка пуста.
    if let Err(TryLockError::WouldBlock) = folder.try_lock() {
        return Err(format!("каталог {path} занят другим запуском"));
    }
    ensure_empty(path)?;
    Ok(folder)
}

/// `true` — каталог есть и пуст, `false` — его нет.
pub fn ensure_empty(path: &str) -> Result<bool, String> {
    if !Path::new(path).exists() {
        return Ok(false);
    }
    let occupied = || Err(format!("каталог {path} существует и не пуст"));
    if !Path::new(path).is_dir() {
        return occupied();
    }
    match std::fs::read_dir(path) {
        Ok(mut entries) => {
            if entries.next().is_some() {
                occupied()
            } else {
                Ok(true)
            }
        }
        Err(error) => Err(error.to_string()),
    }
}

/// Убирает всё, что лежит в папке. Сама она остаётся: это может быть и ссылка на папку.
pub fn empty(path: &str) -> std::io::Result<()> {
    for entry in std::fs::read_dir(path)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            std::fs::remove_dir_all(entry.path())?;
        } else {
            std::fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

/// Последняя часть пути.
pub fn file_name(path: &str) -> &str {
    let path = path.trim_end_matches('/');
    match path.rfind('/') {
        Some(at) => &path[at + 1..],
        None => path,
    }
}

pub fn parent(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) => "/",
        Some(at) => &path[..at],
        None => ".",
    }
}
