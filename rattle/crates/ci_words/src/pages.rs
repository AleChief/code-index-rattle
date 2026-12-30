//! Файл из страниц: у каждой своя контрольная сумма, поэтому читать можно любой участок,
//! а испорченный обнаружится при чтении. Тот же вид у данных в памяти.
//!
//! Страница — `PAYLOAD` байтов данных и сумма; последняя короче. Смещения снаружи — без
//! учёта сумм. После страниц — концовка: длина данных, начало оглавления, сумма концовки
//! и отпечаток, SHA-256 оглавления и сумм всех страниц. Отпечаток — последние байты файла.

use crate::bytes::fits;
use std::fs::File;
use std::io::{self, Write};
use std::os::unix::fs::FileExt;

const PAGE: usize = 4096;
const SUM: usize = 8;
const PAYLOAD: usize = PAGE - SUM;
/// Длина отпечатка в конце файла.
pub const PRINT: usize = 32;
const ENDING: usize = 8 + 8 + SUM + PRINT;
/// Столько готовых страниц копится перед записью.
const BUFFER: usize = 1 << 20;

const PRIME: u64 = 0x9E37_79B9_7F4A_7C15;

/// 64-разрядная сумма. Правка байтов внутри одного слова (восемь байтов) её меняет: это контракт `detects`
/// у `ci_proved::checksum`. `seed` — номер страницы: переставленные страницы тоже видны.
pub fn checksum(bytes: &[u8], seed: u64) -> u64 {
    ci_proved::checksum(bytes, seed)
}

/// Байтов на диске у данных такой длины, без концовки.
fn stored(len: u64) -> u64 {
    len + len.div_ceil(PAYLOAD as u64) * SUM as u64
}

fn damaged(about: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, about)
}

/// Куда идут готовые страницы.
enum Target {
    File(File),
    Memory,
}

/// Пишет данные подряд; уже записанное не меняется.
pub struct PageWriter {
    target: Target,
    out: Vec<u8>,
    page: Vec<u8>,
    pages: u64,
    /// Сумма сумм страниц.
    sums: u64,
}

impl PageWriter {
    pub fn to_file(file: File) -> PageWriter {
        PageWriter::new(Target::File(file))
    }

    pub fn to_memory() -> PageWriter {
        PageWriter::new(Target::Memory)
    }

    fn new(target: Target) -> PageWriter {
        PageWriter {
            target,
            out: Vec::new(),
            page: Vec::with_capacity(PAYLOAD),
            pages: 0,
            sums: 0,
        }
    }

    /// Куда попадёт следующий байт.
    pub fn position(&self) -> u64 {
        self.pages * PAYLOAD as u64 + self.page.len() as u64
    }

    pub fn put(&mut self, bytes: &[u8]) -> io::Result<()> {
        let mut at = 0;
        while at < bytes.len() {
            let size = (PAYLOAD - self.page.len()).min(bytes.len() - at);
            self.page.extend_from_slice(&bytes[at..at + size]);
            at += size;
            if self.page.len() == PAYLOAD {
                self.end_page()?;
            }
        }
        Ok(())
    }

    fn end_page(&mut self) -> io::Result<()> {
        let sum = checksum(&self.page, self.pages);
        self.out.extend_from_slice(&self.page);
        self.out.extend_from_slice(&sum.to_le_bytes());
        self.page.clear();
        self.pages += 1;
        self.sums = (self.sums ^ sum).wrapping_mul(PRIME);
        if self.out.len() >= BUFFER {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Target::File(file) = &mut self.target {
            file.write_all(&self.out)?;
            self.out.clear();
        }
        Ok(())
    }

    /// Дописывает оглавление и концовку. `print` считает отпечаток. Возвращает файл, если
    /// данные шли в него, а иначе сами данные.
    pub fn finish(
        mut self,
        head: &[u8],
        print: fn(&[u8]) -> [u8; PRINT],
    ) -> io::Result<(Option<File>, Vec<u8>)> {
        let head_at = self.position();
        self.put(head)?;
        let len = self.position();
        if !self.page.is_empty() {
            self.end_page()?;
        }
        let mut ending = Vec::new();
        ending.extend_from_slice(&len.to_le_bytes());
        ending.extend_from_slice(&head_at.to_le_bytes());
        let mut signed = head.to_vec();
        signed.extend_from_slice(&self.sums.to_le_bytes());
        let print = print(&signed);
        let sum = checksum(&print, checksum(&ending, 0));
        ending.extend_from_slice(&sum.to_le_bytes());
        ending.extend_from_slice(&print);
        self.out.extend_from_slice(&ending);
        self.flush()?;
        match self.target {
            Target::File(file) => Ok((Some(file), Vec::new())),
            Target::Memory => Ok((None, self.out)),
        }
    }
}

enum Store {
    File(File),
    Memory(Vec<u8>),
}

/// Готовый файл или такие же данные в памяти. Открытый файл читается и после того, как на
/// его место переименовали другой.
pub struct Pages {
    store: Store,
    len: u64,
    head_at: u64,
    print: [u8; PRINT],
}

fn number(bytes: &[u8]) -> u64 {
    let mut value = 0;
    for byte in bytes.iter().rev() {
        value = (value << 8) | *byte as u64;
    }
    value
}

impl Pages {
    pub fn from_file(file: File) -> io::Result<Pages> {
        let size = file.metadata()?.len();
        Pages::new(Store::File(file), size)
    }

