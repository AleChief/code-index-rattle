//! Поиск границ разметки в байтах. Все границы — знаки ASCII, поэтому срез по
//! ним всегда попадает на границу символа UTF-8.

pub const UNCLOSED_TAG: &str = "tag not closed: `>` not found before end of input";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Bang {
    Comment,
    CData,
    Doctype,
}

pub fn is_space(byte: u8) -> bool {
    byte == b' ' || byte == b'\r' || byte == b'\n' || byte == b'\t'
}

/// Место байта `wanted` не раньше `from`.
fn find(bytes: &[u8], from: usize, wanted: u8) -> Option<usize> {
    let mut at = from;
    while at < bytes.len() {
        if bytes[at] == wanted {
            return Some(at);
        }
        at += 1;
    }
    None
}

fn has_at(bytes: &[u8], at: usize, word: &[u8]) -> bool {
    let mut i = 0;
    while i < word.len() {
        if at + i >= bytes.len() || bytes[at + i] != word[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Где кончается незакрытая ссылка, начатая в `start`: перед `&`, `<` или в конце.
pub fn reference_stop(bytes: &[u8], start: usize) -> usize {
    let mut at = start + 1;
    while at < bytes.len() && bytes[at] != b'&' && bytes[at] != b'<' {
        at += 1;
    }
    at
}

/// Место `>`, которым кончается тег. Внутри кавычек `>` не считается.
pub fn tag_end(bytes: &[u8], start: usize) -> Result<usize, &'static str> {
    let mut quote = 0u8;
    let mut at = start;
    while at < bytes.len() {
        let byte = bytes[at];
        if quote == 0 {
            if byte == b'>' {
                return Ok(at);
            }
            if byte == b'"' || byte == b'\'' {
                quote = byte;
            }
        } else if byte == quote {
            quote = 0;
        }
        at += 1;
    }
    if quote == b'\'' {
        return Err("attribute value not closed: `'` not found before end of input");
    }
    if quote == b'"' {
        return Err("attribute value not closed: `\"` not found before end of input");
    }
    Err(UNCLOSED_TAG)
}

/// Конец имени: первый пробел или `stop`.
pub fn name_end(bytes: &[u8], from: usize, stop: usize) -> usize {
    let mut at = from;
    while at < stop && at < bytes.len() && !is_space(bytes[at]) {
        at += 1;
    }
    at
}

/// Конец `from..end` без пробелов на хвосте. Из одних пробелов ничего не
/// вырезается: так делает `quick-xml`.
pub fn trim_end(bytes: &[u8], from: usize, end: usize) -> usize {
    let mut at = end;
    while at > from {
        if at <= bytes.len() && !is_space(bytes[at - 1]) {
            return at;
        }
        at -= 1;
    }
    end
}

pub fn only_space(bytes: &[u8], from: usize, end: usize) -> bool {
    let mut at = from;
    while at < end && at < bytes.len() {
        if !is_space(bytes[at]) {
            return false;
        }
        at += 1;
    }
    true
}

/// Место `>` в `?>`; `start` — место `<` в `<?`.
pub fn instruction_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut at = start + 1;
    while at < bytes.len() {
        if bytes[at] == b'>' && bytes[at - 1] == b'?' {
            return Some(at);
        }
        at += 1;
    }
    None
}

pub fn instruction_error(bytes: &[u8], start: usize) -> &'static str {
    if has_at(bytes, start, b"<?xml") {
        let after = start + 5;
        if after >= bytes.len() || is_space(bytes[after]) || bytes[after] == b'?' {
            return "XML declaration not closed: `?>` not found before end of input";
        }
    }
    "processing instruction not closed: `?>` not found before end of input"
}

pub fn bang_kind(bytes: &[u8], start: usize) -> Option<Bang> {
    let at = start + 2;
    if at >= bytes.len() {
        return None;
    }
    let byte = bytes[at];
    if byte == b'[' {
        return Some(Bang::CData);
    }
    if byte == b'-' {
        return Some(Bang::Comment);
    }
    if byte == b'D' || byte == b'd' {
        return Some(Bang::Doctype);
    }
    None
}

