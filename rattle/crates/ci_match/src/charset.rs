//! Наборы символов: отсортированные непересекающиеся диапазоны кодов.

use crate::unicode_tables::{
    ARABIC, ARMENIAN, CATEGORIES, CYRILLIC, FOLD, GEORGIAN, GREEK, HAN, HEBREW, LATIN, SPACE, WORD,
};

pub const MAX_CODE: u32 = 0x10FFFF;

/// Диапазон кодов, оба конца включительно.
pub type Range = (u32, u32);

/// Сортирует и сливает пересекающиеся и соседние диапазоны.
pub fn normalize(ranges: &mut Vec<Range>) {
    ranges.sort_unstable();
    let mut out: Vec<Range> = Vec::with_capacity(ranges.len());
    for &(low, high) in ranges.iter() {
        if let Some(last) = out.last_mut()
            && low <= last.1.saturating_add(1)
        {
            if high > last.1 {
                last.1 = high;
            }
            continue;
        }
        out.push((low, high));
    }
    *ranges = out;
}

/// Дополнение до `0..=max`. Вход должен быть нормализован.
pub fn negate(ranges: &[Range], max: u32) -> Vec<Range> {
    let mut out = Vec::new();
    let mut next = 0;
    for &(low, high) in ranges {
        if low > next {
            out.push((next, low - 1));
        }
        next = high.saturating_add(1);
    }
    if next <= max {
        out.push((next, max));
    }
    out
}

