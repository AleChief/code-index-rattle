//! Обратный индекс: слово — документы и места в них. Отвечает так же, как SQLite FTS5.
//!
//! Документы идут по порядку номеров. Список слова: разница номеров документов, затем
//! вхождения `(шаг места * число столбцов + шаг столбца) + 1` и ноль. По местам
//! проверяются фразы из нескольких слов, по столбцам считаются веса bm25.

use crate::bytes::{Read, Reader, fits, put_number};
use crate::dictionary::{Dictionary, DictionaryWriter, checked};
use crate::pages::{PageWriter, Pages};
use crate::pieces::Pieces;
use crate::tokens::Tokenizer;
use std::collections::HashMap;
use std::io;

/// Столбцов у документа не больше.
pub const COLUMNS: usize = 4;

/// Под этим словом записаны документы с буквами, которых нет среди символов токена. Запросом
/// его не найти: в токене такого символа не бывает.
pub(crate) const ODD: &str = "\0";
/// Байтов в списках слов, по которым ещё отбирают документы.
const MOST_PLACES: usize = 1 << 20;

/// Документ, где есть фраза, и число её вхождений по столбцам.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Match {
    pub doc: u32,
    pub counts: [u32; COLUMNS],
}

#[derive(Default)]
struct List {
    bytes: Vec<u8>,
    /// Последний документ и последнее вхождение в нём.
    doc: u32,
    column: u32,
    place: u32,
    is_open: bool,
}

pub struct FulltextWriter {
    columns: u32,
    tokenizer: Tokenizer,
    words: HashMap<String, usize>,
    lists: Vec<List>,
    /// Длины документов в токенах, по четыре байта.
    sizes: Vec<u8>,
    docs: u32,
    tokens: u64,
}

impl FulltextWriter {
    /// `columns` — от одного до `COLUMNS`.
    pub fn new(columns: usize) -> FulltextWriter {
        FulltextWriter {
            columns: columns as u32,
            tokenizer: Tokenizer::new(),
            words: HashMap::new(),
            lists: Vec::new(),
            sizes: Vec::new(),
            docs: 0,
            tokens: 0,
        }
    }

    /// Следующий документ; возвращает его длину в токенах.
    pub fn add(&mut self, columns: &[&str]) -> u64 {
        let mut size = 0u32;
        let mut word = String::new();
        let mut column = 0;
        let mut is_odd = false;
        for text in columns {
            let mut tokens = self.tokenizer.start(text);
            let mut place = 0;
            while self.tokenizer.next(&mut tokens, &mut word) {
                self.put(word.as_str(), column, place);
                place += 1;
            }
            is_odd = is_odd || tokens.is_odd;
            size = size.saturating_add(place);
            column += 1;
        }
        if is_odd {
            self.put(ODD, 0, 0);
        }
        self.sizes.extend_from_slice(&size.to_le_bytes());
        self.docs += 1;
        self.tokens += size as u64;
        size as u64
    }

    fn put(&mut self, word: &str, column: u32, place: u32) {
        let list = match self.words.get(word) {
            Some(at) => *at,
            None => {
                let at = self.lists.len();
                self.words.insert(word.to_string(), at);
                self.lists.push(List::default());
                at
            }
        };
        self.lists[list].add(self.docs, column, place, self.columns);
    }

    pub fn finish(self, pages: &mut PageWriter) -> io::Result<Fulltext> {
        let mut words = Vec::with_capacity(self.words.len());
        for (word, at) in self.words {
            words.push((word, at));
        }
        words.sort_by(|a, b| a.0.cmp(&b.0));
        let mut lists = self.lists;
        let mut out = DictionaryWriter::new(pages);
        for (word, at) in &words {
            let list = &mut lists[*at];
            list.bytes.push(0);
            out.add(pages, word.as_str(), &list.bytes)?;
            list.bytes = Vec::new();
        }
        let words = out.finish(pages)?;
        let sizes_at = pages.position();
        pages.put(&self.sizes)?;
        Ok(Fulltext {
            columns: self.columns,
            words,
            sizes_at,
            docs: self.docs,
            tokens: self.tokens,
        })
    }
}

impl List {
    fn add(&mut self, doc: u32, column: u32, place: u32, columns: u32) {
        if !self.is_open || doc != self.doc {
            if self.is_open {
                self.bytes.push(0);
            }
            put_number(&mut self.bytes, (doc - self.doc) as u64);
            self.doc = doc;
            self.column = 0;
            self.place = 0;
            self.is_open = true;
        }
        let step = column - self.column;
        if step > 0 {
            self.place = 0;
        }
        let code = (place - self.place) as u64 * columns as u64 + step as u64 + 1;
        put_number(&mut self.bytes, code);
        self.column = column;
        self.place = place;
    }
}

