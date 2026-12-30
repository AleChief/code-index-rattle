//! Правки, которых ещё нет в списке файлов.
//!
//! Список пишется вместе с индексом, а индекс целиком — только когда папка успокоится. До тех
//! пор всё новое лежит рядом, в файле изменений (`ci_daemon::changes`): без него хук считал бы
//! только что правленый или созданный файл отставшим и пропускал бы его мимо индекса.

use ci_base::segment::Segment;
use ci_index::file_list::{Listed, is_readable};
use ci_json::Json;
use std::fs::File;
use std::os::unix::fs::FileExt;

/// Отпечаток индекса — столько последних байтов его файла.
const PRINT: u64 = 32;

pub struct Recent {
    files: Segment,
    removed: Vec<String>,
}

/// Что изменения говорят о файле.
pub enum News {
    /// Ничего: верна запись в списке.
    Nothing,
    Changed(Listed),
    Removed,
}

impl Recent {
    /// `None` — изменений нет, они не читаются или относятся к другому индексу.
    pub fn open(index: &str) -> Option<Recent> {
        let files = ci_index::open(format!("{index}.changes").as_str()).ok()?;
        let header = Json::parse(files.note()).ok()?;
        if header.get("base")?.as_str()? != print_of(index)? {
            return None;
        }
        let mut removed = Vec::new();
        for path in header.get("removed")?.as_array()? {
            removed.push(path.as_str()?.to_string());
        }
        Some(Recent { files, removed })
    }

    pub fn about(&self, path: &str) -> News {
        let files = self.files.files();
        let mut low = 0;
        let mut high = files.len();
        while low < high {
            let middle = low + (high - low) / 2;
            let entry = &files[middle];
            if entry.path.as_str() == path {
                return News::Changed(Listed {
                    is_served: is_readable(entry),
                    mtime: entry.mtime,
                });
            }
            if entry.path.as_str() < path {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        if self.removed.iter().any(|name: &String| name == path) {
            return News::Removed;
        }
        News::Nothing
    }
}

fn print_of(index: &str) -> Option<String> {
    let file = File::open(index).ok()?;
    let start = file.metadata().ok()?.len().checked_sub(PRINT)?;
    let mut print = [0u8; PRINT as usize];
    file.read_exact_at(&mut print, start).ok()?;
    let mut text = String::new();
    for byte in print {
        text.push_str(format!("{byte:02x}").as_str());
    }
    Some(text)
}
