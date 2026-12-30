//! Списки номеров строк по ключу: ключ — в словаре, номера — разностями по возрастанию.

use ci_words::bytes::{Read, Reader, put_number};
use ci_words::dictionary::{Dictionary, DictionaryWriter, checked};
use ci_words::pages::{PageWriter, Pages};
use std::io;

#[derive(Default)]
struct List {
    bytes: Vec<u8>,
    /// Последняя строка, считая с единицы.
    last: u32,
}

/// Списки для записи. Ключам номера даёт хозяин.
#[derive(Default)]
pub struct ListsWriter {
    lists: Vec<List>,
}

impl ListsWriter {
    /// Номер нового пустого списка.
    pub fn start(&mut self) -> usize {
        self.lists.push(List::default());
        self.lists.len() - 1
    }

    /// Строки добавляются по возрастанию; повтор последней ничего не меняет.
    pub fn add(&mut self, list: usize, row: u32) {
        let list = &mut self.lists[list];
        if row + 1 > list.last {
            put_number(&mut list.bytes, (row + 1 - list.last) as u64);
            list.last = row + 1;
        }
    }

    /// `keys` — ключ и номер его списка, каждый ключ один раз.
    pub fn finish(
        self,
        pages: &mut PageWriter,
        mut keys: Vec<(String, usize)>,
    ) -> io::Result<Dictionary> {
        keys.sort_by(|a, b| a.0.cmp(&b.0));
        let mut out = DictionaryWriter::new(pages);
        for (key, list) in &keys {
            out.add(pages, key.as_str(), &self.lists[*list].bytes)?;
        }
        out.finish(pages)
    }
}

fn take(bytes: &[u8], rows: usize) -> Read<Vec<usize>> {
    let mut reader = Reader::new(bytes);
    let mut out = Vec::new();
    let mut last = 0usize;
    while !reader.is_done() {
        let step = reader.size()?;
        last = last.saturating_add(step);
        if step == 0 || last > rows {
            return Err("номер строки за пределами таблицы");
        }
        out.push(last - 1);
    }
    Ok(out)
}

/// Номера строк ключа; `rows` — сколько строк в таблице.
pub fn find(lists: &Dictionary, pages: &Pages, key: &str, rows: usize) -> io::Result<Vec<usize>> {
    match lists.find(pages, key)? {
        Some(bytes) => checked(take(&bytes, rows)),
        None => Ok(Vec::new()),
    }
}