/// Оглавление обратного индекса.
pub struct Fulltext {
    columns: u32,
    words: Dictionary,
    sizes_at: u64,
    docs: u32,
    tokens: u64,
}

/// Вхождение слова.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Spot {
    doc: u32,
    column: u32,
    place: u32,
}

/// Читает список слова по одному вхождению.
struct Spots<'a> {
    reader: Reader<'a>,
    columns: u64,
    docs: u32,
    spot: Spot,
    inside: bool,
    is_first: bool,
}

impl<'a> Spots<'a> {
    fn new(bytes: &'a [u8], index: &Fulltext) -> Spots<'a> {
        Spots {
            reader: Reader::new(bytes),
            columns: index.columns as u64,
            docs: index.docs,
            spot: Spot {
                doc: 0,
                column: 0,
                place: 0,
            },
            inside: false,
            is_first: true,
        }
    }

    fn next(&mut self) -> Read<Option<Spot>> {
        loop {
            if !self.inside {
                if self.reader.is_done() {
                    return Ok(None);
                }
                let step = self.reader.number()?;
                let doc = (self.spot.doc as u64).saturating_add(step);
                if doc >= self.docs as u64 || (step == 0 && !self.is_first) {
                    return Err("номер документа за пределами индекса");
                }
                self.is_first = false;
                self.inside = true;
                self.spot = Spot {
                    doc: doc as u32,
                    column: 0,
                    place: 0,
                };
            }
            let code = self.reader.number()?;
            if code == 0 {
                self.inside = false;
                continue;
            }
            let step = (code - 1) % self.columns;
            if step > 0 {
                self.spot.place = 0;
            }
            let column = self.spot.column as u64 + step;
            let place = (self.spot.place as u64).saturating_add((code - 1) / self.columns);
            if column >= self.columns || place > u32::MAX as u64 {
                return Err("место слова за пределами документа");
            }
            self.spot.column = column as u32;
            self.spot.place = place as u32;
            return Ok(Some(self.spot));
        }
    }
}

fn count_spots(mut spots: Spots, out: &mut Vec<Match>) -> Read<()> {
    let start = out.len();
    while let Some(spot) = spots.next()? {
        let is_new = match out.last() {
            Some(last) => out.len() == start || last.doc != spot.doc,
            None => true,
        };
        if is_new {
            out.push(Match {
                doc: spot.doc,
                counts: [0; COLUMNS],
            });
        }
        if let Some(last) = out.last_mut() {
            let count = &mut last.counts[spot.column as usize];
            *count = count.saturating_add(1);
        }
    }
    Ok(())
}

fn collect_spots(mut spots: Spots, out: &mut Vec<Spot>) -> Read<()> {
    while let Some(spot) = spots.next()? {
        out.push(spot);
    }
    Ok(())
}

/// Складывает записи об одном документе из разных списков.
fn merge(mut found: Vec<Match>) -> Vec<Match> {
    found.sort_by(|a, b| a.doc.cmp(&b.doc));
    let mut out: Vec<Match> = Vec::new();
    for item in found {
        match out.last_mut() {
            Some(last) if last.doc == item.doc => {
                let mut column = 0;
                while column < COLUMNS {
                    last.counts[column] = last.counts[column].saturating_add(item.counts[column]);
                    column += 1;
                }
            }
            _ => out.push(item),
        }
    }
    out
}

impl Fulltext {
    pub fn put(&self, out: &mut Vec<u8>) {
        put_number(out, self.columns as u64);
        self.words.put(out);
        put_number(out, self.sizes_at);
        put_number(out, self.docs as u64);
        put_number(out, self.tokens);
    }

    /// `len` — длина файла.
    pub fn take(reader: &mut Reader, len: u64) -> Read<Fulltext> {
        let columns = reader.number()?;
        if columns == 0 || columns > COLUMNS as u64 {
            return Err("неверное число столбцов");
        }
        let words = Dictionary::take(reader, len)?;
        let sizes_at = reader.number()?;
        let docs = reader.small()? as u32;
        if !fits(sizes_at, docs as u64 * 4, len) {
            return Err("документов больше, чем помещается в файл");
        }
        let tokens = reader.number()?;
        if tokens > docs as u64 * u32::MAX as u64 {
            return Err("неверное число токенов");
        }
        Ok(Fulltext {
            columns: columns as u32,
            words,
            sizes_at,
            docs,
            tokens,
        })
    }

