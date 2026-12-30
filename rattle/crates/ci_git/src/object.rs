//! Разбор коммитов, тегов и деревьев.

use crate::encoding::{is_utf8, to_utf8};
use crate::oid::Oid;

pub const MODE_TREE: u32 = 0o040000;
pub const MODE_LINK: u32 = 0o120000;
pub const MODE_SUBMODULE: u32 = 0o160000;

/// То, что нужно для обхода истории.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    pub tree: Oid,
    pub parents: Vec<Oid>,
    /// Время из строки `committer`; 0 — строка испорчена.
    pub time: u64,
}

/// Текстовые поля для ответа инструмента.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Details {
    pub author: Vec<u8>,
    /// Дата коммита в строгом ISO 8601.
    pub date: String,
    pub subject: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeEntry {
    pub mode: u32,
    pub name: Vec<u8>,
    pub oid: Oid,
}

impl TreeEntry {
    pub fn is_tree(&self) -> bool {
        self.mode == MODE_TREE
    }

    pub fn is_submodule(&self) -> bool {
        self.mode == MODE_SUBMODULE
    }
}

fn is_space(byte: u8) -> bool {
    byte == b' ' || byte == b'\t' || byte == b'\n' || byte == b'\r'
}

fn line_end(data: &[u8], at: usize) -> usize {
    match data[at..].iter().position(|byte| *byte == b'\n') {
        Some(offset) => at + offset,
        None => data.len(),
    }
}

/// `None` — это не коммит.
pub fn parse_commit(data: &[u8]) -> Option<Commit> {
    let tree = Oid::from_hex(data.strip_prefix(b"tree ")?.get(..40)?)?;
    if *data.get(45)? != b'\n' {
        return None;
    }
    let mut at = 46;
    let mut parents = Vec::new();
    while data.len() > at + 48 && data[at..].starts_with(b"parent ") {
        let oid = Oid::from_hex(&data[at + 7..at + 47])?;
        if data[at + 47] != b'\n' {
            return None;
        }
        parents.push(oid);
        at += 48;
    }
    Some(Commit {
        tree,
        parents,
        time: commit_time(&data[at..]),
    })
}

/// Время ищется от конца строки `committer`: в имени и почте бывает мусор.
fn commit_time(data: &[u8]) -> u64 {
    if !data.starts_with(b"author") {
        return 0;
    }
    let start = line_end(data, 0) + 1;
    if start >= data.len() || !data[start..].starts_with(b"committer") {
        return 0;
    }
    let end = line_end(data, start);
    if end >= data.len() {
        return 0;
    }
    let mut at = end;
    while at > start && data[at - 1] != b'>' {
        at -= 1;
    }
    if at == start {
        return 0;
    }
    while at < end && is_space(data[at]) {
        at += 1;
    }
    // Число со знаком «минус» git читает как беззнаковое: дата до 1970 года уходит в далёкое будущее.
    match data[at..end].strip_prefix(b"-") {
        Some(digits) => parse_digits(digits).wrapping_neg(),
        None => parse_digits(&data[at..end]),
    }
}

/// Число из начала текста; слишком большое — предельное значение.
fn parse_digits(text: &[u8]) -> u64 {
    let mut value = 0u64;
    for byte in text.iter() {
        if !byte.is_ascii_digit() {
            break;
        }
        value = value
            .saturating_mul(10)
            .saturating_add((*byte - b'0') as u64);
    }
    value
}

/// Объект, на который указывает тег, и его тип.
pub fn parse_tag(data: &[u8]) -> Option<(Oid, String)> {
    let target = Oid::from_hex(data.strip_prefix(b"object ")?.get(..40)?)?;
    let rest = data.get(47..)?.strip_prefix(b"\ntype ")?;
    let end = rest.iter().position(|byte| *byte == b'\n')?;
    Some((target, std::str::from_utf8(&rest[..end]).ok()?.to_string()))
}

/// Записи дерева по порядку. `None` — дерево повреждено.
pub fn parse_tree(data: &[u8]) -> Option<Vec<TreeEntry>> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let (entry, next) = tree_entry(data, at)?;
        out.push(entry);
        at = next;
    }
    Some(out)
}

fn tree_entry(data: &[u8], start: usize) -> Option<(TreeEntry, usize)> {
    let mut at = start;
    let mut mode = 0u32;
    loop {
        let byte = *data.get(at)?;
        at += 1;
        if byte == b' ' {
            break;
        }
        if !(b'0'..=b'7').contains(&byte) || mode > 0o7777777 {
            return None;
        }
        mode = mode * 8 + (byte - b'0') as u32;
    }
    if at == start + 1 {
        return None;
    }
    let length = data[at..].iter().position(|byte| *byte == 0)?;
    if length == 0 {
        return None;
    }
    let oid = Oid::at(data, at + length + 1)?;
    let name = data[at..at + length].to_vec();
    Some((
        TreeEntry {
            mode: canonical_mode(mode),
            name,
            oid,
        },
        at + length + 21,
    ))
}

/// Найти запись дерева, не собирая остальные.
pub fn find_entry(data: &[u8], name: &[u8]) -> Option<TreeEntry> {
    let mut at = 0;
    while at < data.len() {
        let (entry, next) = tree_entry(data, at)?;
        if entry.name == name {
            return Some(entry);
        }
        at = next;
    }
    None
}

