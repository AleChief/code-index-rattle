//! Каноническая форма NFC. Имена файлов выгрузки бывают разложенными (macOS),
//! а в таблицах оригинала полные имена объектов всегда собранные.

use crate::nfc_tables::{CLASSES, COMPOSED, DECOMPOSED};

const HANGUL_FIRST: u32 = 0xAC00;
const HANGUL_COUNT: u32 = 11172;
const LEAD_FIRST: u32 = 0x1100;
const LEAD_COUNT: u32 = 19;
const VOWEL_FIRST: u32 = 0x1161;
const VOWEL_COUNT: u32 = 21;
const TAIL_FIRST: u32 = 0x11A7;
const TAIL_COUNT: u32 = 28;

/// Класс сочетания символа: ноль у самостоятельных.
fn class_of(code: u32) -> u8 {
    if code < 0x300 {
        return 0;
    }
    let mut low = 0usize;
    let mut high = CLASSES.len();
    while low < high {
        let middle = low + (high - low) / 2;
        let (first, last, class) = CLASSES[middle];
        if code < first {
            high = middle;
        } else if code > last {
            low = middle + 1;
        } else {
            return class;
        }
    }
    0
}

fn push_decomposed(code: u32, out: &mut Vec<u32>) {
    if code < 0xC0 {
        out.push(code);
        return;
    }
    if code >= HANGUL_FIRST && code < HANGUL_FIRST + HANGUL_COUNT {
        let place = code - HANGUL_FIRST;
        out.push(LEAD_FIRST + place / (VOWEL_COUNT * TAIL_COUNT));
        out.push(VOWEL_FIRST + place / TAIL_COUNT % VOWEL_COUNT);
        let tail = place % TAIL_COUNT;
        if tail != 0 {
            out.push(TAIL_FIRST + tail);
        }
        return;
    }
    let mut low = 0usize;
    let mut high = DECOMPOSED.len();
    while low < high {
        let middle = low + (high - low) / 2;
        let (from, parts) = DECOMPOSED[middle];
        if code < from {
            high = middle;
        } else if code > from {
            low = middle + 1;
        } else {
            for part in parts {
                if part != 0 {
                    out.push(part);
                }
            }
            return;
        }
    }
    out.push(code);
}

/// Символ, в который складывается пара, или ноль.
fn compose(first: u32, second: u32) -> u32 {
    if first >= LEAD_FIRST && first < LEAD_FIRST + LEAD_COUNT {
        if second >= VOWEL_FIRST && second < VOWEL_FIRST + VOWEL_COUNT {
            let lead = first - LEAD_FIRST;
            let vowel = second - VOWEL_FIRST;
            return HANGUL_FIRST + (lead * VOWEL_COUNT + vowel) * TAIL_COUNT;
        }
        return 0;
    }
    if first >= HANGUL_FIRST && first < HANGUL_FIRST + HANGUL_COUNT {
        let open = (first - HANGUL_FIRST) % TAIL_COUNT == 0;
        if open && second > TAIL_FIRST && second < TAIL_FIRST + TAIL_COUNT {
            return first + (second - TAIL_FIRST);
        }
        return 0;
    }
    let mut low = 0usize;
    let mut high = COMPOSED.len();
    while low < high {
        let middle = low + (high - low) / 2;
        let (a, b, whole) = COMPOSED[middle];
        if (first, second) < (a, b) {
            high = middle;
        } else if (first, second) > (a, b) {
            low = middle + 1;
        } else {
            return whole;
        }
    }
    0
}

/// Расставляет сочетаемые знаки по классам, не меняя порядок равных.
fn reorder(codes: &mut [u32]) {
    let mut at = 0usize;
    while at < codes.len() {
        if class_of(codes[at]) == 0 {
            at += 1;
            continue;
        }
        let start = at;
        while at < codes.len() && class_of(codes[at]) != 0 {
            at += 1;
        }
        // Сортировка устойчивая. Перестановка соседей на длинном ряду знаков из испорченного
        // файла заняла бы минуты.
        codes[start..at].sort_by_key(|code| class_of(*code));
    }
}

fn recompose(codes: &[u32]) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::new();
    // Место последнего самостоятельного символа и класс последнего знака после него.
    let mut starter: Option<usize> = None;
    let mut last_class = 0u8;
    for &code in codes {
        let class = class_of(code);
        if let Some(place) = starter {
            // Знак не заслонён, если между ним и основой нет знака того же
            // или большего класса.
            let adjacent = out.len() == place + 1;
            if adjacent || last_class < class {
                let whole = compose(out[place], code);
                if whole != 0 {
                    out[place] = whole;
                    continue;
                }
            }
        }
        if class == 0 {
            starter = Some(out.len());
        }
        last_class = class;
        out.push(code);
    }
    out
}

/// Приводит текст к NFC.
pub fn nfc(text: &str) -> String {
    let mut plain = true;
    for symbol in text.chars() {
        let code = symbol as u32;
        // Ниже U+0300 всё уже собрано, как и русские буквы.
        if code >= 0x300 && !(code >= 0x400 && code < 0x483) {
            plain = false;
            break;
        }
    }
    if plain {
        return text.to_string();
    }
    let mut codes: Vec<u32> = Vec::new();
    for symbol in text.chars() {
        push_decomposed(symbol as u32, &mut codes);
    }
    reorder(&mut codes);
    let mut out = String::new();
    for code in recompose(&codes) {
        if let Some(symbol) = char::from_u32(code) {
            out.push(symbol);
        }
    }
    out
}
