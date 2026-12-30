//! Распаковка zlib (RFC 1950) и deflate (RFC 1951) с жёстким пределом вывода.
//!
//! Предел известен до распаковки: у записи pack размер лежит в заголовке, у
//! отдельного объекта — в первых байтах потока. Поэтому «бомба» обрывается на
//! первом лишнем байте, а память растёт только вместе с настоящим выводом.

use std::rc::Rc;

use crate::paged::PagedFile;

/// Сколько первых бит кода разбирается одним обращением к таблице.
const FAST_BITS: usize = 9;
/// Сколько памяти выделяется сразу; дальше вектор растёт по мере вывода.
const FIRST_RESERVE: usize = 1 << 20;
/// Предел длины заголовка отдельного объекта («тип размер\0») у git.
const LOOSE_HEADER: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InflateError {
    /// Поток закончился раньше конца данных.
    Truncated,
    /// Нарушен формат.
    Corrupt(&'static str),
    /// Данных больше, чем разрешено.
    TooLarge,
}

/// Что считать концом вывода.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Goal {
    /// Ровно столько байт обещал заголовок записи.
    Exact(usize),
    /// Заголовок объекта внутри потока; число — предел размера содержимого.
    Loose(usize),
    /// Только первые байты.
    Prefix(usize),
}

struct Inflater<'a> {
    file: &'a mut PagedFile,
    next: u64,
    end: u64,
    buffer: Vec<u8>,
    position: usize,
    chunk: usize,
    bits: u64,
    count: u32,
    out: Vec<u8>,
    goal: Goal,
    /// Больше этого числа байт писать нельзя.
    limit: usize,
    /// Длина заголовка вместе с нулевым байтом; 0 — ещё не разобран.
    header: usize,
    /// Нужное получено, читать дальше незачем.
    enough: bool,
    /// Таблицы постоянных кодов: пустых блоков с ними бывают миллионы.
    fixed: Option<Rc<(Huffman, Huffman)>>,
}

struct Huffman {
    /// `символ * 16 + длина`; 0 — код длиннее `FAST_BITS` или не существует.
    fast: Vec<u16>,
    counts: [u16; 16],
    symbols: Vec<u16>,
}

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DISTANCE_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DISTANCE_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
const CODE_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// Распаковать поток zlib, который начинается в `at` и не выходит за `end`.
/// Вывод обязан занимать ровно `size` байт.
pub fn inflate_exact(
    file: &mut PagedFile,
    at: u64,
    end: u64,
    size: usize,
) -> Result<Vec<u8>, InflateError> {
    let mut inflater = Inflater::new(file, at, end, Goal::Exact(size), size);
    inflater.run()?;
    if inflater.out.len() != size {
        return Err(InflateError::Corrupt("вывод короче объявленного размера"));
    }
    Ok(inflater.out)
}

/// Первые `count` байт вывода (или весь вывод, если он короче).
pub fn inflate_prefix(
    file: &mut PagedFile,
    at: u64,
    end: u64,
    count: usize,
) -> Result<Vec<u8>, InflateError> {
    let mut inflater = Inflater::new(file, at, end, Goal::Prefix(count), count);
    inflater.run()?;
    Ok(inflater.out)
}

/// Отдельный объект: заголовок «тип размер\0» и содержимое не длиннее `limit`.
pub fn inflate_loose(
    file: &mut PagedFile,
    limit: usize,
) -> Result<(String, Vec<u8>), InflateError> {
    let end = file.len();
    let mut inflater = Inflater::new(file, 0, end, Goal::Loose(limit), LOOSE_HEADER);
    inflater.run()?;
    if inflater.header == 0 {
        inflater.read_header(limit)?;
    }
    if inflater.out.len() != inflater.limit {
        return Err(InflateError::Corrupt("вывод короче объявленного размера"));
    }
    if inflater.unread() > 0 {
        return Err(InflateError::Corrupt("лишние байты после объекта"));
    }
    let header = inflater.header;
    let mut out = inflater.out;
    let data = out.split_off(header);
    let (kind, _) = match split_header(&out) {
        Some(parts) => parts,
        None => return Err(InflateError::Corrupt("заголовок объекта")),
    };
    Ok((kind, data))
}

/// Тип и размер отдельного объекта без распаковки содержимого.
pub fn loose_header(file: &mut PagedFile) -> Result<(String, u64), InflateError> {
    let end = file.len();
    let start = inflate_prefix(file, 0, end, LOOSE_HEADER)?;
    let stop = match start.iter().position(|byte| *byte == 0) {
        Some(stop) => stop,
        None => return Err(InflateError::Corrupt("заголовок объекта")),
    };
    match split_header(&start[..stop + 1]) {
        Some(parts) => Ok(parts),
        None => Err(InflateError::Corrupt("заголовок объекта")),
    }
}

