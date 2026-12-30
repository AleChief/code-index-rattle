//! Файл, слова от модели в котором не читаются, откладывается в сторону: новый занял бы его
//! место, а других таких слов может не быть.

use std::io;

fn place(file: &str, number: usize) -> String {
    format!("{file}.unread-{number}")
}

pub fn is_there(path: &str) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// Отложенный последним; `None` — таких нет.
pub fn last(file: &str) -> Option<String> {
    let mut last = None;
    let mut number = 1;
    while is_there(place(file, number).as_str()) {
        last = Some(place(file, number));
        number += 1;
    }
    last
}

/// Переименовывает `file` и возвращает новое имя. Отложенные раньше остаются как есть. Если
/// самого файла нет, отвечает последним отложенным.
///
/// Копия не годится: на испорченном диске файл может не читаться вовсе.
pub fn set(file: &str) -> io::Result<Option<String>> {
    if !is_there(file) {
        return Ok(last(file));
    }
    let mut number = 1;
    while is_there(place(file, number).as_str()) {
        number += 1;
    }
    let to = place(file, number);
    std::fs::rename(file, to.as_str())?;
    Ok(Some(to))
}
