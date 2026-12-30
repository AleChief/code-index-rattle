//! Имя объекта git: 20 байт SHA-1.

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Oid {
    pub bytes: [u8; 20],
}

impl Oid {
    /// Нулевое имя: так в журналах ссылок записано «объекта нет».
    pub fn zero() -> Oid {
        Oid { bytes: [0u8; 20] }
    }

    pub fn is_zero(&self) -> bool {
        self.bytes == [0u8; 20]
    }

    /// Ровно двадцать байт; любая другая длина — `None`.
    pub fn from_slice(raw: &[u8]) -> Option<Oid> {
        if raw.len() != 20 {
            return None;
        }
        let mut bytes = [0u8; 20];
        bytes.copy_from_slice(raw);
        Some(Oid { bytes })
    }

    /// Двадцать байт, начиная с `at`.
    pub fn at(raw: &[u8], at: usize) -> Option<Oid> {
        let end = at.checked_add(20)?;
        Oid::from_slice(raw.get(at..end)?)
    }

    /// Ровно сорок шестнадцатеричных цифр в любом регистре.
    pub fn from_hex(text: &[u8]) -> Option<Oid> {
        if text.len() != 40 {
            return None;
        }
        let mut bytes = [0u8; 20];
        for index in 0..20 {
            let high = hex_value(text[index * 2])?;
            let low = hex_value(text[index * 2 + 1])?;
            bytes[index] = high * 16 + low;
        }
        Some(Oid { bytes })
    }

    pub fn to_hex(&self) -> String {
        let mut out = String::with_capacity(40);
        for index in 0..20 {
            out.push(hex_digit(self.bytes[index] >> 4));
            out.push(hex_digit(self.bytes[index] & 15));
        }
        out
    }

    /// Шестнадцатеричная цифра с номером `index` (0..40).
    pub fn nibble(&self, index: usize) -> u8 {
        let byte = match self.bytes.get(index / 2) {
            Some(byte) => *byte,
            None => return 0,
        };
        if index % 2 == 0 { byte >> 4 } else { byte & 15 }
    }

    /// Совпадают ли первые `len` шестнадцатеричных цифр.
    pub fn same_prefix(&self, other: &Oid, len: usize) -> bool {
        self.common_prefix(other) >= len.min(40)
    }

    /// Сколько первых шестнадцатеричных цифр совпадает.
    pub fn common_prefix(&self, other: &Oid) -> usize {
        let mut index = 0;
        while index < 40 && self.nibble(index) == other.nibble(index) {
            index += 1;
        }
        index
    }
}

pub fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn hex_digit(value: u8) -> char {
    let value = value & 15;
    if value < 10 {
        (b'0' + value) as char
    } else {
        (b'a' + value - 10) as char
    }
}
