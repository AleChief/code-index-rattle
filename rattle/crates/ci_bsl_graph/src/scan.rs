//! Построчный разбор модуля: код отдельно, содержимое строковых литералов отдельно.

use crate::meta_forms::MetaMaps;
use crate::names::{is_name, is_word, lower_slice, slice};

/// Стоит в коде на месте литерала. По номеру маркера находится его содержимое.
pub const STRING_MARKER: char = '\u{0}';

/// Одна строка модуля.
pub struct ScannedLine {
    /// Код без литералов и комментариев, посимвольно.
    pub code: Vec<char>,
    /// Содержимое литералов: их столько же, сколько маркеров в `code`.
    pub strings: Vec<String>,
    /// Литерал продолжается на следующей строке.
    pub in_string: bool,
}

/// `in_string` — открыт ли литерал с прошлой строки.
///
/// Внутри многострочного литерала строка, начатая с `//`, закомментирована целиком;
/// в строке, начатой с `|`, фрагмент кончается перед `//` вне константы запроса
/// (`""…""`), но закрывающая кавычка действует и после `//`.
pub fn scan_line(raw: &str, in_string: bool) -> ScannedLine {
    let head = raw.trim_start();
    if in_string && head.starts_with("//") {
        return ScannedLine {
            code: vec![STRING_MARKER],
            strings: vec![String::new()],
            in_string: true,
        };
    }
    let chars: Vec<char> = raw.chars().collect();
    let count = chars.len();
    let mut inside = in_string;
    let mut continuation = in_string && head.starts_with('|');
    let mut in_query_constant = false;
    let mut query_comment: Option<usize> = None;
    let mut code = Vec::new();
    let mut strings = Vec::new();
    let mut start = 0;
    if inside {
        code.push(STRING_MARKER);
    }
    let mut i = 0;
    while i < count {
        let c = chars[i];
        let next = if i + 1 < count { chars[i + 1] } else { '\n' };
        if inside {
            if c == '"' {
                if next == '"' {
                    in_query_constant = !in_query_constant;
                    i += 2;
                    continue;
                }
                strings.push(slice(&chars, start, query_comment.unwrap_or(i)));
                query_comment = None;
                inside = false;
                continuation = false;
            } else if continuation
                && !in_query_constant
                && query_comment.is_none()
                && c == '/'
                && next == '/'
            {
                query_comment = Some(i);
            }
        } else if c == '"' {
            inside = true;
            start = i + 1;
            code.push(STRING_MARKER);
        } else if c == '/' && next == '/' {
            break;
        } else {
            code.push(c);
        }
        i += 1;
    }
    if inside {
        strings.push(slice(&chars, start, query_comment.unwrap_or(count)));
    }
    ScannedLine {
        code,
        strings,
        in_string: inside,
    }
}

/// Строка модуля без `\r` в конце.
pub fn without_cr(raw: &str) -> &str {
    match raw.strip_suffix('\r') {
        Some(line) => line,
        None => raw,
    }
}

pub fn is_space(c: char) -> bool {
    c == ' ' || c == '\t'
}

pub fn has(chars: &[char], wanted: char) -> bool {
    for c in chars {
        if *c == wanted {
            return true;
        }
    }
    false
}

/// Символ на месте `at`; за концом строки — перевод строки.
pub fn char_at(chars: &[char], at: usize) -> char {
    if at < chars.len() { chars[at] } else { '\n' }
}

/// Первое место от `from`, где нет пробела или табуляции.
pub fn skip_spaces(chars: &[char], from: usize) -> usize {
    let mut i = from;
    while i < chars.len() && is_space(chars[i]) {
        i += 1;
    }
    i
}

/// Конец слова, начатого в `from`.
pub fn word_end(chars: &[char], from: usize) -> usize {
    let mut i = from;
    while i < chars.len() && is_word(chars[i]) {
        i += 1;
    }
    i
}

/// Начало слова, которое кончается перед `end`.
pub fn word_start(chars: &[char], end: usize) -> usize {
    let mut i = end;
    while i > 0 && is_word(chars[i - 1]) {
        i -= 1;
    }
    i
}

/// Конец пробелов перед `end`: место сразу после последнего непробельного символа.
pub fn back_spaces(chars: &[char], end: usize) -> usize {
    let mut i = end;
    while i > 0 && is_space(chars[i - 1]) {
        i -= 1;
    }
    i
}

/// Номер литерала, чей маркер стоит в `at`.
pub fn marker_ordinal(chars: &[char], at: usize) -> usize {
    let mut count = 0;
    let mut i = 0;
    while i < at {
        if chars[i] == STRING_MARKER {
            count += 1;
        }
        i += 1;
    }
    count
}

