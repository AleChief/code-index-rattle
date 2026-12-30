//! Чтение строк таблиц и текстов по номерам.

use crate::Range;
use crate::rows::Row;
use ci_bsl_base::Name;
use ci_words::dictionary::invalid;
use ci_words::pages::Pages;
use std::io;

/// Участок, который читается за раз, и число участков в памяти: для одиночных строк и для
/// таблицы целиком. Участок — целое число страниц по 4088 байт.
const NEAR: (usize, usize) = (4088, 16);
const WHOLE: (usize, usize) = (65_408, 1024);

/// Во столько раз тексты таблицы могут быть длиннее файла: один текст, на который
/// ссылаются отовсюду, иначе занял бы сколько угодно памяти. У БСП — в 5 раз.
const EXPANSION: u64 = 64;

/// Где что лежит в файле.
#[derive(Debug, Clone, Copy, Default)]
pub struct Layout {
    pub texts: Range,
    /// Конец каждого текста от начала `texts`, по восемь байтов.
    pub ends: Range,
}

/// Недавно прочитанные участки: место участка в памяти — остаток от его номера.
struct Blocks<'a> {
    pages: &'a Pages,
    size: usize,
    slots: Vec<Option<(u64, Vec<u8>)>>,
}

impl Blocks<'_> {
    fn load(&mut self, number: u64) -> io::Result<usize> {
        let slot = (number % self.slots.len() as u64) as usize;
        let is_known = match &self.slots[slot] {
            Some((known, _)) => *known == number,
            None => false,
        };
        if !is_known {
            let at = number * self.size as u64;
            let left = self.pages.len().saturating_sub(at);
            let size = left.min(self.size as u64) as usize;
            self.slots[slot] = Some((number, self.pages.read(at, size)?));
        }
        Ok(slot)
    }

    fn read(&mut self, at: u64, len: usize, out: &mut Vec<u8>) -> io::Result<()> {
        out.clear();
        if at > self.pages.len() || len as u64 > self.pages.len() - at {
            return Err(invalid("участок за концом файла"));
        }
        let mut at = at;
        while out.len() < len {
            let slot = self.load(at / self.size as u64)?;
            let start = (at % self.size as u64) as usize;
            if let Some((_, bytes)) = &self.slots[slot] {
                let end = bytes.len().min(start + len - out.len());
                if start >= end {
                    return Err(invalid("файл оборван"));
                }
                out.extend_from_slice(&bytes[start..end]);
                at += (end - start) as u64;
            }
        }
        Ok(())
    }
}

pub struct Loader<'a> {
    blocks: Blocks<'a>,
    layout: Layout,
    /// Недавние общие строки по остатку от номера.
    names: Vec<Option<(u32, Name)>>,
    buffer: Vec<u8>,
    /// Столько байтов текста ещё можно создать.
    budget: u64,
    /// Номер строки, которая читается сейчас.
    pub current: usize,
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    let mut value = [0u8; 8];
    value.copy_from_slice(&bytes[at..at + 8]);
    u64::from_le_bytes(value)
}

impl<'a> Loader<'a> {
    fn new(pages: &'a Pages, layout: Layout, sizes: (usize, usize), names: usize) -> Loader<'a> {
        let mut slots = Vec::new();
        slots.resize(sizes.1, None);
        Loader {
            blocks: Blocks {
                pages,
                size: sizes.0,
                slots,
            },
            layout,
            names: vec![None; names],
            buffer: Vec::new(),
            budget: pages.len().saturating_mul(EXPANSION),
            current: 0,
        }
    }

    /// Для нескольких соседних строк.
    pub fn near(pages: &'a Pages, layout: Layout) -> Loader<'a> {
        Loader::new(pages, layout, NEAR, 64)
    }

    /// Для чтения подряд. Каждый участок файла читается не больше раза, пока файл меньше
    /// `WHOLE`, и каждый текст создаётся один раз.
    pub fn whole(pages: &'a Pages, layout: Layout) -> Loader<'a> {
        let blocks = pages.len() / WHOLE.0 as u64 + 1;
        let slots = blocks.min(WHOLE.1 as u64) as usize;
        let names = (layout.ends.len / 8).min(1 << 20) as usize + 1;
        Loader::new(pages, layout, (WHOLE.0, slots), names)
    }

    /// Для чтения подряд без повторов.
    pub fn scan(pages: &'a Pages, layout: Layout) -> Loader<'a> {
        Loader::new(pages, layout, (WHOLE.0, 64), 64)
    }

    /// Кладёт в `buffer` текст с номером `number`.
    fn find(&mut self, number: u32) -> io::Result<()> {
        let count = self.layout.ends.len / 8;
        if number as u64 >= count {
            return Err(invalid("нет строки с таким номером"));
        }
        let at = number as u64 * 8;
        let (start, end) = if number == 0 {
            self.blocks.read(self.layout.ends.at, 8, &mut self.buffer)?;
            (0, u64_at(&self.buffer, 0))
        } else {
            self.blocks
                .read(self.layout.ends.at + at - 8, 16, &mut self.buffer)?;
            (u64_at(&self.buffer, 0), u64_at(&self.buffer, 8))
        };
        if start > end || end > self.layout.texts.len {
            return Err(invalid("строка длиннее файла"));
        }
        let len = (end - start) as usize;
        self.blocks
            .read(self.layout.texts.at + start, len, &mut self.buffer)
    }

    pub fn text(&mut self, number: u32) -> io::Result<String> {
        self.find(number)?;
        match self.budget.checked_sub(self.buffer.len() as u64) {
            Some(rest) => self.budget = rest,
            None => return Err(invalid("строки таблиц слишком велики для такого файла")),
        }
        match std::str::from_utf8(&self.buffer) {
            Ok(text) => Ok(text.to_string()),
            Err(_) => Err(invalid("строка не в UTF-8")),
        }
    }

    pub fn name(&mut self, number: u32) -> io::Result<Name> {
        let slot = number as usize % self.names.len();
        if let Some((known, name)) = &self.names[slot] {
            if *known == number {
                return Ok(name.clone());
            }
        }
        let name = Name::from(self.text(number)?);
        self.names[slot] = Some((number, name.clone()));
        Ok(name)
    }

    /// Поля строки `row` таблицы `table`.
    pub fn cells(&mut self, table: Range, width: usize, row: usize) -> io::Result<Vec<u32>> {
        let size = width * 4;
        let at = row as u64 * size as u64;
        if at >= table.len {
            return Err(invalid("номер строки за пределами таблицы"));
        }
        self.blocks.read(table.at + at, size, &mut self.buffer)?;
        let mut cells = Vec::with_capacity(width);
        for cell in self.buffer.chunks_exact(4) {
            cells.push(u32::from_le_bytes([cell[0], cell[1], cell[2], cell[3]]));
        }
        Ok(cells)
    }

    /// Строка `row` этого файла; `number` — её номер среди всех строк таблицы.
    pub fn row<T: Row>(&mut self, table: Range, row: usize, number: usize) -> io::Result<T> {
        let cells = self.cells(table, T::width(), row)?;
        self.current = number;
        T::take(self, &cells)
    }
}
