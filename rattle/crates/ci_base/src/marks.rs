//! Признаки содержимого файла, которые определяются один раз, при индексации.

/// Признаки одного файла.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Marks {
    /// Номер строки шапки, где файл объявляет себя производным. 0 — не объявляет.
    pub derived_line: usize,
    /// Фраза в этой строке — одна из `PHRASES`. Пусто — строки нет.
    pub derived_phrase: &'static str,
    /// Часть байтов заменена на U+FFFD: файл не в UTF-8.
    pub is_lossy: bool,
}

impl Marks {
    pub fn of(content: &str, language: &str) -> Marks {
        let (derived_line, derived_phrase) = header_mark(content, language).unwrap_or_default();
        Marks {
            derived_line,
            derived_phrase,
            is_lossy: content.contains('\u{fffd}'),
        }
    }

    /// Номер фразы, под которым её хранит индекс: место в `PHRASES` с единицы. 0 — фразы нет.
    pub(crate) fn phrase_number(&self) -> usize {
        match PHRASES.iter().position(|p| *p == self.derived_phrase) {
            Some(at) => at + 1,
            None => 0,
        }
    }
}

/// Фраза по номеру из `Marks::phrase_number`; `None` — такого номера не бывает.
pub(crate) fn phrase_of(number: usize) -> Option<&'static str> {
    match number.checked_sub(1) {
        Some(at) => PHRASES.get(at).copied(),
        None => Some(""),
    }
}

const HEADER_MAX_LINES: usize = 20;
const HEADER_MAX_BYTES: usize = 4 * 1024;

const PHRASES: [&str; 6] = [
    "не редактировать",
    "do not edit",
    "auto-generated",
    "generated file",
    "derived file",
    "автоизвлечение",
];

const BLOCKS_C: [(&str, &str); 1] = [("/*", "*/")];
const BLOCKS_ALL: [(&str, &str); 3] = [("/*", "*/"), ("<!--", "-->"), ("(*", "*)")];

/// Начала строчных комментариев языка.
fn line_marks(language: &str) -> &'static [&'static str] {
    match language {
        "python" | "ruby" | "bash" | "sh" | "shell" | "powershell" | "perl" => &["#"],
        "php" => &["//", "#"],
        "text" => &["//", "#", "--"],
        "sql" | "lua" => &["--"],
        _ => &["//"],
    }
}

/// Пары знаков блочного комментария.
fn block_marks(language: &str) -> &'static [(&'static str, &'static str)] {
    match language {
        "rust" | "c" | "cpp" | "c++" | "csharp" | "c#" | "cs" | "php" | "sql" | "lua" => &BLOCKS_C,
        "python" | "ruby" | "bash" | "sh" | "shell" | "powershell" | "perl" => &[],
        _ => &BLOCKS_ALL,
    }
}

/// Начало текста не длиннее `limit` байт, по границе символа.
pub fn head_bytes(text: &str, limit: usize) -> &str {
    if text.len() <= limit {
        return text;
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn starts_with_any(text: &str, marks: &[&str]) -> bool {
    for mark in marks {
        if text.starts_with(*mark) {
            return true;
        }
    }
    false
}

fn opened_block<'a>(text: &str, marks: &[(&'a str, &'a str)]) -> Option<(&'a str, &'a str)> {
    for (open, close) in marks {
        if text.starts_with(*open) {
            return Some((*open, *close));
        }
    }
    None
}

fn phrase_in(text: &str) -> Option<&'static str> {
    let lower = text.to_lowercase();
    for phrase in PHRASES {
        if lower.contains(phrase) {
            return Some(phrase);
        }
    }
    None
}

/// Что дала очередная строка шапки.
enum Step {
    /// Фраза найдена.
    Found(&'static str),
    /// Шапка продолжается; внутри — знак конца незакрытого блока.
    Next(Option<&'static str>),
    /// Пошёл код: шапка кончилась.
    End,
}

/// Комментарии одной строки. `block` — чем закроется блок, начатый раньше.
fn header_line(line: &str, language: &str, block: Option<&'static str>) -> Step {
    let mut rest = line;
    let mut block = block;
    loop {
        if let Some(close) = block {
            match rest.split_once(close) {
                Some((comment, tail)) => {
                    if let Some(phrase) = phrase_in(comment) {
                        return Step::Found(phrase);
                    }
                    rest = tail.trim_start();
                }
                None => {
                    return match phrase_in(rest) {
                        Some(phrase) => Step::Found(phrase),
                        None => Step::Next(block),
                    };
                }
            }
        }
        if rest.is_empty() {
            return Step::Next(None);
        }
        if (language == "rust" || language == "php" || language == "text")
            && (rest.starts_with("#[") || rest.starts_with("#!["))
        {
            return Step::End;
        }
        if starts_with_any(rest, line_marks(language)) {
            return match phrase_in(rest) {
                Some(phrase) => Step::Found(phrase),
                None => Step::Next(None),
            };
        }
        match opened_block(rest, block_marks(language)) {
            Some((open, close)) => {
                rest = &rest[open.len()..];
                block = Some(close);
            }
            None => return Step::End,
        }
    }
}

/// Строка шапки, где файл объявляет себя производным: её номер и сама фраза.
pub fn header_mark(content: &str, language: &str) -> Option<(usize, &'static str)> {
    let head = head_bytes(content, HEADER_MAX_BYTES);
    let head = match head.strip_prefix('\u{feff}') {
        Some(rest) => rest,
        None => head,
    };
    let mut block: Option<&'static str> = None;
    let mut number = 0;
    for raw in head.lines() {
        number += 1;
        if number > HEADER_MAX_LINES {
            break;
        }
        let line = raw.trim();
        if number == 1 && line.starts_with("#!") && !line.starts_with("#![") {
            continue;
        }
        match header_line(line, language, block) {
            Step::Found(phrase) => return Some((number, phrase)),
            Step::Next(left) => block = left,
            Step::End => return None,
        }
    }
    None
}