pub fn intersect(a: &[Range], b: &[Range]) -> Vec<Range> {
    let mut out = Vec::new();
    let mut i = 0;
    let mut j = 0;
    while i < a.len() && j < b.len() {
        let low = a[i].0.max(b[j].0);
        let high = a[i].1.min(b[j].1);
        if low <= high {
            out.push((low, high));
        }
        if a[i].1 < b[j].1 {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

pub fn difference(a: &[Range], b: &[Range]) -> Vec<Range> {
    intersect(a, &negate(b, MAX_CODE))
}

pub fn symmetric_difference(a: &[Range], b: &[Range]) -> Vec<Range> {
    let common = intersect(a, b);
    let mut all = a.to_vec();
    all.extend_from_slice(b);
    normalize(&mut all);
    difference(&all, &common)
}

/// Добавляет символы, равные имеющимся без учёта регистра.
pub fn fold_unicode(ranges: &mut Vec<Range>) {
    let table: &[u32] = FOLD;
    let mut added: Vec<Range> = Vec::new();
    let mut at = 0;
    for &(low, high) in ranges.iter() {
        // таблица длинная, а набор чаще всего короткий: до начала — делением пополам
        at = at.max(first_fold(table, low));
        while at + 1 < table.len() && table[at] <= high {
            added.push((table[at + 1], table[at + 1]));
            at += 2;
        }
    }
    if !added.is_empty() {
        ranges.extend_from_slice(&added);
        normalize(ranges);
    }
}

/// Место первой пары в `FOLD`, чей код не меньше `code`.
fn first_fold(table: &[u32], code: u32) -> usize {
    let mut low = 0;
    let mut high = table.len() / 2;
    while low < high {
        let middle = low + (high - low) / 2;
        if table[middle * 2] < code {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    low * 2
}

/// То же для латиницы ASCII — режим `(?-u)`.
pub fn fold_ascii(ranges: &mut Vec<Range>) {
    let mut added: Vec<Range> = Vec::new();
    for &(low, high) in ranges.iter() {
        let (a, b) = (low.max(0x41), high.min(0x5A));
        if a <= b {
            added.push((a + 32, b + 32));
        }
        let (a, b) = (low.max(0x61), high.min(0x7A));
        if a <= b {
            added.push((a - 32, b - 32));
        }
    }
    if !added.is_empty() {
        ranges.extend_from_slice(&added);
        normalize(ranges);
    }
}

fn from_table(table: &[u32]) -> Vec<Range> {
    let mut out = Vec::with_capacity(table.len() / 2);
    let mut i = 0;
    while i + 1 < table.len() {
        out.push((table[i], table[i + 1]));
        i += 2;
    }
    out
}

pub fn word() -> Vec<Range> {
    from_table(WORD)
}

pub fn space() -> Vec<Range> {
    from_table(SPACE)
}

pub fn digit() -> Vec<Range> {
    categories(1 << ND)
}

/// Класс ASCII из `[[:имя:]]`; он же `\d`, `\s`, `\w` в режиме `(?-u)`.
pub fn ascii_class(name: &str) -> Option<Vec<Range>> {
    let ranges: &[Range] = match name {
        "alnum" => &[(0x30, 0x39), (0x41, 0x5A), (0x61, 0x7A)],
        "alpha" => &[(0x41, 0x5A), (0x61, 0x7A)],
        "ascii" => &[(0, 0x7F)],
        "blank" => &[(9, 9), (0x20, 0x20)],
        "cntrl" => &[(0, 0x1F), (0x7F, 0x7F)],
        "digit" => &[(0x30, 0x39)],
        "graph" => &[(0x21, 0x7E)],
        "lower" => &[(0x61, 0x7A)],
        "print" => &[(0x20, 0x7E)],
        "punct" => &[(0x21, 0x2F), (0x3A, 0x40), (0x5B, 0x60), (0x7B, 0x7E)],
        "space" => &[(9, 13), (0x20, 0x20)],
        "upper" => &[(0x41, 0x5A)],
        "word" => &[(0x30, 0x39), (0x41, 0x5A), (0x5F, 0x5F), (0x61, 0x7A)],
        "xdigit" => &[(0x30, 0x39), (0x41, 0x46), (0x61, 0x66)],
        _ => return None,
    };
    Some(ranges.to_vec())
}

// Номера категорий в таблице CATEGORIES: порядок задан генератором.
const ND: u32 = 8;
const LETTERS: u32 = 0b1_1111;
const CASED: u32 = 0b111;
const MARKS: u32 = 0b111 << 5;
const NUMBERS: u32 = 0b111 << 8;
const PUNCTUATION: u32 = 0b111_1111 << 11;
const SYMBOLS: u32 = 0b1111 << 18;
const SEPARATORS: u32 = 0b111 << 22;
const OTHER: u32 = 0b1111 << 25;
const UNASSIGNED: u32 = 1 << 28;

/// Объединение категорий по битовой маске их номеров.
fn categories(mask: u32) -> Vec<Range> {
    let table: &[u32] = CATEGORIES;
    let mut out: Vec<Range> = Vec::new();
    for i in 0..table.len() {
        let entry = table[i];
        if mask >> (entry % 32) & 1 == 0 {
            continue;
        }
        let low = entry / 32;
        let high = if i + 1 < table.len() {
            table[i + 1] / 32 - 1
        } else {
            MAX_CODE
        };
        if let Some(last) = out.last_mut()
            && last.1 + 1 == low
        {
            last.1 = high;
            continue;
        }
        out.push((low, high));
    }
    out
}

/// Маска категорий по нормализованному имени. Суррогатов нет, как и в `regex`.
fn category_mask(name: &str) -> Option<u32> {
    Some(match name {
        "l" | "letter" => LETTERS,
        "lc" | "casedletter" => CASED,
        "lu" | "uppercaseletter" => 1,
        "ll" | "lowercaseletter" => 1 << 1,
        "lt" | "titlecaseletter" => 1 << 2,
        "lm" | "modifierletter" => 1 << 3,
        "lo" | "otherletter" => 1 << 4,
        "m" | "mark" | "combiningmark" => MARKS,
        "mn" | "nonspacingmark" => 1 << 5,
        "mc" | "spacingmark" => 1 << 6,
        "me" | "enclosingmark" => 1 << 7,
        "n" | "number" => NUMBERS,
        "nd" | "decimalnumber" | "digit" => 1 << ND,
        "nl" | "letternumber" => 1 << 9,
        "no" | "othernumber" => 1 << 10,
        "p" | "punctuation" | "punct" => PUNCTUATION,
        "pc" | "connectorpunctuation" => 1 << 11,
        "pd" | "dashpunctuation" => 1 << 12,
        "ps" | "openpunctuation" => 1 << 13,
        "pe" | "closepunctuation" => 1 << 14,
        "pi" | "initialpunctuation" => 1 << 15,
        "pf" | "finalpunctuation" => 1 << 16,
        "po" | "otherpunctuation" => 1 << 17,
        "s" | "symbol" => SYMBOLS,
        "sm" | "mathsymbol" => 1 << 18,
        "sc" | "currencysymbol" => 1 << 19,
        "sk" | "modifiersymbol" => 1 << 20,
        "so" | "othersymbol" => 1 << 21,
        "z" | "separator" => SEPARATORS,
        "zs" | "spaceseparator" => 1 << 22,
        "zl" | "lineseparator" => 1 << 23,
        "zp" | "paragraphseparator" => 1 << 24,
        "c" | "other" => OTHER,
        "cc" | "control" | "cntrl" => 1 << 25,
        "cf" | "format" => 1 << 26,
        "co" | "privateuse" => 1 << 27,
        "cn" | "unassigned" => UNASSIGNED,
        _ => return None,
    })
}

fn category(name: &str) -> Option<Vec<Range>> {
    match name {
        "any" => return Some(vec![(0, MAX_CODE)]),
        "ascii" => return Some(vec![(0, 0x7F)]),
        "assigned" => return Some(negate(&categories(UNASSIGNED), MAX_CODE)),
        _ => {}
    }
    category_mask(name).map(categories)
}

fn script(name: &str) -> Option<Vec<Range>> {
    let table: &[u32] = match name {
        "cyrillic" | "cyrl" => CYRILLIC,
        "latin" | "latn" => LATIN,
        "greek" | "grek" => GREEK,
        "han" | "hani" => HAN,
        "arabic" | "arab" => ARABIC,
        "hebrew" | "hebr" => HEBREW,
        "armenian" | "armn" => ARMENIAN,
        "georgian" | "geor" => GEORGIAN,
        _ => return None,
    };
    Some(from_table(table))
}

/// Имена свойств сравниваются без регистра, пробелов, `_`, `-` и приставки `is`.
fn normalize_name(name: &str) -> String {
    let bytes = name.as_bytes();
    let has_is = bytes.len() >= 2 && bytes[0] | 32 == b'i' && bytes[1] | 32 == b's';
    let mut out = String::new();
    for i in (if has_is { 2 } else { 0 })..bytes.len() {
        let byte = bytes[i];
        if byte < 0x80 && byte != b' ' && byte != b'_' && byte != b'-' {
            out.push(byte.to_ascii_lowercase() as char);
        }
    }
    if has_is && out == "c" {
        // `isc` — сокращение ISO_Comment, а не категория C с приставкой
        return String::from("isc");
    }
    out
}

/// `\p{имя}` и `\p{свойство=значение}`. `None` — свойства нет или оно не поддержано.
pub fn property(name: &str, value: Option<&str>) -> Option<Vec<Range>> {
    let name = normalize_name(name);
    let Some(value) = value else {
        if matches!(name.as_str(), "space" | "wspace" | "whitespace") {
            return Some(space());
        }
        return match category(name.as_str()) {
            Some(ranges) => Some(ranges),
            None => script(name.as_str()),
        };
    };
    let value = normalize_name(value);
    match name.as_str() {
        "gc" | "generalcategory" => category(value.as_str()),
        "sc" | "script" => script(value.as_str()),
        _ => None,
    }
}
