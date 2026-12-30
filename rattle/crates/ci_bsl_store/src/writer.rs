//! Запись данных 1С. Номера текстов идут по первому появлению, поэтому одни и те же данные
//! всегда дают одни и те же байты.

use crate::lists::ListsWriter;
use crate::part::{Part, Run, put_runs};
use crate::rows::{Row, TABLES, put_all};
use crate::tables::Tables;
use crate::{FORMAT_VERSION, Hash, Range, SIGNATURE, Side, print, put_enriched, put_sides};
use ci_bsl_base::{BslData, ProcedureTerms};
use ci_words::bytes::put_number;
use ci_words::dictionary::{Dictionary, invalid};
use ci_words::pages::{PageWriter, Pages};
use ci_words::unicode::fold_case;
use std::collections::HashMap;
use std::io;

/// Таблицы для записи.
#[derive(Default)]
pub struct Cells<'a> {
    bytes: Vec<u8>,
    texts: Vec<&'a str>,
    numbers: HashMap<&'a str, u32>,
    /// Число не поместилось в поле.
    is_too_big: bool,
}

impl<'a> Cells<'a> {
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    pub fn put(&mut self, value: u32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    pub fn number(&mut self, value: usize) {
        match u32::try_from(value) {
            Ok(value) => self.put(value),
            Err(_) => self.is_too_big = true,
        }
    }

    pub fn text(&mut self, text: &'a str) {
        if let Some(number) = self.numbers.get(text) {
            let number = *number;
            return self.put(number);
        }
        self.texts.push(text);
        let number = self.texts.len();
        self.number(number);
        self.numbers.insert(text, number as u32);
    }
}

/// Символ для поиска по тройкам: в нижнем регистре.
pub fn fold(c: char) -> char {
    // Почти весь текст — латиница и кириллица, таблица для них лишняя.
    if ('а'..='я').contains(&c) {
        return c;
    }
    fold_case(c)
}

/// Номер списка ключа; у нового ключа список пуст.
fn list_of(lists: &mut ListsWriter, keys: &mut HashMap<String, usize>, key: &str) -> usize {
    if let Some(list) = keys.get(key) {
        return *list;
    }
    let list = lists.start();
    keys.insert(key.to_string(), list);
    list
}

fn finish(
    lists: ListsWriter,
    keys: HashMap<String, usize>,
    pages: &mut PageWriter,
) -> io::Result<Dictionary> {
    let mut all = Vec::with_capacity(keys.len());
    for (key, list) in keys {
        all.push((key, list));
    }
    lists.finish(pages, all)
}

/// Прямые рёбра графа по вызывающей процедуре.
fn put_callers(pages: &mut PageWriter, data: &BslData) -> io::Result<Dictionary> {
    let mut lists = ListsWriter::default();
    let mut keys = HashMap::new();
    let mut row = 0;
    for edge in &data.call_graph {
        if edge.call_type == "direct" {
            let list = list_of(&mut lists, &mut keys, edge.caller_proc_key.as_str());
            lists.add(list, row);
        }
        row += 1;
    }
    finish(lists, keys, pages)
}

/// Прямые рёбра графа по адресу вызванной.
fn put_callees(pages: &mut PageWriter, data: &BslData) -> io::Result<Dictionary> {
    let mut lists = ListsWriter::default();
    let mut keys = HashMap::new();
    let mut row = 0;
    for edge in &data.call_graph {
        if let (Some(key), "direct") = (&edge.callee_proc_key, edge.call_type.as_str()) {
            let list = list_of(&mut lists, &mut keys, key.as_str());
            lists.add(list, row);
        }
        row += 1;
    }
    finish(lists, keys, pages)
}

/// Экспортные процедуры по имени в нижнем регистре.
fn put_exports(pages: &mut PageWriter, data: &BslData) -> io::Result<Dictionary> {
    let mut lists = ListsWriter::default();
    let mut keys = HashMap::new();
    let mut row = 0;
    for export in &data.exported_procs {
        let list = list_of(&mut lists, &mut keys, export.name.to_lowercase().as_str());
        lists.add(list, row);
        row += 1;
    }
    finish(lists, keys, pages)
}

/// Слова процедур по тройкам символов. Второе число — троек во всех строках.
fn put_trigrams(pages: &mut PageWriter, terms: &[ProcedureTerms]) -> io::Result<(Dictionary, u64)> {
    let mut lists = ListsWriter::default();
    let mut numbers: HashMap<[char; 3], usize> = HashMap::new();
    let mut total = 0u64;
    let mut row = 0;
    for terms in terms {
        let mut last = ['\0'; 3];
        let mut length = 0u64;
        for c in terms.terms.chars() {
            last = [last[1], last[2], fold(c)];
            length += 1;
            if length < 3 {
                continue;
            }
            total += 1;
            let list = match numbers.get(&last) {
                Some(list) => *list,
                None => {
                    let list = lists.start();
                    numbers.insert(last, list);
                    list
                }
            };
            lists.add(list, row);
        }
        row += 1;
    }
    let mut keys = Vec::with_capacity(numbers.len());
    for (trigram, list) in numbers {
        let mut key = String::new();
        for c in trigram {
            key.push(c);
        }
        keys.push((key, list));
    }
    Ok((lists.finish(pages, keys)?, total))
}

fn put_range(pages: &mut PageWriter, bytes: &[u8]) -> io::Result<Range> {
    let at = pages.position();
    pages.put(bytes)?;
    Ok(Range {
        at,
        len: bytes.len() as u64,
    })
}

/// Слова от модели: у посчитанных подпись начинается с `mech:`.
fn enriched(terms: &[ProcedureTerms]) -> Vec<ProcedureTerms> {
    let mut out = Vec::new();
    for row in terms {
        if row.is_enriched() {
            out.push(row.clone());
        }
    }
    out
}

/// Собирает данные в памяти. `digest` — отпечаток исходных файлов, `sides` — те из них,
/// которых нет в индексе.
pub fn build(
    data: &BslData,
    terms: &[ProcedureTerms],
    digest: &Hash,
    sides: &[Side],
) -> io::Result<Tables> {
    let about = About {
        digest,
        sides,
        base: [0; 32],
        runs: Vec::new(),
        kept: 0,
    };
    Ok(Tables::from_base(put_part(data, terms, &about)?))
}

/// Что пишется кроме строк.
pub struct About<'a> {
    pub digest: &'a Hash,
    pub sides: &'a [Side],
    /// Отпечаток основы, если это изменения к ней.
    pub base: Hash,
    /// Из чего складывается каждая таблица; у основы пусто.
    pub runs: Vec<Vec<Run>>,
    /// Троек символов в словах, которые остались от основы.
    pub kept: u64,
}

