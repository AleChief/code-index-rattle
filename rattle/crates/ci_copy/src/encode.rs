//! Кодировки для атрибута `working-tree-encoding`. Git переводит текст библиотекой iconv;
//! здесь — UTF-16, UTF-32 и однобайтовые, которые знает `ci_git::encoding`.

/// Откуда при чтении известен порядок байтов.
#[derive(Clone, Copy, PartialEq)]
enum Reading {
    Name,
    /// По метке в начале файла.
    Mark,
    /// Читать эту запись git не умеет, только писать.
    Never,
}

/// Многобайтовая форма Юникода.
struct Wide {
    bytes: usize,
    is_big: bool,
    /// Ставить ли метку порядка байтов при записи.
    has_mark: bool,
    reading: Reading,
}

fn wide(name: &str) -> Option<Wide> {
    let upper = name.to_ascii_uppercase();
    let rest = upper.strip_prefix("UTF")?;
    let rest = rest.strip_prefix('-').unwrap_or(rest);
    let (bytes, rest) = match rest.strip_prefix("16") {
        Some(rest) => (2, rest),
        None => (4, rest.strip_prefix("32")?),
    };
    // Без уточнения iconv пишет метку и порядок байтов этой машины.
    let (is_big, has_mark, reading) = match rest {
        "" => (false, true, Reading::Mark),
        "LE" => (false, false, Reading::Name),
        "BE" => (true, false, Reading::Name),
        "LE-BOM" if bytes == 2 => (false, true, Reading::Mark),
        "BE-BOM" if bytes == 2 => (true, true, Reading::Never),
        _ => return None,
    };
    Some(Wide {
        bytes,
        is_big,
        has_mark,
        reading,
    })
}

/// Знаки старшей половины однобайтовой кодировки; 0 — байт не определён.
fn upper_half(name: &str) -> Option<Vec<u32>> {
    // На ASCII отвечает любая известная кодировка.
    ci_git::encoding::to_utf8(b"a", name)?;
    let mut out = Vec::new();
    for byte in 128..=255u8 {
        let mut code = 0;
        if let Some(text) = ci_git::encoding::to_utf8(&[byte], name) {
            if let Ok(text) = std::str::from_utf8(&text) {
                if let Some(letter) = text.chars().next() {
                    code = letter as u32;
                }
            }
        }
        out.push(code);
    }
    Some(out)
}

pub fn is_known(name: &str) -> bool {
    wide(name).is_some() || upper_half(name).is_some()
}

impl Wide {
    fn push(&self, out: &mut Vec<u8>, unit: u32) {
        let bytes = unit.to_be_bytes();
        let part = &bytes[4 - self.bytes..];
        if self.is_big {
            out.extend_from_slice(part);
        } else {
            for byte in part.iter().rev() {
                out.push(*byte);
            }
        }
    }

    fn unit(&self, part: &[u8], is_big: bool) -> u32 {
        let mut out = 0u32;
        for at in 0..part.len() {
            let byte = if is_big {
                part[at]
            } else {
                part[part.len() - 1 - at]
            };
            out = out << 8 | byte as u32;
        }
        out
    }
}

/// `None` — текст не UTF-8 или в этой кодировке его не записать.
pub fn from_utf8(data: &[u8], name: &str) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(data).ok()?;
    let mut out = Vec::with_capacity(data.len());
    if let Some(wide) = wide(name) {
        if wide.has_mark {
            wide.push(&mut out, 0xfeff);
        }
        for letter in text.chars() {
            let code = letter as u32;
            if wide.bytes == 2 && code >= 0x1_0000 {
                let rest = code - 0x1_0000;
                wide.push(&mut out, 0xd800 + (rest >> 10));
                wide.push(&mut out, 0xdc00 + (rest & 0x3ff));
            } else {
                wide.push(&mut out, code);
            }
        }
        return Some(out);
    }
    let table = upper_half(name)?;
    for letter in text.chars() {
        let code = letter as u32;
        if code < 128 {
            out.push(code as u8);
        } else {
            let at = table.iter().position(|other: &u32| *other == code)?;
            out.push(128 + at as u8);
        }
    }
    Some(out)
}

/// `None` — в этой кодировке такого текста не бывает.
pub fn to_utf8(data: &[u8], name: &str) -> Option<Vec<u8>> {
    let wide = match wide(name) {
        Some(wide) => wide,
        None => return ci_git::encoding::to_utf8(data, name),
    };
    if data.len() % wide.bytes != 0 || wide.reading == Reading::Never {
        return None;
    }
    let mut data = data;
    let mut is_big = wide.is_big;
    if wide.reading == Reading::Mark {
        // Без метки git считает файл ошибочным и не переводит.
        let mark = data.get(..wide.bytes)?;
        is_big = if wide.unit(mark, true) == 0xfeff {
            true
        } else if wide.unit(mark, false) == 0xfeff {
            false
        } else {
            return None;
        };
        data = &data[wide.bytes..];
    }
    let mut out = String::with_capacity(data.len());
    let mut at = 0;
    while at < data.len() {
        let mut code = wide.unit(&data[at..at + wide.bytes], is_big);
        at += wide.bytes;
        if wide.bytes == 2 && (0xd800..0xdc00).contains(&code) {
            let low = wide.unit(data.get(at..at + 2)?, is_big);
            if !(0xdc00..0xe000).contains(&low) {
                return None;
            }
            at += 2;
            code = 0x1_0000 + ((code - 0xd800) << 10) + (low - 0xdc00);
        }
        out.push(char::from_u32(code)?);
    }
    Some(out.into_bytes())
}
