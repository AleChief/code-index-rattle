//! Лёгкий список файлов рядом с индексом.
//!
//! Хук запускается на каждый вызов инструмента и спрашивает про один файл, а `ci_index::load`
//! читает оглавление всех файлов. Список отвечает двоичным поиском: несколько коротких чтений.
//!
//! ```text
//! 8 байт     сигнатура CI-FILES
//! u32        версия
//! u32        число записей N
//! u64 × N+1  начало каждой записи от начала файла; последнее — длина файла
//! записи     u64 — сумма остальных байтов записи и её номера, u8 — отдаёт ли read_file
//!            содержимое, i64 — mtime, путь до конца записи
//! ```
//!
//! Числа — little-endian, записи — по возрастанию байтов пути, как в индексе. Испорченная на
//! диске запись — ошибка, а не чужой ответ: поиск проверяет каждую, которую читает.
//!
//! `ci_index::save` удаляет старый список, сохраняет индекс и только потом пишет новый список.
//! Поэтому существующий список всегда относится к лежащему рядом индексу, а обрыв оставляет
//! индекс без списка, и хук откроет сам индекс. Писатель один: он держит блокировку
//! `ci_base::paths::OS_LOCK_FILE`.

use ci_base::info::FileInfo;
use ci_words::pages::checksum;
use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;
use std::sync::Arc;

const SIGNATURE: [u8; 8] = *b"CI-FILES";
const VERSION: u32 = 2;
const HEADER: u64 = 16;
/// Сумма записи.
const SUM: u64 = 8;
/// Сумма, признак и mtime перед путём.
const FIXED: u64 = SUM + 9;
/// Длиннее пути не бывают: в Linux предел — 4096 байт.
const MAX_RECORD: u64 = 65_536;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Listed {
    /// Отдаст ли `read_file` содержимое.
    pub is_served: bool,
    /// Unix-секунды.
    pub mtime: i64,
}

/// Отдаст ли `read_file` содержимое файла. У файла больше предела кода текст есть,
/// только если его язык индексируется дважды.
pub fn is_readable(entry: &FileInfo) -> bool {
    !entry.oversize || entry.also_text
}

pub fn encode(files: &[Arc<FileInfo>]) -> Vec<u8> {
    let count = files.len();
    let mut records: Vec<u8> = Vec::new();
    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(&SIGNATURE);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&(count as u32).to_le_bytes());
    let first = HEADER + 8 * (count as u64 + 1);
    let mut record: Vec<u8> = Vec::new();
    let mut at = 0;
    for entry in files {
        out.extend_from_slice(&(first + records.len() as u64).to_le_bytes());
        record.clear();
        record.push(if is_readable(entry) { 1 } else { 0 });
        record.extend_from_slice(&entry.mtime.to_le_bytes());
        record.extend_from_slice(entry.path.as_bytes());
        records.extend_from_slice(&checksum(&record, at).to_le_bytes());
        records.extend_from_slice(&record);
        at += 1;
    }
    out.extend_from_slice(&(first + records.len() as u64).to_le_bytes());
    out.extend_from_slice(&records);
    out
}

pub struct FileList {
    file: File,
    count: u64,
    size: u64,
}

fn damaged() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "список файлов индекса повреждён",
    )
}

fn number(bytes: &[u8], at: usize) -> u64 {
    let mut value = [0u8; 8];
    let mut i = 0;
    while i < 8 && at + i < bytes.len() {
        value[i] = bytes[at + i];
        i += 1;
    }
    u64::from_le_bytes(value)
}

impl FileList {
    pub fn open(path: &str) -> io::Result<FileList> {
        let file = File::open(path)?;
        let size = file.metadata()?.len();
        let mut header = [0u8; 16];
        file.read_exact_at(&mut header, 0)?;
        // Версия и число записей лежат в одном u64: младшая половина — версия.
        let numbers = number(&header, 8);
        let count = numbers >> 32;
        if header[..8] != SIGNATURE || numbers & 0xFFFF_FFFF != VERSION as u64 {
            return Err(damaged());
        }
        let first = HEADER + 8 * (count + 1);
        if first > size {
            return Err(damaged());
        }
        // Записи начинаются сразу за оглавлением: так видно и испорченное число записей.
        let mut start = [0u8; 8];
        file.read_exact_at(&mut start, HEADER)?;
        if number(&start, 0) != first {
            return Err(damaged());
        }
        Ok(FileList { file, count, size })
    }

    /// Запись о файле `path` или `None`, если в индексе его нет.
    pub fn find(&self, path: &str) -> io::Result<Option<Listed>> {
        let wanted = path.as_bytes();
        let mut low = 0;
        let mut high = self.count;
        while low < high {
            let middle = low + (high - low) / 2;
            let record = self.record(middle)?;
            let found = &record[FIXED as usize..];
            if found == wanted {
                return Ok(Some(Listed {
                    is_served: record[SUM as usize] == 1,
                    mtime: number(&record, SUM as usize + 1) as i64,
                }));
            }
            if found < wanted {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        Ok(None)
    }

    /// Запись целиком, не короче `FIXED`. `at` меньше числа записей.
    fn record(&self, at: u64) -> io::Result<Vec<u8>> {
        let mut bounds = [0u8; 16];
        self.file.read_exact_at(&mut bounds, HEADER + 8 * at)?;
        let start = number(&bounds, 0);
        let end = number(&bounds, 8);
        if start > end || end > self.size || end - start < FIXED || end - start > MAX_RECORD {
            return Err(damaged());
        }
        let mut record = vec![0u8; (end - start) as usize];
        self.file.read_exact_at(&mut record, start)?;
        if number(&record, 0) != checksum(&record[SUM as usize..], at) {
            return Err(damaged());
        }
        Ok(record)
    }
}
