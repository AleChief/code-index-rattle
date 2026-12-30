//! Чем файлы нового индекса отличаются от тех, по которым построены прежние данные.

use ci_base::index::Index;
use ci_bsl_base::SourceFile;
use ci_bsl_graph::own::{is_same_file, source_file};
use ci_bsl_graph::sources::{Need, is_module, is_source, need};
use ci_bsl_meta::paths;
use ci_bsl_store::Side;

/// Файл нового состояния.
#[derive(Clone, Copy)]
pub struct Place {
    /// Номер в индексе.
    pub at: usize,
    /// Номер среди прежних файлов; `None` — файл новый.
    pub old: Option<usize>,
}

#[derive(Default)]
pub struct Difference {
    /// Все файлы нового состояния, от которых зависят данные, по возрастанию пути.
    pub files: Vec<Place>,
    /// Номера в `files`: эти разбираются заново.
    pub changed: Vec<usize>,
    /// Номера прежних файлов, которых больше нет.
    pub removed: Vec<usize>,
    /// Изменилась выгрузка, а не только тексты модулей.
    pub is_config: bool,
    /// Изменилось в ней не только то, какие есть модули.
    pub is_xml: bool,
}

/// Влияет ли на метаданные то, что файл есть.
fn is_config_file(path: &str) -> bool {
    need(paths::file_name(path).unwrap_or("")) != Need::Nothing
}

/// Один ли у файлов вклад в метаданные. Из модуля туда попадает только путь.
fn is_same_config(old: &SourceFile, new: &SourceFile) -> bool {
    let path = new.path.as_str();
    !is_config_file(path) || (is_module(path) && old.marks == new.marks)
}

impl Difference {
    pub fn new(old: &[SourceFile], index: &Index) -> Difference {
        let mut out = Difference::default();
        let mut next = 0;
        for (at, info) in index.files.iter().enumerate() {
            if !is_source(info) {
                continue;
            }
            let path = info.path.as_str();
            while next < old.len() && old[next].path.as_str() < path {
                out.remove(old, next);
                next += 1;
            }
            let number = out.files.len();
            if next < old.len() && old[next].path == path {
                let new = source_file(index, at);
                if !is_same_file(&old[next], &new) {
                    out.changed.push(number);
                    if !is_same_config(&old[next], &new) {
                        out.note(path);
                    }
                }
                out.files.push(Place {
                    at,
                    old: Some(next),
                });
                next += 1;
            } else {
                out.changed.push(number);
                out.note(path);
                out.files.push(Place { at, old: None });
            }
        }
        while next < old.len() {
            out.remove(old, next);
            next += 1;
        }
        out
    }

    fn remove(&mut self, old: &[SourceFile], number: usize) {
        self.removed.push(number);
        self.note(old[number].path.as_str());
    }

    /// Файл появился, пропал или дал метаданным другое.
    fn note(&mut self, path: &str) {
        if is_config_file(path) {
            self.is_config = true;
            self.is_xml = self.is_xml || !is_module(path);
        }
    }

    /// Учитывает файлы не из индекса.
    pub fn add_sides(&mut self, old: &[Side], new: &[Side]) {
        let mut is_same = old.len() == new.len();
        for (a, b) in old.iter().zip(new) {
            is_same = is_same && a.path == b.path && a.size == b.size && a.hash == b.hash;
        }
        self.is_config = self.is_config || !is_same;
        self.is_xml = self.is_xml || !is_same;
    }

    /// Читает ли пересчёт файлы с диска: они могли измениться после индекса.
    pub fn reads_disk(&self, index: &Index) -> bool {
        self.is_config || self.reads_code(index)
    }

    /// То же, если таблицы выгрузки уже готовы: текста слишком больших модулей в индексе нет.
    pub fn reads_code(&self, index: &Index) -> bool {
        for number in &self.changed {
            if index.files[self.files[*number].at].oversize {
                return true;
            }
        }
        false
    }
}
