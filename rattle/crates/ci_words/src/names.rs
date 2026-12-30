//! Где стоит имя: функции, вызовы, переменные.
//!
//! Имена, равные без учёта регистра или формы Unicode, лежат под одним ключом (`name_key`),
//! и каждое написание помнит свои места. Место — номер файла и номер записи в нём.

use crate::bytes::{Read, Reader, put_number, put_size, put_text};
use crate::dictionary::{Dictionary, DictionaryWriter, checked};
use crate::pages::{PageWriter, Pages};
use crate::unicode::nfc;
use std::collections::HashMap;
use std::io;

/// Общий ключ всех написаний имени: у имён, которые равны в нижнем регистре или в NFC,
/// он один. Равенство ключей ничего не доказывает, написание сверяет вызывающий.
pub fn name_key(name: &str) -> String {
    nfc(name.to_lowercase().as_str())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Place {
    pub file: u32,
    pub item: u32,
}

/// Написание и его места по возрастанию.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Spelling {
    pub name: String,
    pub places: Vec<Place>,
}

#[derive(Default)]
struct List {
    bytes: Vec<u8>,
    count: usize,
    last: Place,
}

/// Собирает имена. Места одного имени подаются по возрастанию.
#[derive(Default)]
pub struct NamesWriter {
    lists: HashMap<String, List>,
}

struct Entry {
    key: String,
    name: String,
    list: List,
}

impl NamesWriter {
    pub fn add(&mut self, name: &str, at: Place) {
        if let Some(list) = self.lists.get_mut(name) {
            list.add(at);
            return;
        }
        let mut list = List::default();
        list.add(at);
        self.lists.insert(name.to_string(), list);
    }

    pub fn finish(self, pages: &mut PageWriter) -> io::Result<Dictionary> {
        let mut entries = Vec::with_capacity(self.lists.len());
        for (name, list) in self.lists {
            entries.push(Entry {
                key: name_key(name.as_str()),
                name,
                list,
            });
        }
        entries.sort_by(|a, b| a.key.cmp(&b.key).then(a.name.cmp(&b.name)));
        let mut out = DictionaryWriter::new(pages);
        let mut value = Vec::new();
        let mut at = 0;
        while at < entries.len() {
            let entry = &entries[at];
            put_text(&mut value, entry.name.as_str());
            put_size(&mut value, entry.list.count);
            put_size(&mut value, entry.list.bytes.len());
            value.extend_from_slice(&entry.list.bytes);
            at += 1;
            let is_last = match entries.get(at) {
                Some(next) => next.key != entry.key,
                None => true,
            };
            if is_last {
                out.add(pages, entry.key.as_str(), &value)?;
                value.clear();
            }
        }
        out.finish(pages)
    }
}

impl List {
    /// Номер файла — разница с прежним, номер записи — тоже, пока файл тот же.
    fn add(&mut self, at: Place) {
        if self.count > 0 && at.file == self.last.file {
            self.bytes.push(0);
            put_number(
                &mut self.bytes,
                at.item.saturating_sub(self.last.item) as u64,
            );
        } else {
            let step = at.file.saturating_sub(self.last.file) as u64;
            // Первый файл может быть нулевым, поэтому его номер сдвинут на единицу.
            let shift = if self.count == 0 { 1 } else { 0 };
            put_number(&mut self.bytes, step + shift);
            put_number(&mut self.bytes, at.item as u64);
        }
        self.count += 1;
        self.last = at;
    }
}

fn small(value: u64) -> Read<u32> {
    match u32::try_from(value) {
        Ok(value) => Ok(value),
        Err(_) => Err("слишком большое число"),
    }
}

fn read_places(bytes: &[u8], count: usize) -> Read<Vec<Place>> {
    let mut reader = Reader::new(bytes);
    let mut out = Vec::with_capacity(count);
    let mut last = Place::default();
    while out.len() < count {
        let step = small(reader.number()?)?;
        let item = small(reader.number()?)?;
        if step == 0 {
            if out.is_empty() {
                return Err("список мест повреждён");
            }
            last.item = last.item.saturating_add(item);
        } else {
            let shift = if out.is_empty() { 1 } else { 0 };
            last = Place {
                file: last.file.saturating_add(step - shift),
                item,
            };
        }
        out.push(last);
    }
    Ok(out)
}

/// Разбирает написания одного ключа и оставляет те, которые принял `accept`.
fn read_spellings(
    value: &[u8],
    accept: &dyn Fn(&str) -> bool,
    out: &mut Vec<Spelling>,
) -> Read<()> {
    let mut reader = Reader::new(value);
    while !reader.is_done() {
        let name = reader.text()?;
        let count = reader.size()?;
        let len = reader.size()?;
        let bytes = reader.take(len)?;
        if count > len {
            return Err("список длиннее данных");
        }
        if accept(name) {
            out.push(Spelling {
                name: name.to_string(),
                places: read_places(bytes, count)?,
            });
        }
    }
    Ok(())
}

/// Все написания с тем же ключом, что у `name`, по возрастанию байтов.
pub fn spellings(names: &Dictionary, pages: &Pages, name: &str) -> io::Result<Vec<Spelling>> {
    let mut out = Vec::new();
    if let Some(value) = names.find(pages, name_key(name).as_str())? {
        checked(read_spellings(&value, &|_| true, &mut out))?;
    }
    Ok(out)
}

/// Места ровно этого имени.
pub fn places(names: &Dictionary, pages: &Pages, name: &str) -> io::Result<Vec<Place>> {
    let mut out = Vec::new();
    if let Some(value) = names.find(pages, name_key(name).as_str())? {
        checked(read_spellings(&value, &|have| have == name, &mut out))?;
    }
    match out.pop() {
        Some(found) => Ok(found.places),
        None => Ok(Vec::new()),
    }
}

/// Написания, которые принял `accept`, среди имён, чей ключ начинается с `start`; порядок —
/// по ключу. Пустое `start` — весь словарь.
pub fn select(
    names: &Dictionary,
    pages: &Pages,
    start: &str,
    accept: &dyn Fn(&str) -> bool,
) -> io::Result<Vec<Spelling>> {
    let mut out = Vec::new();
    let values = names.with_prefix(pages, start)?;
    let mut at = 0;
    while at < values.len() {
        checked(read_spellings(values.get(at), accept, &mut out))?;
        at += 1;
    }
    Ok(out)
}