    pub fn from_memory(bytes: Vec<u8>) -> io::Result<Pages> {
        let size = bytes.len() as u64;
        Pages::new(Store::Memory(bytes), size)
    }

    fn new(store: Store, size: u64) -> io::Result<Pages> {
        let mut pages = Pages {
            store,
            len: 0,
            head_at: 0,
            print: [0; PRINT],
        };
        if size < ENDING as u64 {
            return Err(damaged("файл оборван"));
        }
        let ending = pages.raw(size - ENDING as u64, ENDING)?;
        pages.print.copy_from_slice(&ending[ENDING - PRINT..]);
        let sum = checksum(&pages.print, checksum(&ending[..16], 0));
        if sum != number(&ending[16..24]) {
            return Err(damaged("контрольная сумма не совпала"));
        }
        pages.len = number(&ending[..8]);
        pages.head_at = number(&ending[8..16]);
        // Длина не больше размера, поэтому `stored` не переполнится.
        if pages.len > size
            || pages.head_at > pages.len
            || stored(pages.len) + ENDING as u64 != size
        {
            return Err(damaged("файл оборван"));
        }
        Ok(pages)
    }

    fn raw(&self, at: u64, len: usize) -> io::Result<Vec<u8>> {
        match &self.store {
            Store::File(file) => {
                let mut bytes = vec![0; len];
                file.read_exact_at(&mut bytes, at)?;
                Ok(bytes)
            }
            Store::Memory(bytes) => {
                let at = at as usize;
                match bytes.get(at..at + len) {
                    Some(part) => Ok(part.to_vec()),
                    None => Err(damaged("файл оборван")),
                }
            }
        }
    }

    /// Отпечаток содержимого.
    pub fn print(&self) -> [u8; PRINT] {
        self.print
    }

    /// Длина данных вместе с оглавлением.
    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn head(&self) -> io::Result<Vec<u8>> {
        self.read(self.head_at, (self.len - self.head_at) as usize)
    }

    /// Участок данных. Суммы всех задетых страниц сверены.
    pub fn read(&self, at: u64, len: usize) -> io::Result<Vec<u8>> {
        if !fits(at, len as u64, self.len) {
            return Err(damaged("участок за концом файла"));
        }
        if len == 0 {
            return Ok(Vec::new());
        }
        let payload = PAYLOAD as u64;
        let first = at / payload;
        let last = (at + len as u64 - 1) / payload;
        let start = first * PAGE as u64;
        let end = ((last + 1) * PAGE as u64).min(stored(self.len));
        let raw = self.raw(start, (end - start) as usize)?;
        let mut out = Vec::with_capacity(len);
        let mut skip = (at - first * payload) as usize;
        let mut page = first;
        for stored in raw.chunks(PAGE) {
            if stored.len() < SUM {
                return Err(damaged("файл оборван"));
            }
            let (data, sum) = stored.split_at(stored.len() - SUM);
            if checksum(data, page) != number(sum) {
                return Err(damaged("контрольная сумма не совпала"));
            }
            let stop = data.len().min(skip + len - out.len());
            if skip < stop {
                out.extend_from_slice(&data[skip..stop]);
            }
            skip = 0;
            page += 1;
        }
        if out.len() != len {
            return Err(damaged("файл оборван"));
        }
        Ok(out)
    }

    /// Копирует всё как есть вместе с суммами и концовкой.
    pub fn copy_to(&self, output: &mut File) -> io::Result<()> {
        let size = stored(self.len) + ENDING as u64;
        let mut at = 0;
        while at < size {
            let part = (size - at).min(BUFFER as u64);
            output.write_all(&self.raw(at, part as usize)?)?;
            at += part;
        }
        Ok(())
    }

    /// Сверяет суммы всех страниц.
    pub fn verify(&self) -> io::Result<()> {
        let mut at = 0;
        let step = (256 * PAYLOAD) as u64;
        while at < self.len {
            let size = step.min(self.len - at);
            self.read(at, size as usize)?;
            at += size;
        }
        Ok(())
    }
}