pub fn bang_error(kind: Bang) -> &'static str {
    match kind {
        Bang::Comment => "comment not closed: `-->` not found before end of input",
        Bang::CData => "CDATA not closed: `]]>` not found before end of input",
        Bang::Doctype => "DOCTYPE not closed: `>` not found before end of input",
    }
}

/// Стоит ли в начале полное слово, а не только его первая буква.
pub fn bang_starts_well(bytes: &[u8], start: usize, kind: Bang) -> bool {
    match kind {
        Bang::Comment => has_at(bytes, start, b"<!--"),
        Bang::CData => has_at(bytes, start, b"<![CDATA["),
        Bang::Doctype => {
            let word: &[u8] = b"<!DOCTYPE";
            let mut i = 0;
            while i < word.len() {
                if start + i >= bytes.len() || bytes[start + i].to_ascii_uppercase() != word[i] {
                    return false;
                }
                i += 1;
            }
            true
        }
    }
}

/// Место `>`, которым кончается `<!...`.
pub fn bang_end(bytes: &[u8], start: usize, kind: Bang) -> Option<usize> {
    match kind {
        // Самый короткий комментарий — `<!---->`.
        Bang::Comment => pair_then_close(bytes, start + 6, start, b'-'),
        Bang::CData => pair_then_close(bytes, start + 2, start, b']'),
        Bang::Doctype => doctype_end(bytes, start),
    }
}

/// Первый `>` не раньше `from`, перед которым стоят два знака `mark` не раньше
/// `floor`.
fn pair_then_close(bytes: &[u8], from: usize, floor: usize, mark: u8) -> Option<usize> {
    let mut at = from;
    while at < bytes.len() {
        if bytes[at] == b'>' && at >= floor + 2 && bytes[at - 1] == mark && bytes[at - 2] == mark {
            return Some(at);
        }
        at += 1;
    }
    None
}

/// `>` после DOCTYPE. Внутреннее подмножество `[...]` может содержать `>` в
/// объявлениях, комментариях, инструкциях и кавычках.
fn doctype_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut at = start;
    let mut quote = 0u8;
    while at < bytes.len() {
        let byte = bytes[at];
        if quote != 0 {
            if byte == quote {
                quote = 0;
            }
        } else if byte == b'"' || byte == b'\'' {
            quote = byte;
        } else if byte == b'>' {
            return Some(at);
        } else if byte == b'[' {
            let after = subset_end(bytes, at + 1)?;
            return find(bytes, after, b'>');
        }
        at += 1;
    }
    None
}

/// Место сразу за `]`, которым кончается внутреннее подмножество.
fn subset_end(bytes: &[u8], from: usize) -> Option<usize> {
    let mut at = from;
    while at < bytes.len() {
        let byte = bytes[at];
        if byte == b']' {
            return Some(at + 1);
        }
        if byte == b'<' {
            at = declaration_end(bytes, at + 1)?;
        }
        at += 1;
    }
    None
}

/// Место `>` объявления внутри DOCTYPE; `from` — сразу за `<`.
fn declaration_end(bytes: &[u8], from: usize) -> Option<usize> {
    if has_at(bytes, from, b"?") {
        // Знак вопроса из `<?` закрывающим не считается.
        let mut at = from + 2;
        while at < bytes.len() {
            if bytes[at] == b'>' && bytes[at - 1] == b'?' {
                return Some(at);
            }
            at += 1;
        }
        return None;
    }
    if has_at(bytes, from, b"!--") {
        return pair_then_close(bytes, from + 3, from + 3, b'-');
    }
    if has_at(bytes, from, b"!ENTITY") {
        return tag_end(bytes, from + 7).ok();
    }
    if has_at(bytes, from, b"!ATTLIST") {
        return tag_end(bytes, from + 8).ok();
    }
    if has_at(bytes, from, b"!NOTATION") {
        return tag_end(bytes, from + 9).ok();
    }
    find(bytes, from, b'>')
}
