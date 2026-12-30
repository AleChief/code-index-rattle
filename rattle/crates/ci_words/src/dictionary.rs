//! Словарь в файле: ключи по возрастанию байтов, у каждого — значение.
//!
//! Ключи лежат блоками около `BLOCK` байтов, в памяти держится только первый ключ блока.
//! Значения лежат отдельно и подряд, поэтому поиск ключа читает один блок и одно значение,
//! а поиск по началу — соседние блоки и один участок значений.

use crate::bytes::{Read, Reader, fits, put_number, put_size, put_text};
use crate::pages::{PageWriter, Pages};
use crate::pieces::Pieces;
use std::io;

const BLOCK: usize = 4000;

struct Block {
    first: String,
    /// Начала ключей и значений блока от начала своих участков.
    keys: u64,
    values: u64,
}

/// Оглавление словаря.
pub struct Dictionary {
    keys_at: u64,
    keys_len: u64,
    values_at: u64,
    values_len: u64,
    blocks: Vec<Block>,
}

/// Значения нескольких ключей подряд.
#[derive(Default)]
pub struct Values {
    bytes: Vec<u8>,
    ends: Vec<usize>,
}

impl Values {
    pub fn len(&self) -> usize {
        self.ends.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    pub fn get(&self, at: usize) -> &[u8] {
        let start = if at == 0 { 0 } else { self.ends[at - 1] };
        &self.bytes[start..self.ends[at]]
    }
}

pub fn invalid(about: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, about)
}

/// Ошибка разбора как ошибка чтения.
pub fn checked<T>(read: Read<T>) -> io::Result<T> {
    match read {
        Ok(value) => Ok(value),
        Err(about) => Err(invalid(about)),
    }
}

/// Пишет словарь. Ключи подаются по возрастанию.
pub struct DictionaryWriter {
    keys: Vec<u8>,
    blocks: Vec<Block>,
    previous: String,
    values_at: u64,
    values_len: u64,
}

fn shared_prefix(a: &[u8], b: &[u8]) -> usize {
    let mut len = 0;
    while len < a.len() && len < b.len() && a[len] == b[len] {
        len += 1;
    }
    len
}

impl DictionaryWriter {
    pub fn new(pages: &PageWriter) -> DictionaryWriter {
        DictionaryWriter {
            keys: Vec::new(),
            blocks: Vec::new(),
            previous: String::new(),
            values_at: pages.position(),
            values_len: 0,
        }
    }

    pub fn add(&mut self, pages: &mut PageWriter, key: &str, value: &[u8]) -> io::Result<()> {
        let is_full = match self.blocks.last() {
            Some(block) => self.keys.len() as u64 - block.keys >= BLOCK as u64,
            None => true,
        };
        let mut shared = 0;
        if is_full {
            self.blocks.push(Block {
                first: key.to_string(),
                keys: self.keys.len() as u64,
                values: self.values_len,
            });
        } else {
            shared = shared_prefix(self.previous.as_bytes(), key.as_bytes());
        }
        put_size(&mut self.keys, shared);
        put_size(&mut self.keys, key.len() - shared);
        self.keys.extend_from_slice(&key.as_bytes()[shared..]);
        put_size(&mut self.keys, value.len());
        pages.put(value)?;
        self.values_len += value.len() as u64;
        self.previous.clear();
        self.previous.push_str(key);
        Ok(())
    }

    pub fn finish(self, pages: &mut PageWriter) -> io::Result<Dictionary> {
        let keys_at = pages.position();
        pages.put(&self.keys)?;
        Ok(Dictionary {
            keys_at,
            keys_len: self.keys.len() as u64,
            values_at: self.values_at,
            values_len: self.values_len,
            blocks: self.blocks,
        })
    }
}

/// Ключи блока, которые начинаются с `prefix`, и участки их значений.
struct Range {
    start: usize,
    ends: Vec<usize>,
    /// В блоке есть ключи после подходящих: дальше искать незачем.
    is_last: bool,
}

/// Следующий ключ блока: `key` — предыдущий, а затем прочитанный. Возвращает длину значения.
fn take_key(reader: &mut Reader, key: &mut Vec<u8>) -> Read<usize> {
    // Ключи раскрываются из началов прежних, и работы в длинном блоке было бы больше, чем
    // байтов в нём.
    if reader.position() >= BLOCK {
        return Err("блок словаря слишком длинный");
    }
    let shared = reader.size()?;
    let rest = reader.size()?;
    if shared > key.len() {
        return Err("ключ словаря повреждён");
    }
    key.truncate(shared);
    key.extend_from_slice(reader.take(rest)?);
    reader.size()
}

/// Собирает значения ключей с началом `prefix`; `whole` — ключ равен ему.
fn scan(bytes: &[u8], prefix: &[u8], whole: bool) -> Read<Range> {
    let mut reader = Reader::new(bytes);
    let mut key: Vec<u8> = Vec::new();
    let mut out = Range {
        start: 0,
        ends: Vec::new(),
        is_last: false,
    };
    let mut at = 0usize;
    while !reader.is_done() {
        let len = take_key(&mut reader, &mut key)?;
        let end = match at.checked_add(len) {
            Some(end) => end,
            None => return Err("слишком большое число"),
        };
        let fits = if whole {
            key.as_slice() == prefix
        } else {
            key.starts_with(prefix)
        };
        if fits {
            if out.ends.is_empty() {
                out.start = at;
            }
            out.ends.push(end);
        } else if key.as_slice() > prefix {
            out.is_last = true;
            break;
        }
        at = end;
    }
    Ok(out)
}

