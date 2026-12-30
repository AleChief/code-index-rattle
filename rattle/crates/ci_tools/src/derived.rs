//! Пометки производных файлов: явная фраза «не редактировать» в шапке.

use crate::json::{count, object, set};
use ci_base::index::Index;
use ci_json::Json;
use std::collections::BTreeMap;
use std::path::{Component, Path};

/// Пометка файла, если он есть в индексе.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Derived(usize),
    Clean,
    Absent,
}

impl Status {
    fn of(index: &Index, path: &str) -> Status {
        match index.find(path) {
            Some(file) => match index.files[file].marks.derived_line {
                0 => Status::Clean,
                line => Status::Derived(line),
            },
            None => Status::Absent,
        }
    }

    fn to_json(self) -> Json {
        match self {
            Status::Derived(line) => object(vec![
                ("derived", Json::Bool(true)),
                ("header_line", count(line)),
            ]),
            Status::Clean => object(vec![("derived", Json::Bool(false))]),
            Status::Absent => object(vec![
                ("derived_status", Json::text("unknown")),
                ("derived_reason", Json::text("файла нет в индексе")),
            ]),
        }
    }
}

/// Пометки файлов одного ответа. Признаки записаны при индексации.
#[derive(Debug, Clone, Default)]
pub struct Notes {
    seen: BTreeMap<String, Status>,
}

impl Notes {
    pub fn of(index: &Index, paths: &[String]) -> Notes {
        let mut notes = Notes::default();
        for path in paths {
            if !notes.seen.contains_key(path) {
                notes
                    .seen
                    .insert(path.clone(), Status::of(index, path.as_str()));
            }
        }
        notes
    }

    /// Дописывает пометки в поля ответа.
    pub fn apply(&self, target: &mut Vec<(String, Json)>) {
        if self.seen.is_empty() {
            return;
        }
        let mut notes = Vec::new();
        let mut derived: Vec<String> = Vec::new();
        for (path, status) in &self.seen {
            notes.push((path.clone(), status.to_json()));
            if let Status::Derived(_) = status {
                derived.push(path.clone());
            }
        }
        set(target, "file_annotations", Json::Object(notes));
        if !derived.is_empty() {
            let hint = format!(
                "Файлы помечены как ПРОИЗВОДНЫЕ (явная фраза в шапке — «не редактировать»/\
                 DO NOT EDIT/auto-generated): {}. Правки в них будут потеряны при перегенерации.",
                derived.join(", ")
            );
            set(target, "file_annotations_hint", Json::text(hint.as_str()));
        }
    }
}

/// Лежит ли путь внутри корня: без `..`, корня и диска. Ссылки не проверяются.
pub fn stays_inside(path: &str) -> bool {
    for part in Path::new(path).components() {
        match part {
            Component::Normal(_) => {}
            _ => return false,
        }
    }
    true
}

/// Отмечает файлы ответа, которых уже нет на диске.
pub fn mark_missing(target: &mut Vec<(String, Json)>, index: &Index, paths: &[String]) {
    let root = Path::new(index.root.as_str());
    if index.root.is_empty() || !root.is_dir() {
        return;
    }
    let mut checked = 0;
    for path in paths {
        if checked == 100 {
            break;
        }
        checked += 1;
        if !stays_inside(path.as_str()) {
            continue;
        }
        let gone = match root.join(path.as_str()).try_exists() {
            Ok(exists) => !exists,
            Err(_) => false,
        };
        if gone {
            note_missing(target, path.as_str());
        }
    }
}

fn note_missing(target: &mut Vec<(String, Json)>, path: &str) {
    let mut notes = Vec::new();
    for (key, value) in target.iter() {
        if key == "file_annotations" {
            if let Json::Object(fields) = value {
                notes = fields.clone();
            }
        }
    }
    let mut note = Vec::new();
    for (key, value) in &notes {
        if key == path {
            if let Json::Object(fields) = value {
                note = fields.clone();
            }
        }
    }
    set(&mut note, "missing_on_disk", Json::Bool(true));
    set(&mut notes, path, Json::Object(note));
    set(target, "file_annotations", Json::Object(notes));
}