/// Один файл: основа целиком или изменения к ней.
pub fn put_part(data: &BslData, terms: &[ProcedureTerms], about: &About) -> io::Result<Part> {
    let mut pages = PageWriter::to_memory();
    pages.put(&SIGNATURE)?;
    pages.put(&FORMAT_VERSION.to_le_bytes())?;
    let mut head = Vec::new();
    let mut bytes = Vec::new();
    put_enriched(&mut bytes, &enriched(terms));
    put_range(&mut pages, &bytes)?.put(&mut head);
    bytes.clear();
    put_sides(&mut bytes, about.sides);
    put_range(&mut pages, &bytes)?.put(&mut head);
    bytes.clear();
    put_runs(&mut bytes, &about.runs);
    put_range(&mut pages, &bytes)?.put(&mut head);
    drop(bytes);
    head.extend_from_slice(about.digest);
    head.extend_from_slice(&about.base);

    let mut cells = Cells::default();
    let mut ends = Vec::with_capacity(TABLES);
    put_all(&mut cells, data, &mut ends);
    for row in terms {
        row.put(&mut cells);
    }
    ends.push(cells.len());
    if cells.is_too_big {
        return Err(invalid("число в таблице больше четырёх байтов"));
    }
    let start = pages.position();
    let mut offsets = Vec::with_capacity(cells.texts.len() * 8);
    let mut end = 0u64;
    for text in &cells.texts {
        pages.put(text.as_bytes())?;
        end += text.len() as u64;
        offsets.extend_from_slice(&end.to_le_bytes());
    }
    Range {
        at: start,
        len: end,
    }
    .put(&mut head);
    put_range(&mut pages, &offsets)?.put(&mut head);
    drop(offsets);
    let mut start = 0;
    for end in ends {
        put_range(&mut pages, &cells.bytes[start..end])?.put(&mut head);
        start = end;
    }
    drop(cells);

    put_callers(&mut pages, data)?.put(&mut head);
    put_callees(&mut pages, data)?.put(&mut head);
    put_exports(&mut pages, data)?.put(&mut head);
    let (trigrams, total) = put_trigrams(&mut pages, terms)?;
    trigrams.put(&mut head);
    put_number(&mut head, about.kept.saturating_add(total));
    let (_, bytes) = pages.finish(&head, print)?;
    Part::from_pages(Pages::from_memory(bytes)?)
}