    pub fn docs(&self) -> u32 {
        self.docs
    }

    /// Токенов во всех документах.
    pub fn tokens(&self) -> u64 {
        self.tokens
    }

    /// Длины всех документов.
    pub fn sizes(&self, pages: &Pages) -> io::Result<Vec<u32>> {
        let bytes = pages.read(self.sizes_at, self.docs as usize * 4)?;
        let mut out = Vec::with_capacity(self.docs as usize);
        for size in bytes.chunks_exact(4) {
            out.push(u32::from_le_bytes([size[0], size[1], size[2], size[3]]));
        }
        Ok(out)
    }

    /// Документы с фразой: слова подряд в одном столбце, последнее — начало слова, если
    /// `prefix`. По возрастанию номера.
    pub fn matches(
        &self,
        pages: &Pages,
        phrase: &[String],
        prefix: bool,
    ) -> io::Result<Vec<Match>> {
        let last = match phrase.last() {
            Some(last) => last.as_str(),
            None => return Ok(Vec::new()),
        };
        if phrase.len() == 1 {
            let mut out = Vec::new();
            if !prefix {
                if let Some(list) = self.words.find(pages, last)? {
                    checked(count_spots(Spots::new(&list, self), &mut out))?;
                }
                return Ok(out);
            }
            let lists = self.words.with_prefix(pages, last)?;
            let mut at = 0;
            while at < lists.len() {
                checked(count_spots(Spots::new(lists.get(at), self), &mut out))?;
                at += 1;
            }
            return Ok(if lists.len() > 1 { merge(out) } else { out });
        }
        self.phrase(pages, phrase, prefix)
    }

    /// Документы, где есть слово с одной из частей `pieces`, и те, где слова разрезаны
    /// незнакомыми буквами; по возрастанию. `None` — мест слишком много, и отбор ничего не даст.
    pub fn with_pieces(&self, pages: &Pages, pieces: &Pieces) -> io::Result<Option<Vec<u32>>> {
        let lists = match self.words.with_pieces(pages, pieces, MOST_PLACES)? {
            Some(lists) => lists,
            None => return Ok(None),
        };
        let mut seen = vec![false; self.docs as usize];
        let mut at = 0;
        while at < lists.len() {
            let mut spots = Spots::new(lists.get(at), self);
            while let Some(spot) = checked(spots.next())? {
                seen[spot.doc as usize] = true;
            }
            at += 1;
        }
        let mut out = Vec::new();
        let mut doc = 0;
        for is_seen in seen {
            if is_seen {
                out.push(doc);
            }
            doc += 1;
        }
        Ok(Some(out))
    }

    fn spots(&self, pages: &Pages, word: &str, prefix: bool) -> io::Result<Vec<Spot>> {
        let mut out = Vec::new();
        if !prefix {
            if let Some(list) = self.words.find(pages, word)? {
                checked(collect_spots(Spots::new(&list, self), &mut out))?;
            }
            return Ok(out);
        }
        let lists = self.words.with_prefix(pages, word)?;
        let mut at = 0;
        while at < lists.len() {
            checked(collect_spots(Spots::new(lists.get(at), self), &mut out))?;
            at += 1;
        }
        if lists.len() > 1 {
            out.sort_by(|a, b| a.cmp(b));
        }
        Ok(out)
    }

    fn phrase(&self, pages: &Pages, phrase: &[String], prefix: bool) -> io::Result<Vec<Match>> {
        // Начала фразы, у которых совпали все слова до текущего.
        let mut starts = self.spots(pages, phrase[0].as_str(), false)?;
        let mut shift = 1;
        while shift < phrase.len() && !starts.is_empty() {
            let is_prefix = prefix && shift + 1 == phrase.len();
            let next = self.spots(pages, phrase[shift].as_str(), is_prefix)?;
            let mut kept = Vec::new();
            let mut at = 0;
            for start in starts {
                let wanted = Spot {
                    place: start.place.saturating_add(shift as u32),
                    ..start
                };
                while at < next.len() && next[at] < wanted {
                    at += 1;
                }
                if at < next.len() && next[at] == wanted {
                    kept.push(start);
                }
            }
            starts = kept;
            shift += 1;
        }
        let mut out: Vec<Match> = Vec::new();
        for start in starts {
            let mut found = Match {
                doc: start.doc,
                counts: [0; COLUMNS],
            };
            found.counts[start.column as usize] = 1;
            out.push(found);
        }
        Ok(merge(out))
    }
}
