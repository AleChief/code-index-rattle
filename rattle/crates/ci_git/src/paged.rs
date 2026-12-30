//! Чтение больших файлов страницами: pack и его индекс не загружаются целиком.

use std::collections::BTreeMap;
use std::fs::File;
use std::os::unix::fs::FileExt;

use crate::clock::Clock;

/// Размер страницы.
const PAGE: usize = 32 * 1024;
/// Куски от этого размера берёт распаковка: перед ними проверяется срок вызова.
const LARGE: usize = 2 * 1024;
/// Сколько страниц держать в памяти. При переполнении кеш очищается целиком.
const MAX_PAGES: usize = 512;

pub struct PagedFile {
    file: Option<File>,
    /// Содержимое целиком — только для данных, которых нет на диске (тесты).
    memory: Vec<u8>,
    len: u64,
    pages: BTreeMap<u64, Vec<u8>>,
    /// После этого срока файл читается как пустой: распаковка обрывается сама.
    pub clock: Clock,
}

impl PagedFile {
    pub fn open(path: &str) -> Option<PagedFile> {
        let file = File::open(path).ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() {
            return None;
        }
        let len = meta.len();
        Some(PagedFile {
            file: Some(file),
            memory: Vec::new(),
            len,
            pages: BTreeMap::new(),
            clock: Clock::default(),
        })
    }

    pub fn from_bytes(memory: Vec<u8>) -> PagedFile {
        let len = memory.len() as u64;
        PagedFile {
            file: None,
            memory,
            len,
            pages: BTreeMap::new(),
            clock: Clock::default(),
        }
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Дописать к `out` не больше `count` байт с позиции `at`. Возвращает,
    /// сколько прочитано: меньше `count` — конец файла или ошибка чтения.
    pub fn append(&mut self, at: u64, count: usize, out: &mut Vec<u8>) -> usize {
        if at >= self.len || (count >= LARGE && self.clock.is_over()) {
            return 0;
        }
        let left = self.len - at;
        let count = if (count as u64) > left {
            left as usize
        } else {
            count
        };
        if self.file.is_none() {
            let from = at as usize;
            return match self.memory.get(from..from + count) {
                Some(part) => {
                    out.extend_from_slice(part);
                    count
                }
                None => 0,
            };
        }
        let mut done = 0;
        while done < count {
            let position = at + done as u64;
            let number = position / PAGE as u64;
            if !self.load(number) {
                break;
            }
            let page = match self.pages.get(&number) {
                Some(page) => page,
                None => break,
            };
            let from = (position % PAGE as u64) as usize;
            if from >= page.len() {
                break;
            }
            let take = (page.len() - from).min(count - done);
            out.extend_from_slice(&page[from..from + take]);
            done += take;
        }
        done
    }

    /// Ровно `count` байт с позиции `at`.
    pub fn read(&mut self, at: u64, count: usize) -> Option<Vec<u8>> {
        let end = at.checked_add(count as u64)?;
        if end > self.len {
            return None;
        }
        let mut out = Vec::with_capacity(count);
        if self.append(at, count, &mut out) == count {
            Some(out)
        } else {
            None
        }
    }

    /// Большое целое, старший байт первым.
    pub fn u32_at(&mut self, at: u64) -> Option<u32> {
        let raw = self.read(at, 4)?;
        Some(be32(&raw, 0))
    }

    fn load(&mut self, number: u64) -> bool {
        if self.pages.contains_key(&number) {
            return true;
        }
        let at = match number.checked_mul(PAGE as u64) {
            Some(at) if at < self.len => at,
            _ => return false,
        };
        let left = self.len - at;
        let want = if left < PAGE as u64 {
            left as usize
        } else {
            PAGE
        };
        let mut page = vec![0u8; want];
        let mut done = 0;
        let file = match &self.file {
            Some(file) => file,
            None => return false,
        };
        while done < want {
            match file.read_at(&mut page[done..], at + done as u64) {
                Ok(0) => break,
                Ok(read) => done += read.min(want - done),
                Err(_) => return false,
            }
        }
        page.truncate(done);
        if self.pages.len() >= MAX_PAGES {
            self.pages.clear();
        }
        self.pages.insert(number, page);
        true
    }
}

/// Четыре байта с позиции `at`; за концом — ноль.
pub fn be32(raw: &[u8], at: usize) -> u32 {
    let mut value = 0u32;
    for index in 0..4 {
        let byte = match raw.get(at.saturating_add(index)) {
            Some(byte) => *byte,
            None => 0,
        };
        value = (value << 8) | byte as u32;
    }
    value
}

/// Восемь байт с позиции `at`; за концом — ноль.
pub fn be64(raw: &[u8], at: usize) -> u64 {
    let high = be32(raw, at) as u64;
    let low = be32(raw, at.saturating_add(4)) as u64;
    (high << 32) | low
}