/// Участки значений тех ключей блока, в которых есть часть из `pieces`.
fn scan_pieces(bytes: &[u8], pieces: &Pieces) -> Read<Vec<Range>> {
    let mut reader = Reader::new(bytes);
    let mut key: Vec<u8> = Vec::new();
    let mut out: Vec<Range> = Vec::new();
    let mut is_next = false;
    let mut at = 0usize;
    while !reader.is_done() {
        let len = take_key(&mut reader, &mut key)?;
        let end = match at.checked_add(len) {
            Some(end) => end,
            None => return Err("слишком большое число"),
        };
        let fits = match std::str::from_utf8(&key) {
            Ok(word) => pieces.fits(word),
            Err(_) => return Err("ключ словаря повреждён"),
        };
        if fits && !is_next {
            out.push(Range {
                start: at,
                ends: Vec::new(),
                is_last: false,
            });
        }
        if fits {
            if let Some(range) = out.last_mut() {
                range.ends.push(end);
            }
        }
        is_next = fits;
        at = end;
    }
    Ok(out)
}

impl Dictionary {
    pub fn put(&self, out: &mut Vec<u8>) {
        put_number(out, self.keys_at);
        put_number(out, self.keys_len);
        put_number(out, self.values_at);
        put_number(out, self.values_len);
        put_size(out, self.blocks.len());
        for block in &self.blocks {
            put_text(out, block.first.as_str());
            put_number(out, block.keys);
            put_number(out, block.values);
        }
    }

    /// `len` — длина файла: участки словаря лежат внутри него.
    pub fn take(reader: &mut Reader, len: u64) -> Read<Dictionary> {
        let mut out = Dictionary {
            keys_at: reader.number()?,
            keys_len: reader.number()?,
            values_at: reader.number()?,
            values_len: reader.number()?,
            blocks: Vec::new(),
        };
        if !fits(out.keys_at, out.keys_len, len) || !fits(out.values_at, out.values_len, len) {
            return Err("словарь длиннее файла");
        }
        let count = reader.count(3)?;
        let mut last = (0, 0);
        while out.blocks.len() < count {
            let block = Block {
                first: reader.string()?,
                keys: reader.number()?,
                values: reader.number()?,
            };
            if block.keys < last.0
                || block.values < last.1
                || block.keys > out.keys_len
                || block.values > out.values_len
            {
                return Err("блоки словаря идут не по порядку");
            }
            last = (block.keys, block.values);
            out.blocks.push(block);
        }
        Ok(out)
    }

    /// Блок, в котором может лежать первый ключ не меньше `key`.
    fn block_of(&self, key: &str) -> usize {
        let mut low = 0;
        let mut high = self.blocks.len();
        while low < high {
            let middle = low + (high - low) / 2;
            if self.blocks[middle].first.as_str() <= key {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low.saturating_sub(1)
    }

    fn block(&self, pages: &Pages, at: usize) -> io::Result<Vec<u8>> {
        let start = self.blocks[at].keys;
        let end = match self.blocks.get(at + 1) {
            Some(next) => next.keys,
            None => self.keys_len,
        };
        pages.read(self.keys_at + start, (end - start) as usize)
    }

    fn values(
        &self,
        pages: &Pages,
        block: usize,
        range: &Range,
        out: &mut Values,
    ) -> io::Result<()> {
        let end = match range.ends.last() {
            Some(end) => *end,
            None => return Ok(()),
        };
        let first = self.blocks[block].values;
        let next = match self.blocks.get(block + 1) {
            Some(next) => next.values,
            None => self.values_len,
        };
        // Блоки не делят значений, поэтому все вместе они не длиннее файла.
        if end as u64 > next - first {
            return Err(invalid("значение словаря за пределами блока"));
        }
        let start = self.values_at + first + range.start as u64;
        let bytes = pages.read(start, end - range.start)?;
        let base = out.bytes.len();
        out.bytes.extend_from_slice(&bytes);
        for end in &range.ends {
            out.ends.push(base + end - range.start);
        }
        Ok(())
    }

    /// Значение ключа.
    pub fn find(&self, pages: &Pages, key: &str) -> io::Result<Option<Vec<u8>>> {
        if self.blocks.is_empty() || key < self.blocks[0].first.as_str() {
            return Ok(None);
        }
        let block = self.block_of(key);
        let range = checked(scan(&self.block(pages, block)?, key.as_bytes(), true))?;
        if range.ends.is_empty() {
            return Ok(None);
        }
        let mut out = Values::default();
        self.values(pages, block, &range, &mut out)?;
        Ok(Some(out.bytes))
    }

    /// Значения ключей с одной из частей `pieces`; просматривает все ключи. `None` —
    /// значений набралось больше, чем `most` байтов.
    pub fn with_pieces(
        &self,
        pages: &Pages,
        pieces: &Pieces,
        most: usize,
    ) -> io::Result<Option<Values>> {
        let mut out = Values::default();
        let mut size = 0usize;
        let mut block = 0;
        while block < self.blocks.len() {
            for range in checked(scan_pieces(&self.block(pages, block)?, pieces))? {
                if let Some(end) = range.ends.last() {
                    size = size.saturating_add(end - range.start);
                }
                if size > most {
                    return Ok(None);
                }
                self.values(pages, block, &range, &mut out)?;
            }
            block += 1;
        }
        Ok(Some(out))
    }

    /// Значения всех ключей, которые начинаются с `prefix`, по возрастанию ключа.
    pub fn with_prefix(&self, pages: &Pages, prefix: &str) -> io::Result<Values> {
        let mut out = Values::default();
        let mut block = self.block_of(prefix);
        while block < self.blocks.len() {
            let range = checked(scan(&self.block(pages, block)?, prefix.as_bytes(), false))?;
            self.values(pages, block, &range, &mut out)?;
            if range.is_last {
                break;
            }
            block += 1;
        }
        Ok(out)
    }
}