/// git различает только исполняемые и обычные файлы.
fn canonical_mode(mode: u32) -> u32 {
    match mode & 0o170000 {
        0o100000 => {
            if mode & 0o100 != 0 {
                0o100755
            } else {
                0o100644
            }
        }
        0o120000 => MODE_LINK,
        0o040000 => MODE_TREE,
        _ => MODE_SUBMODULE,
    }
}

struct Ident<'a> {
    name: &'a [u8],
    /// Время и смещение; `None` — даты в строке нет.
    date: Option<(u64, i64)>,
}

/// Разобрать «Имя <почта> время смещение».
fn split_ident(line: &[u8]) -> Option<Ident<'_>> {
    let open = line.iter().position(|byte| *byte == b'<')?;
    let mut end = open;
    while end > 0 && is_space(line[end - 1]) {
        end -= 1;
    }
    line[open..].iter().position(|byte| *byte == b'>')?;
    let close = line.iter().rposition(|byte| *byte == b'>')?;
    Some(Ident {
        name: &line[..end],
        date: ident_date(&line[close + 1..]),
    })
}

fn ident_date(text: &[u8]) -> Option<(u64, i64)> {
    let mut at = 0;
    while at < text.len() && is_space(text[at]) {
        at += 1;
    }
    let start = at;
    while at < text.len() && text[at].is_ascii_digit() {
        at += 1;
    }
    if at == start {
        return None;
    }
    let time = parse_digits(&text[start..at]);
    while at < text.len() && is_space(text[at]) {
        at += 1;
    }
    let sign = match text.get(at)? {
        b'+' => 1i64,
        b'-' => -1i64,
        _ => return None,
    };
    if !matches!(text.get(at + 1), Some(byte) if byte.is_ascii_digit()) {
        return None;
    }
    let offset = parse_digits(&text[at + 1..]).min(i64::MAX as u64) as i64;
    if offset >= i32::MAX as i64 {
        return Some((time, 0));
    }
    Some((time, sign * offset))
}

/// Дата `%cI`: `2024-01-02T03:04:05+03:00`. Ошибка — то, с чем завершился бы git.
pub fn strict_date(time: u64, offset: i64) -> Result<String, String> {
    let (time, offset) = if time > i64::MAX as u64 {
        (0, 0)
    } else {
        (time as i64, offset)
    };
    let sign = if offset < 0 { -1 } else { 1 };
    let size = offset.abs();
    let minutes = (size / 100) * 60 + size % 100;
    let local = if sign > 0 {
        match time.checked_add(minutes * 60) {
            Some(local) => local,
            None => {
                return Err(format!(
                    "fatal: Timestamp+tz too large: {time} +{offset:04}"
                ));
            }
        }
    } else {
        if time < minutes * 60 {
            return Err(format!(
                "fatal: Timestamp before Unix epoch: {time} {offset:04}"
            ));
        }
        time - minutes * 60
    };
    let days = local.div_euclid(86_400);
    let seconds = local.rem_euclid(86_400);
    if days > 700_000_000_000 {
        // Год не помещается в struct tm: git печатает начало эпохи.
        return Ok("1970-01-01T00:00:00+00:00".to_string());
    }
    let (year, month, day) = crate::tz::civil_from_days(days);
    Ok(format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}{}{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60,
        if sign < 0 { '-' } else { '+' },
        size / 100,
        size % 100
    ))
}

/// Поля для вывода: автор, дата коммита, тема.
pub fn parse_details(data: &[u8]) -> Result<Details, String> {
    // Для git сообщение — строка C: всё после нулевого байта не существует.
    let end = match data.iter().position(|byte| *byte == 0) {
        Some(end) => end,
        None => data.len(),
    };
    let mut text = data[..end].to_vec();
    let encoding = header(&text, b"encoding ");
    if let Some(encoding) = encoding {
        let name = String::from_utf8_lossy(&encoding).to_string();
        if !is_utf8(&name) {
            if let Some(converted) = to_utf8(&text, &name) {
                text = converted;
            }
        }
    }
    let mut author = Vec::new();
    if let Some(line) = header(&text, b"author ") {
        if let Some(ident) = split_ident(&line) {
            author = ident.name.to_vec();
        }
    }
    // Без даты git оставляет заполнитель нетронутым.
    let mut date = "%cI".to_string();
    if let Some(line) = header(&text, b"committer ") {
        if let Some(ident) = split_ident(&line) {
            if let Some((time, offset)) = ident.date {
                date = strict_date(time, offset)?;
            }
        }
    }
    Ok(Details {
        author,
        date,
        subject: subject(&text),
    })
}

/// Последний заголовок с таким именем.
fn header(text: &[u8], name: &[u8]) -> Option<Vec<u8>> {
    let mut found = None;
    let mut at = 0;
    while at < text.len() {
        let end = line_end(text, at);
        if end == at {
            break;
        }
        if text[at..end].starts_with(name) {
            found = Some(text[at + name.len()..end].to_vec());
        }
        at = end + 1;
    }
    found
}

/// Тема: первый абзац сообщения одной строкой.
fn subject(text: &[u8]) -> Vec<u8> {
    let mut at = 0;
    while at < text.len() {
        let end = line_end(text, at);
        if end == at {
            break;
        }
        at = end + 1;
    }
    let mut out = Vec::new();
    let mut started = false;
    while at < text.len() {
        let end = line_end(text, at);
        let mut last = end;
        while last > at && is_space(text[last - 1]) {
            last -= 1;
        }
        if last == at {
            if started {
                break;
            }
        } else {
            if started {
                out.push(b' ');
            }
            out.extend_from_slice(&text[at..last]);
            started = true;
        }
        at = end + 1;
    }
    out
}