/// Разобрать «тип размер\0».
fn split_header(raw: &[u8]) -> Option<(String, u64)> {
    let stop = raw.len().checked_sub(1)?;
    if raw[stop] != 0 {
        return None;
    }
    let space = raw.iter().position(|byte| *byte == b' ')?;
    let kind = std::str::from_utf8(&raw[..space]).ok()?.to_string();
    let digits = &raw[space + 1..stop];
    // Как у git: размер без ведущих нулей.
    if digits.is_empty() || (digits.len() > 1 && digits[0] == b'0') {
        return None;
    }
    let mut size = 0u64;
    for byte in digits.iter() {
        if !byte.is_ascii_digit() {
            return None;
        }
        size = size.checked_mul(10)?.checked_add((*byte - b'0') as u64)?;
    }
    Some((kind, size))
}

impl<'a> Inflater<'a> {
    fn new(file: &'a mut PagedFile, at: u64, end: u64, goal: Goal, limit: usize) -> Inflater<'a> {
        Inflater {
            file,
            next: at,
            end,
            buffer: Vec::new(),
            position: 0,
            chunk: 2048,
            bits: 0,
            count: 0,
            out: Vec::with_capacity(limit.min(FIRST_RESERVE)),
            goal,
            limit,
            header: 0,
            enough: false,
            fixed: None,
        }
    }

    /// Сколько байт потока осталось непрочитанными.
    fn unread(&self) -> u64 {
        let buffered = (self.buffer.len() - self.position) as u64;
        self.end.saturating_sub(self.next) + buffered + (self.count / 8) as u64
    }

    fn next_byte(&mut self) -> Option<u8> {
        if self.position >= self.buffer.len() {
            if self.next >= self.end {
                return None;
            }
            let left = self.end - self.next;
            let want = if left < self.chunk as u64 {
                left as usize
            } else {
                self.chunk
            };
            self.buffer.clear();
            self.position = 0;
            let read = self.file.append(self.next, want, &mut self.buffer);
            if read == 0 {
                self.next = self.end;
                return None;
            }
            self.next += read as u64;
            self.chunk = (self.chunk * 2).min(64 * 1024);
        }
        let byte = self.buffer[self.position];
        self.position += 1;
        Some(byte)
    }

    /// Дочитать биты, сколько поместится; конец потока здесь не ошибка.
    fn fill(&mut self) {
        while self.count <= 48 {
            match self.next_byte() {
                Some(byte) => {
                    self.bits |= (byte as u64) << self.count;
                    self.count += 8;
                }
                None => return,
            }
        }
    }

    fn take(&mut self, want: u32) -> Result<u32, InflateError> {
        if self.count < want {
            self.fill();
            if self.count < want {
                return Err(InflateError::Truncated);
            }
        }
        let value = (self.bits & ((1u64 << want) - 1)) as u32;
        self.bits >>= want;
        self.count -= want;
        Ok(value)
    }

    fn run(&mut self) -> Result<(), InflateError> {
        let method = self.take(8)?;
        let flags = self.take(8)?;
        if method & 15 != 8 || method >> 4 > 7 || (method * 256 + flags) % 31 != 0 {
            return Err(InflateError::Corrupt("заголовок zlib"));
        }
        if flags & 32 != 0 {
            return Err(InflateError::Corrupt("поток требует словаря"));
        }
        let window = 1usize << ((method >> 4) + 8);
        loop {
            let last = self.take(1)? == 1;
            match self.take(2)? {
                0 => self.stored()?,
                1 => {
                    let tables = match &self.fixed {
                        Some(tables) => tables.clone(),
                        None => Rc::new(fixed_tables()?),
                    };
                    self.fixed = Some(tables.clone());
                    self.compressed(&tables.0, &tables.1, window)?;
                }
                2 => {
                    let (lengths, distances) = self.dynamic_tables()?;
                    self.compressed(&lengths, &distances, window)?;
                }
                _ => return Err(InflateError::Corrupt("тип блока")),
            }
            if self.enough {
                return Ok(());
            }
            if last {
                break;
            }
        }
        let skip = self.count % 8;
        self.take(skip)?;
        let mut expected = 0u32;
        for _ in 0..4 {
            expected = (expected << 8) | self.take(8)?;
        }
        if expected != adler32(&self.out) {
            return Err(InflateError::Corrupt("контрольная сумма adler32"));
        }
        Ok(())
    }

    fn stored(&mut self) -> Result<(), InflateError> {
        let skip = self.count % 8;
        self.take(skip)?;
        let length = self.take(16)?;
        let check = self.take(16)?;
        if length ^ 0xffff != check {
            return Err(InflateError::Corrupt("длина несжатого блока"));
        }
        for _ in 0..length {
            let byte = self.take(8)? as u8;
            if self.push(byte)? {
                return Ok(());
            }
        }
        Ok(())
    }

    /// Записать байт. `true` — дальше распаковывать не нужно.
    fn push(&mut self, byte: u8) -> Result<bool, InflateError> {
        if self.out.len() >= self.limit && self.on_limit()? {
            return Ok(true);
        }
        self.out.push(byte);
        Ok(false)
    }

    /// Вывод дошёл до предела, а поток продолжается.
    fn on_limit(&mut self) -> Result<bool, InflateError> {
        match self.goal {
            Goal::Exact(_) => Err(InflateError::Corrupt("вывод длиннее объявленного размера")),
            Goal::Prefix(_) => {
                self.enough = true;
                Ok(true)
            }
            Goal::Loose(limit) => {
                if self.header != 0 {
                    return Err(InflateError::Corrupt("вывод длиннее объявленного размера"));
                }
                self.read_header(limit)?;
                if self.out.len() >= self.limit {
                    return Err(InflateError::Corrupt("вывод длиннее объявленного размера"));
                }
                Ok(false)
            }
        }
    }

    /// Разобрать заголовок объекта и поставить настоящий предел вывода.
    fn read_header(&mut self, limit: usize) -> Result<(), InflateError> {
        let stop = match self.out.iter().position(|byte| *byte == 0) {
            Some(stop) => stop,
            None => return Err(InflateError::Corrupt("заголовок объекта")),
        };
        let (_, size) = match split_header(&self.out[..stop + 1]) {
            Some(parts) => parts,
            None => return Err(InflateError::Corrupt("заголовок объекта")),
        };
        if size > limit as u64 {
            return Err(InflateError::TooLarge);
        }
        self.header = stop + 1;
        self.limit = stop + 1 + size as usize;
        if self.out.len() > self.limit {
            return Err(InflateError::Corrupt("вывод длиннее объявленного размера"));
        }
        Ok(())
    }

    fn dynamic_tables(&mut self) -> Result<(Huffman, Huffman), InflateError> {
        let literals = self.take(5)? as usize + 257;
        let distances = self.take(5)? as usize + 1;
        let codes = self.take(4)? as usize + 4;
        if literals > 286 || distances > 30 {
            return Err(InflateError::Corrupt("слишком много кодов"));
        }
        let mut lengths = [0u8; 19];
        for index in 0..codes {
            lengths[CODE_ORDER[index]] = self.take(3)? as u8;
        }
        let table = Huffman::build(&lengths, true)?;
        let total = literals + distances;
        let mut all = Vec::with_capacity(total);
        while all.len() < total {
            let symbol = self.decode(&table)?;
            if symbol < 16 {
                all.push(symbol as u8);
                continue;
            }
            let (value, repeat) = if symbol == 16 {
                let previous = match all.last() {
                    Some(previous) => *previous,
                    None => return Err(InflateError::Corrupt("повтор без предыдущей длины")),
                };
                (previous, 3 + self.take(2)?)
            } else if symbol == 17 {
                (0u8, 3 + self.take(3)?)
            } else {
                (0u8, 11 + self.take(7)?)
            };
            if all.len() + repeat as usize > total {
                return Err(InflateError::Corrupt("повтор длин выходит за таблицу"));
            }
            for _ in 0..repeat {
                all.push(value);
            }
        }
        if all[256] == 0 {
            return Err(InflateError::Corrupt("нет кода конца блока"));
        }
        let first = Huffman::build(&all[..literals], false)?;
        let second = Huffman::build(&all[literals..], false)?;
        Ok((first, second))
    }

    fn decode(&mut self, table: &Huffman) -> Result<u16, InflateError> {
        if self.count < 15 {
            self.fill();
        }
        let index = (self.bits & ((1u64 << FAST_BITS) - 1)) as usize;
        let entry = table.fast[index];
        if entry != 0 {
            let length = (entry & 15) as u32;
            if length > self.count {
                return Err(InflateError::Truncated);
            }
            self.bits >>= length;
            self.count -= length;
            return Ok(entry >> 4);
        }
        let mut code = 0i32;
        let mut first = 0i32;
        let mut index = 0i32;
        for length in 1..16usize {
            if length as u32 > self.count {
                return Err(InflateError::Truncated);
            }
            code |= ((self.bits >> (length - 1)) & 1) as i32;
            let count = table.counts[length] as i32;
            if code - count < first {
                self.bits >>= length;
                self.count -= length as u32;
                let at = (index + (code - first)) as usize;
                return match table.symbols.get(at) {
                    Some(symbol) => Ok(*symbol),
                    None => Err(InflateError::Corrupt("неизвестный код")),
                };
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(InflateError::Corrupt("неизвестный код"))
    }

    fn compressed(
        &mut self,
        lengths: &Huffman,
        distances: &Huffman,
        window: usize,
    ) -> Result<(), InflateError> {
        loop {
            let symbol = self.decode(lengths)? as usize;
            if symbol < 256 {
                if self.push(symbol as u8)? {
                    return Ok(());
                }
                continue;
            }
            if symbol == 256 {
                return Ok(());
            }
            let index = symbol - 257;
            if index >= 29 {
                return Err(InflateError::Corrupt("код длины"));
            }
            let length =
                LENGTH_BASE[index] as usize + self.take(LENGTH_EXTRA[index] as u32)? as usize;
            let code = self.decode(distances)? as usize;
            if code >= 30 {
                return Err(InflateError::Corrupt("код расстояния"));
            }
            let distance =
                DISTANCE_BASE[code] as usize + self.take(DISTANCE_EXTRA[code] as u32)? as usize;
            if distance > self.out.len() || distance > window {
                return Err(InflateError::Corrupt("расстояние дальше начала данных"));
            }
            self.copy(distance, length)?;
            if self.enough {
                return Ok(());
            }
        }
    }

    fn copy(&mut self, distance: usize, length: usize) -> Result<(), InflateError> {
        let from = self.out.len() - distance;
        if distance >= length && self.out.len() + length <= self.limit {
            self.out.extend_from_within(from..from + length);
            return Ok(());
        }
        for index in 0..length {
            let byte = self.out[from + index];
            if self.push(byte)? {
                return Ok(());
            }
        }
        Ok(())
    }
}

impl Huffman {
    /// Построить таблицу по длинам кодов. Неполный набор разрешён, как в zlib,
    /// только из одного кода длиной 1 (и не для кодов самих длин).
    fn build(lengths: &[u8], strict: bool) -> Result<Huffman, InflateError> {
        let mut counts = [0u16; 16];
        for length in lengths.iter() {
            counts[(*length & 15) as usize] += 1;
        }
        counts[0] = 0;
        let mut left = 1i32;
        let mut longest = 0;
        for length in 1..16usize {
            left = (left << 1) - counts[length] as i32;
            if left < 0 {
                return Err(InflateError::Corrupt("лишние коды в таблице"));
            }
            if counts[length] > 0 {
                longest = length;
            }
        }
        if longest > 0 && left > 0 && (strict || longest != 1) {
            return Err(InflateError::Corrupt("неполный набор кодов"));
        }
        let mut offsets = [0usize; 16];
        for length in 1..15usize {
            offsets[length + 1] = offsets[length] + counts[length] as usize;
        }
        let mut symbols = vec![0u16; lengths.len()];
        for symbol in 0..lengths.len() {
            let length = (lengths[symbol] & 15) as usize;
            if length != 0 {
                symbols[offsets[length]] = symbol as u16;
                offsets[length] += 1;
            }
        }
        let mut table = Huffman {
            fast: vec![0u16; 1 << FAST_BITS],
            counts,
            symbols,
        };
        table.fill_fast();
        Ok(table)
    }

    fn fill_fast(&mut self) {
        let mut code = 0usize;
        let mut index = 0usize;
        for length in 1..FAST_BITS + 1 {
            for _ in 0..self.counts[length] {
                let symbol = self.symbols[index];
                index += 1;
                // Биты кода идут от старшего, а в потоке младший бит первый.
                let mut reversed = 0usize;
                for bit in 0..length {
                    if code & (1 << bit) != 0 {
                        reversed |= 1 << (length - 1 - bit);
                    }
                }
                let entry = symbol * 16 + length as u16;
                let mut at = reversed;
                while at < self.fast.len() {
                    self.fast[at] = entry;
                    at += 1 << length;
                }
                code += 1;
            }
            code <<= 1;
        }
    }
}

fn fixed_tables() -> Result<(Huffman, Huffman), InflateError> {
    let mut lengths = [8u8; 288];
    for index in 144..256 {
        lengths[index] = 9;
    }
    for index in 256..280 {
        lengths[index] = 7;
    }
    let first = Huffman::build(&lengths, false)?;
    let second = Huffman::build(&[5u8; 32], false)?;
    Ok((first, second))
}

/// Контрольная сумма zlib.
pub fn adler32(data: &[u8]) -> u32 {
    let mut low = 1u32;
    let mut high = 0u32;
    let mut at = 0;
    while at < data.len() {
        // 5552 — сколько слагаемых помещается в u32 без приведения по модулю.
        let end = (at + 5552).min(data.len());
        while at < end {
            low += data[at] as u32;
            high += low;
            at += 1;
        }
        low %= 65521;
        high %= 65521;
    }
    (high << 16) | low
}
