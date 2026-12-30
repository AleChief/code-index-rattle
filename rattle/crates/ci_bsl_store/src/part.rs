//! Один файл с данными: основа `bsl.rattle` или изменения к ней.
//!
//! Изменения устроены так же, как основа, но строк в них немного: только те, которых в
//! основе нет. Как из тех и других складывается каждая таблица, говорят её участки.

use crate::loader::Layout;
use crate::rows::{TABLES, widths};
use crate::{FORMAT_VERSION, Hash, Range, version};
use ci_words::bytes::{Read, Reader, put_size};
use ci_words::dictionary::{Dictionary, checked, invalid};
use ci_words::pages::Pages;
use std::fs::File;
use std::io;

/// Подряд идущие строки таблицы.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Run {
    /// Строки изменений, а не основы.
    pub is_new: bool,
    pub start: usize,
    pub len: usize,
}

/// Дописывает участок; продолжение последнего с ним сливается.
pub fn add_run(runs: &mut Vec<Run>, run: Run) {
    if run.len == 0 {
        return;
    }
    if let Some(last) = runs.last_mut() {
        if last.is_new == run.is_new && last.start + last.len == run.start {
            last.len += run.len;
            return;
        }
    }
    runs.push(run);
}

pub fn put_runs(out: &mut Vec<u8>, runs: &[Vec<Run>]) {
    for table in runs {
        put_size(out, table.len());
        for run in table {
            out.push(if run.is_new { 1 } else { 0 });
            put_size(out, run.start);
            put_size(out, run.len);
        }
    }
}

/// Словари строк.
pub enum Lists {
    Callers,
    Callees,
    Exports,
    Trigrams,
}

/// Оглавление.
pub struct Head {
    pub enriched: Range,
    pub sides: Range,
    runs: Range,
    pub digest: Hash,
    /// Отпечаток основы, к которой относятся изменения; у самой основы — нули.
    pub base: Hash,
    pub layout: Layout,
    pub tables: Vec<Range>,
    /// Прямые рёбра графа по обоим концам.
    callers: Dictionary,
    callees: Dictionary,
    /// Экспортные процедуры по имени в нижнем регистре.
    exports: Dictionary,
    /// Слова процедур по тройкам символов и число троек во всех строках.
    trigrams: Dictionary,
    pub total: u64,
}

pub struct Part {
    pub pages: Pages,
    pub head: Head,
    /// Строк в каждой таблице этого файла.
    pub counts: Vec<usize>,
    /// Прочитан из файла, а не собран в памяти.
    pub is_stored: bool,
}

fn take_hash(reader: &mut Reader) -> Read<Hash> {
    let mut hash = [0; 32];
    hash.copy_from_slice(reader.take(32)?);
    Ok(hash)
}

/// `len` — длина файла.
fn take_head(bytes: &[u8], len: u64) -> Read<Head> {
    let mut reader = Reader::new(bytes);
    let enriched = Range::take(&mut reader)?;
    let sides = Range::take(&mut reader)?;
    let runs = Range::take(&mut reader)?;
    let digest = take_hash(&mut reader)?;
    let base = take_hash(&mut reader)?;
    let layout = Layout {
        texts: Range::take(&mut reader)?,
        ends: Range::take(&mut reader)?,
    };
    let mut tables = Vec::with_capacity(TABLES);
    while tables.len() < TABLES {
        tables.push(Range::take(&mut reader)?);
    }
    let head = Head {
        enriched,
        sides,
        runs,
        digest,
        base,
        layout,
        tables,
        callers: Dictionary::take(&mut reader, len)?,
        callees: Dictionary::take(&mut reader, len)?,
        exports: Dictionary::take(&mut reader, len)?,
        trigrams: Dictionary::take(&mut reader, len)?,
        total: reader.number()?,
    };
    if !reader.is_done() {
        return Err("после оглавления есть лишнее");
    }
    // Дальше места внутри участков складываются без проверок.
    let (texts, ends) = (head.layout.texts, head.layout.ends);
    let is_inside = head.enriched.is_within(len, 1)
        && head.sides.is_within(len, 1)
        && head.runs.is_within(len, 1)
        && texts.is_within(len, 1)
        && ends.is_within(len, 8);
    if !is_inside {
        return Err("участок за концом файла");
    }
    Ok(head)
}

fn take_runs(bytes: &[u8]) -> Read<Vec<Vec<Run>>> {
    let mut reader = Reader::new(bytes);
    let mut out = Vec::with_capacity(TABLES);
    while out.len() < TABLES {
        let count = reader.count(3)?;
        let mut runs = Vec::with_capacity(count);
        while runs.len() < count {
            let is_new = match reader.take(1)? {
                [0] => false,
                [1] => true,
                _ => return Err("неверный признак участка"),
            };
            runs.push(Run {
                is_new,
                start: reader.size()?,
                len: reader.size()?,
            });
        }
        out.push(runs);
    }
    if !reader.is_done() {
        return Err("после участков есть лишнее");
    }
    Ok(out)
}

impl Part {
    pub fn from_pages(pages: Pages) -> io::Result<Part> {
        let head = checked(take_head(&pages.head()?, pages.len()))?;
        let mut counts = Vec::with_capacity(TABLES);
        for (range, width) in head.tables.iter().zip(widths()) {
            let row = width as u64 * 4;
            if !range.is_within(pages.len(), row) {
                return Err(invalid("таблица длиннее файла"));
            }
            counts.push((range.len / row) as usize);
        }
        Ok(Part {
            pages,
            head,
            counts,
            is_stored: false,
        })
    }

    /// Читает только оглавление.
    pub fn open(file: &str) -> io::Result<Part> {
        let pages = Pages::from_file(File::open(file)?)?;
        let version = version(&pages)?;
        if version != FORMAT_VERSION {
            let about = format!("версия {version}, а нужна {FORMAT_VERSION}");
            return Err(io::Error::new(io::ErrorKind::InvalidData, about));
        }
        let mut part = Part::from_pages(pages)?;
        part.is_stored = true;
        Ok(part)
    }

    pub fn lists(&self, lists: &Lists) -> &Dictionary {
        match lists {
            Lists::Callers => &self.head.callers,
            Lists::Callees => &self.head.callees,
            Lists::Exports => &self.head.exports,
            Lists::Trigrams => &self.head.trigrams,
        }
    }

    /// Участки таблиц изменений к основе `base`. Строки каждого файла идут в них по
    /// возрастанию.
    pub fn runs(&self, base: &Part) -> io::Result<Vec<Vec<Run>>> {
        let runs = checked(take_runs(&self.head.runs.read(&self.pages)?))?;
        for (table, runs) in runs.iter().enumerate() {
            let mut ends = [0usize; 2];
            for run in runs {
                let part = if run.is_new { self } else { base };
                let end = run.start.saturating_add(run.len);
                let last = &mut ends[if run.is_new { 1 } else { 0 }];
                if run.len == 0 || run.start < *last || end > part.counts[table] {
                    return Err(invalid("участок таблицы не на месте"));
                }
                *last = end;
            }
        }
        Ok(runs)
    }

    /// Участки основы без изменений: каждая таблица целиком.
    pub fn whole_runs(&self) -> Vec<Vec<Run>> {
        let mut out = Vec::with_capacity(self.counts.len());
        for count in &self.counts {
            let mut runs = Vec::new();
            add_run(
                &mut runs,
                Run {
                    is_new: false,
                    start: 0,
                    len: *count,
                },
            );
            out.push(runs);
        }
        out
    }
}
