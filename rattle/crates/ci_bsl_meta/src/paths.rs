//! Пути от корня репозитория как строки: разделитель `/`, корень — пустая
//! строка. Повторяет нужную часть `std::path::Path`.

use std::cmp::Ordering;

pub fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else if name.is_empty() {
        dir.to_string()
    } else if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// Папка, в которой лежит путь. У корня её нет.
pub fn parent(path: &str) -> Option<&str> {
    if path.is_empty() {
        return None;
    }
    match path.rfind('/') {
        Some(at) => Some(&path[..at]),
        None => Some(""),
    }
}

/// Последний сегмент пути; у корня его нет.
pub fn file_name(path: &str) -> Option<&str> {
    let name = match path.rfind('/') {
        Some(at) => &path[at + 1..],
        None => path,
    };
    if name.is_empty() { None } else { Some(name) }
}

/// Имя папки, в которой лежит путь.
pub fn parent_name(path: &str) -> Option<&str> {
    file_name(parent(path)?)
}

/// Место точки, отделяющей расширение. У `.gitignore` расширения нет.
fn dot_of(name: &str) -> Option<usize> {
    match name.rfind('.') {
        Some(0) => None,
        found => found,
    }
}

/// Имя файла без расширения.
pub fn stem(path: &str) -> Option<&str> {
    let name = file_name(path)?;
    match dot_of(name) {
        Some(at) => Some(&name[..at]),
        None => Some(name),
    }
}

pub fn extension(path: &str) -> Option<&str> {
    let name = file_name(path)?;
    let at = dot_of(name)?;
    Some(&name[at + 1..])
}

/// Путь без расширения последнего сегмента.
pub fn without_extension(path: &str) -> &str {
    let name = file_name(path).unwrap_or("");
    match dot_of(name) {
        Some(at) => &path[..path.len() - name.len() + at],
        None => path,
    }
}

/// Остаток пути внутри папки `dir`: пустой, если это она сама.
pub fn inside<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
    if dir.is_empty() {
        return Some(path);
    }
    let rest = path.strip_prefix(dir)?;
    if rest.is_empty() {
        return Some(rest);
    }
    rest.strip_prefix('/')
}

/// Сколько сегментов в пути.
pub fn depth(path: &str) -> usize {
    if path.is_empty() {
        return 0;
    }
    let mut count = 1usize;
    for byte in path.bytes() {
        if byte == b'/' {
            count += 1;
        }
    }
    count
}

/// Порядок путей по сегментам: `a/b` раньше `a-b`, как у `Path`.
pub fn compare(left: &str, right: &str) -> Ordering {
    let a = left.as_bytes();
    let b = right.as_bytes();
    let mut at = 0usize;
    while at < a.len() && at < b.len() {
        let (x, y) = (a[at], b[at]);
        if x != y {
            // Конец сегмента меньше любого символа имени.
            if x == b'/' {
                return Ordering::Less;
            }
            if y == b'/' {
                return Ordering::Greater;
            }
            return x.cmp(&y);
        }
        at += 1;
    }
    a.len().cmp(&b.len())
}
