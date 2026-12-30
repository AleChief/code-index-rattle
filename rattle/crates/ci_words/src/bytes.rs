//! Числа и строки в двоичном файле: числа — LEB128, строки — длина и UTF-8.
//!
//! Чтение файлу не доверяет: длина сверяется с остатком до выделения памяти.

pub use ci_proved::put_number;
use ci_proved::take_number;

pub fn put_size(out: &mut Vec<u8>, value: usize) {
    put_number(out, value as u64);
}

/// Число со знаком: малые по модулю занимают байт.
pub fn put_signed(out: &mut Vec<u8>, value: i64) {
    put_number(out, ((value as u64) << 1) ^ ((value >> 63) as u64));
}

pub fn put_flag(out: &mut Vec<u8>, value: bool) {
    out.push(if value { 1 } else { 0 });
}

pub fn put_text(out: &mut Vec<u8>, text: &str) {
    put_size(out, text.len());
    out.extend_from_slice(text.as_bytes());
}

pub fn put_optional(out: &mut Vec<u8>, text: &Option<String>) {
    match text {
        Some(text) => {
            put_flag(out, true);
            put_text(out, text.as_str());
        }
        None => put_flag(out, false),
    }
}

pub type Read<T> = Result<T, &'static str>;

/// Лежит ли участок внутри файла длиной `total`.
pub fn fits(at: u64, len: u64, total: u64) -> bool {
    at <= total && len <= total - at
}

pub struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader { bytes, at: 0 }
    }

    pub fn position(&self) -> usize {
        self.at
    }

    pub fn left(&self) -> usize {
        self.bytes.len() - self.at
    }

    pub fn is_done(&self) -> bool {
        self.at >= self.bytes.len()
    }

    pub fn byte(&mut self) -> Read<u8> {
        match self.bytes.get(self.at) {
            Some(byte) => {
                self.at += 1;
                Ok(*byte)
            }
            None => Err("данные оборваны"),
        }
    }

    pub fn number(&mut self) -> Read<u64> {
        match take_number(self.bytes, self.at) {
            Some((value, next)) => {
                self.at = next;
                Ok(value)
            }
            None => Err("число оборвано или слишком велико"),
        }
    }

    pub fn size(&mut self) -> Read<usize> {
        match usize::try_from(self.number()?) {
            Ok(value) => Ok(value),
            Err(_) => Err("слишком большое число"),
        }
    }

    /// Число, которое в настоящих данных всегда меньше четырёх миллиардов: номер строки
    /// файла. Такие числа можно складывать без проверок.
    pub fn small(&mut self) -> Read<usize> {
        match u32::try_from(self.number()?) {
            Ok(value) => Ok(value as usize),
            Err(_) => Err("слишком большое число"),
        }
    }

    pub fn signed(&mut self) -> Read<i64> {
        let value = self.number()?;
        Ok(((value >> 1) as i64) ^ -((value & 1) as i64))
    }

    pub fn flag(&mut self) -> Read<bool> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err("неверный признак"),
        }
    }

    pub fn take(&mut self, len: usize) -> Read<&'a [u8]> {
        if len > self.left() {
            return Err("строка длиннее данных");
        }
        let bytes = self.bytes;
        let start = self.at;
        self.at += len;
        Ok(&bytes[start..start + len])
    }

    pub fn text(&mut self) -> Read<&'a str> {
        let len = self.size()?;
        match std::str::from_utf8(self.take(len)?) {
            Ok(text) => Ok(text),
            Err(_) => Err("строка не в UTF-8"),
        }
    }

    pub fn string(&mut self) -> Read<String> {
        Ok(self.text()?.to_string())
    }

    pub fn optional(&mut self) -> Read<Option<String>> {
        if self.flag()? {
            Ok(Some(self.string()?))
        } else {
            Ok(None)
        }
    }

    /// Длина списка, элемент которого занимает не меньше `least` байтов.
    pub fn count(&mut self, least: usize) -> Read<usize> {
        let count = self.size()?;
        if count > self.left() / least.max(1) {
            return Err("список длиннее данных");
        }
        Ok(count)
    }
}
