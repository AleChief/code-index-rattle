//! Нормализация NFC, регистр и символы токенайзера unicode61 (SQLite FTS5).

use crate::tables::{
    COMBINING, COMPOSITIONS, DECOMPOSITIONS, DIACRITIC_BASES, DIACRITIC_KEYS, FOLD_OFFSETS,
    FOLD_RULES, SEPARATORS,
};

/// Символ с кодом `code` или U+FFFD: таблицы содержат только допустимые коды.
fn char_of(code: u32) -> char {
    match char::from_u32(code) {
        Some(c) => c,
        None => '\u{fffd}',
    }
}

/// Номер последней записи, чей ключ не больше `key`.
fn last_not_above(count: usize, key: u32, key_at: fn(usize) -> u32) -> Option<usize> {
    let mut low = 0;
    let mut high = count;
    while low < high {
        let middle = low + (high - low) / 2;
        if key_at(middle) <= key {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    if low == 0 { None } else { Some(low - 1) }
}

fn separator_start(at: usize) -> u32 {
    SEPARATORS[at].0
}
fn fold_start(at: usize) -> u32 {
    FOLD_RULES[at].0
}
fn diacritic_key(at: usize) -> u32 {
    DIACRITIC_KEYS[at]
}
fn decomposition_code(at: usize) -> u32 {
    DECOMPOSITIONS[at].0
}
fn combining_start(at: usize) -> u32 {
    COMBINING[at].0
}
fn composition_first(at: usize) -> u32 {
    COMPOSITIONS[at].0
}

/// Входит ли символ в токен: буквы, цифры, символы частного использования и всё, чего
/// нет в таблицах SQLite, — иероглифы, хангыль, новые письменности.
pub fn is_token_char(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphanumeric();
    }
    let code = c as u32;
    match last_not_above(SEPARATORS.len(), code, separator_start) {
        Some(at) => code > SEPARATORS[at].1,
        None => true,
    }
}

/// Знак диакритики продолжает токен, но начать его не может.
pub fn is_diacritic(c: char) -> bool {
    let code = c as u32;
    if !(768..=817).contains(&code) {
        return false;
    }
    if code < 800 {
        0x0802_9FDFu32 & (1u32 << (code - 768)) != 0
    } else {
        0x0003_61F8u32 & (1u32 << (code - 800)) != 0
    }
}

/// Базовая буква без одного знака диакритики; 0 — символ выпадает из токена.
fn remove_diacritic(code: u32) -> u32 {
    let key = (code << 3) | 7;
    let at = match last_not_above(DIACRITIC_KEYS.len(), key, diacritic_key) {
        Some(at) => at,
        None => return code,
    };
    let base = DIACRITIC_BASES[at];
    if base & 0x80 != 0 {
        return code;
    }
    let entry = DIACRITIC_KEYS[at];
    if code > (entry >> 3) + (entry & 7) {
        code
    } else {
        base & 0x7F
    }
}

/// Нижний регистр по таблицам SQLite.
fn lower_case(code: u32) -> u32 {
    if code < 65536 {
        if let Some(at) = last_not_above(FOLD_RULES.len(), code, fold_start) {
            let (start, flags, count) = FOLD_RULES[at];
            if code < start + count && (flags & 1 & (start ^ code)) == 0 {
                return (code + FOLD_OFFSETS[(flags >> 1) as usize]) & 0xFFFF;
            }
        }
        code
    } else if (66560..66600).contains(&code) {
        code + 40
    } else {
        code
    }
}

/// Символ для поиска по тройкам (токенайзер trigram): регистр снят, диакритика остаётся.
pub fn fold_case(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    char_of(lower_case(c as u32))
}

/// Символ в токене: нижний регистр и снятая диакритика латиницы. `None` — символ
/// пропускается (отдельный знак диакритики).
pub fn fold_token_char(c: char) -> Option<char> {
    if c.is_ascii() {
        return Some(c.to_ascii_lowercase());
    }
    let mut folded = lower_case(c as u32);
    if (c as u32) < 65536 {
        folded = remove_diacritic(folded);
    }
    if folded == 0 {
        None
    } else {
        Some(char_of(folded))
    }
}

fn combining_class(code: u32) -> u32 {
    if code < 768 {
        return 0;
    }
    match last_not_above(COMBINING.len(), code, combining_start) {
        Some(at) if code <= COMBINING[at].1 => COMBINING[at].2,
        _ => 0,
    }
}

const HANGUL_BASE: u32 = 0xAC00;
const HANGUL_L: u32 = 0x1100;
const HANGUL_V: u32 = 0x1161;
const HANGUL_T: u32 = 0x11A7;

/// Полное каноническое разложение одного символа.
fn decompose(code: u32, out: &mut Vec<u32>) {
    if (HANGUL_BASE..HANGUL_BASE + 11172).contains(&code) {
        let syllable = code - HANGUL_BASE;
        out.push(HANGUL_L + syllable / 588);
        out.push(HANGUL_V + (syllable % 588) / 28);
        if syllable % 28 != 0 {
            out.push(HANGUL_T + syllable % 28);
        }
        return;
    }
    // Первая часть раскладывается дальше, вторая — уже неделимая.
    let mut tails: Vec<u32> = Vec::new();
    let mut current = code;
    let mut steps = 0;
    while steps < 8 {
        steps += 1;
        let at = match last_not_above(DECOMPOSITIONS.len(), current, decomposition_code) {
            Some(at) if DECOMPOSITIONS[at].0 == current => at,
            _ => break,
        };
        let (_, first, second) = DECOMPOSITIONS[at];
        if second != 0 {
            tails.push(second);
        }
        current = first;
    }
    out.push(current);
    while let Some(tail) = tails.pop() {
        out.push(tail);
    }
}

/// Знаки между двумя стартовыми символами — по возрастанию класса, устойчиво. Знаков подряд
/// в тексте бывает сколько угодно.
fn order_marks(codes: &mut [u32]) {
    let mut start = 0;
    while start < codes.len() {
        let mut end = start;
        let mut last = 0;
        let mut is_ordered = true;
        while end < codes.len() {
            let class = combining_class(codes[end]);
            if class == 0 {
                break;
            }
            is_ordered = is_ordered && last <= class;
            last = class;
            end += 1;
        }
        if !is_ordered {
            codes[start..end].sort_by(|a, b| combining_class(*a).cmp(&combining_class(*b)));
        }
        start = end + 1;
    }
}

fn compose_pair(first: u32, second: u32) -> Option<u32> {
    if (HANGUL_L..HANGUL_L + 19).contains(&first) && (HANGUL_V..HANGUL_V + 21).contains(&second) {
        return Some(HANGUL_BASE + ((first - HANGUL_L) * 21 + second - HANGUL_V) * 28);
    }
    if (HANGUL_BASE..HANGUL_BASE + 11172).contains(&first)
        && (first - HANGUL_BASE) % 28 == 0
        && (HANGUL_T + 1..HANGUL_T + 28).contains(&second)
    {
        return Some(first + second - HANGUL_T);
    }
    let last = last_not_above(COMPOSITIONS.len(), first, composition_first)?;
    let mut at = last;
    while COMPOSITIONS[at].0 == first {
        if COMPOSITIONS[at].1 == second {
            return Some(COMPOSITIONS[at].2);
        }
        if at == 0 {
            break;
        }
        at -= 1;
    }
    None
}

fn canonical_codes(text: &str) -> Vec<u32> {
    let mut codes = Vec::new();
    for c in text.chars() {
        decompose(c as u32, &mut codes);
    }
    order_marks(&mut codes);
    codes
}

fn text_of(codes: &[u32]) -> String {
    let mut out = String::new();
    for code in codes {
        out.push(char_of(*code));
    }
    out
}

/// Текст, который нормализация заведомо не меняет: коды ниже U+0300 уже в NFC.
fn below_marks(text: &str) -> bool {
    for c in text.chars() {
        if c as u32 >= 0x300 && !(0x0400..=0x0482).contains(&(c as u32)) {
            return false;
        }
    }
    true
}

/// Каноническая составная форма (NFC).
pub fn nfc(text: &str) -> String {
    if below_marks(text) {
        return text.to_string();
    }
    let codes = canonical_codes(text);
    let mut out: Vec<u32> = Vec::new();
    // Место последнего стартового символа в `out` и класс последнего знака после него.
    let mut starter: Option<usize> = None;
    let mut last_class = 0;
    for code in codes {
        let class = combining_class(code);
        if let Some(place) = starter {
            let adjacent = out.len() == place + 1;
            if adjacent || (last_class < class && last_class != 0) {
                if let Some(joined) = compose_pair(out[place], code) {
                    out[place] = joined;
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
    text_of(&out)
}

/// Каноническая разложенная форма (NFD).
pub fn nfd(text: &str) -> String {
    text_of(&canonical_codes(text))
}