/// Аргументы вызова, чьё имя кончается перед `after_name`.
pub enum CallArgument {
    /// Скобки нет.
    NotCall,
    /// Скобка закрывает строку: аргумент ниже.
    NextLine,
    /// Аргумент — не одиночный литерал.
    Other,
    /// Литерал с этим номером, за ним (после пробелов) — символ на месте `end`.
    Literal { ordinal: usize, end: usize },
}

pub fn first_argument(chars: &[char], after_name: usize) -> CallArgument {
    let open = skip_spaces(chars, after_name);
    if open >= chars.len() || chars[open] != '(' {
        return CallArgument::NotCall;
    }
    let at = skip_spaces(chars, open + 1);
    if at >= chars.len() {
        return CallArgument::NextLine;
    }
    if chars[at] != STRING_MARKER {
        return CallArgument::Other;
    }
    CallArgument::Literal {
        ordinal: marker_ordinal(chars, at),
        end: skip_spaces(chars, at + 1),
    }
}

/// Пара `Слово.Слово` в коде.
pub struct DottedPair {
    pub first: String,
    pub second: String,
    /// Метод (`А.Б(`) или поле другого объекта (`.А.Б`).
    pub not_a_ref: bool,
}

/// Пары перекрываются: из `Метаданные.Справочники.Товары` выходят обе.
pub fn dotted_pairs(chars: &[char]) -> Vec<DottedPair> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !is_word(chars[i]) {
            i += 1;
            continue;
        }
        let start = i;
        i = word_end(chars, i);
        if char_at(chars, i) != '.' || !is_word(char_at(chars, i + 1)) {
            continue;
        }
        let second = i + 1;
        let end = word_end(chars, second);
        let field = start > 0 && chars[start - 1] == '.';
        out.push(DottedPair {
            first: slice(chars, start, i),
            second: slice(chars, second, end),
            not_a_ref: field || char_at(chars, end) == '(',
        });
        i = second;
    }
    out
}

/// Путь `Слово.Слово[.Слово]`.
pub struct PathTriple {
    pub first: String,
    pub second: String,
    pub third: Option<String>,
}

/// Непересекающиеся пути в тексте литерала.
pub fn path_triples(text: &str) -> Vec<PathTriple> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !is_word(chars[i]) {
            i += 1;
            continue;
        }
        let start = i;
        i = word_end(&chars, i);
        if char_at(&chars, i) != '.' || !is_word(char_at(&chars, i + 1)) {
            continue;
        }
        let first = slice(&chars, start, i);
        let second = i + 1;
        i = word_end(&chars, second);
        let second = slice(&chars, second, i);
        let mut third = None;
        if char_at(&chars, i) == '.' && is_word(char_at(&chars, i + 1)) {
            let from = i + 1;
            i = word_end(&chars, from);
            third = Some(slice(&chars, from, i));
        }
        out.push(PathTriple {
            first,
            second,
            third,
        });
    }
    out
}

/// Обращения `Документы["Заказ"]`: вид объекта и имя. Коллекция не должна быть
/// полем другого объекта, кроме `Метаданные`.
pub fn bracketed_managers(maps: &MetaMaps, line: &ScannedLine) -> Vec<(&'static str, String)> {
    let chars = &line.code;
    let mut out = Vec::new();
    let mut open = 0;
    while open < chars.len() {
        if chars[open] == '[' {
            if let Some(found) = bracketed_manager(maps, line, open) {
                out.push(found);
            }
        }
        open += 1;
    }
    out
}

fn bracketed_manager(
    maps: &MetaMaps,
    line: &ScannedLine,
    open: usize,
) -> Option<(&'static str, String)> {
    let chars = &line.code;
    let end = back_spaces(chars, open);
    let start = word_start(chars, end);
    let before = back_spaces(chars, start);
    if before > 0 && chars[before - 1] == '.' {
        let owner_end = back_spaces(chars, before - 1);
        let owner_start = word_start(chars, owner_end);
        if owner_start > 0 && chars[owner_start - 1] == '.' {
            return None;
        }
        match lower_slice(chars, owner_start, owner_end).as_str() {
            "метаданные" | "metadata" => {}
            _ => return None,
        }
    }
    let collection = lower_slice(chars, start, end);
    let canonical = *maps.managers.get(collection.as_str())?;
    let at = skip_spaces(chars, open + 1);
    if char_at(chars, at) != STRING_MARKER {
        return None;
    }
    if char_at(chars, skip_spaces(chars, at + 1)) != ']' {
        return None;
    }
    let name = line.strings.get(marker_ordinal(chars, at))?;
    let first = name.chars().next()?;
    if (first.is_alphabetic() || first == '_') && is_name(name.as_str()) {
        Some((canonical, name.clone()))
    } else {
        None
    }
}
