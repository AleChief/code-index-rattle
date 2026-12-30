//! Отбор путей: аргументы после `--` у `git log` и `git diff`.
//!
//! Оригинал передаёт путь инструмента в git без `:(literal)`, поэтому
//! действуют и шаблоны, и «магия»: `:(glob)`, `:(icase)`, `:(exclude)`, `:/`, `:!`.

use crate::clock::Meter;
use crate::wildmatch::{CASEFOLD, PATHNAME, wildmatch_until};

pub const TOP: u32 = 1;
pub const LITERAL: u32 = 2;
pub const GLOB: u32 = 4;
pub const ICASE: u32 = 8;
pub const EXCLUDE: u32 = 16;
pub const ATTR: u32 = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttrWant {
    Set,
    Unset,
    Unspecified,
    Value(String),
}

#[derive(Clone, Debug)]
pub struct Item {
    pub text: Vec<u8>,
    pub magic: u32,
    /// Длина начала без подстановочных знаков.
    literal: usize,
    /// Часть начала, взятая из текущей папки: её регистр важен и при `icase`.
    prefix: usize,
    /// После начала стоит одна `*`, дальше обычный текст.
    one_star: bool,
    pub attrs: Vec<(String, AttrWant)>,
}

#[derive(Clone, Debug, Default)]
pub struct Pathspec {
    pub items: Vec<Item>,
}

/// Подходит ли путь, если условия по атрибутам ещё не проверены.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    No,
    Yes,
    /// Нужны атрибуты.
    Ask,
}

impl Pathspec {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn needs_attrs(&self) -> bool {
        self.items.iter().any(|item: &Item| !item.attrs.is_empty())
    }

    /// Разобрать пути. `prefix` — текущая папка от корня дерева с косой чертой
    /// на конце; `work_tree` нужен для абсолютных путей после «магии».
    /// Ошибка — текст, который напечатал бы git.
    pub fn parse(
        paths: &[String],
        prefix: &str,
        work_tree: Option<&str>,
        git_dir: &str,
    ) -> Result<Pathspec, String> {
        let mut items = Vec::new();
        let mut excluded = 0;
        for path in paths.iter() {
            if path.is_empty() {
                return Err("fatal: empty string is not a valid pathspec. please use . instead if you meant to match all paths".to_string());
            }
            let item = parse_item(path, prefix, work_tree, git_dir)?;
            if item.magic & EXCLUDE != 0 {
                excluded += 1;
            }
            items.push(item);
        }
        if excluded == items.len() && excluded > 0 {
            items.push(Item {
                text: Vec::new(),
                magic: 0,
                literal: 0,
                prefix: 0,
                one_star: false,
                attrs: Vec::new(),
            });
        }
        Ok(Pathspec { items })
    }

    /// Один буквальный путь от корня дерева.
    pub fn literal(paths: Vec<Vec<u8>>) -> Pathspec {
        let mut items = Vec::new();
        for text in paths.into_iter() {
            let literal = text.len();
            items.push(Item {
                text,
                magic: LITERAL,
                literal,
                prefix: 0,
                one_star: false,
                attrs: Vec::new(),
            });
        }
        Pathspec { items }
    }

    /// Может ли что-то внутри папки `folder` (с косой чертой на конце) подойти.
    pub fn may_enter(&self, folder: &[u8]) -> bool {
        if self.items.is_empty() {
            return true;
        }
        for item in self.items.iter() {
            if item.magic & EXCLUDE != 0 {
                continue;
            }
            let len = item.text.len();
            let stranger = item.literal == len
                && len > 0
                && folder.len() > len
                && item.text[len - 1] != b'/'
                && folder[len] != b'/';
            if !stranger && item.same_start(folder, item.literal.min(folder.len())) {
                return true;
            }
        }
        false
    }

    /// Подходит ли файл. `submodule` — запись дерева указывает на подмодуль.
    pub fn matches<F: FnMut(&Item) -> bool>(
        &self,
        path: &[u8],
        submodule: bool,
        meter: &mut Meter,
        mut attrs_match: F,
    ) -> bool {
        if self.items.is_empty() {
            return true;
        }
        let split = match path.iter().rposition(|byte| *byte == b'/') {
            Some(at) => at + 1,
            None => 0,
        };
        let mut found = false;
        for item in self.items.iter() {
            if item.magic & EXCLUDE == 0
                && item.matches(path, split, submodule, meter)
                && (item.attrs.is_empty() || attrs_match(item))
            {
                found = true;
                break;
            }
        }
        if !found {
            return false;
        }
        for item in self.items.iter() {
            if item.magic & EXCLUDE != 0
                && item.matches(path, split, submodule, meter)
                && (item.attrs.is_empty() || attrs_match(item))
            {
                return false;
            }
        }
        true
    }
}

impl Item {
    fn same(&self, left: &[u8], right: &[u8]) -> bool {
        if self.magic & ICASE != 0 {
            left.eq_ignore_ascii_case(right)
        } else {
            left == right
        }
    }

    /// Совпадают ли первые `count` байт пути и образца.
    fn same_start(&self, path: &[u8], count: usize) -> bool {
        if count > path.len() || count > self.text.len() {
            return false;
        }
        let exact = self.prefix.min(count);
        path[..exact] == self.text[..exact]
            && self.same(&path[exact..count], &self.text[exact..count])
    }

    /// Папка и имя сравниваются по отдельности: буквально совпавшая папка
    /// подходит, даже если в образце она выглядит шаблоном.
    fn matches(&self, path: &[u8], split: usize, submodule: bool, meter: &mut Meter) -> bool {
        let folder = &path[..split];
        let name = &path[split..];
        let len = self.text.len();
        if split >= len {
            if self.same_start(folder, len)
                && (len == 0 || folder.get(len) == Some(&b'/') || self.text[len - 1] == b'/')
            {
                return true;
            }
        } else if self.same_start(folder, split) {
            let rest = &self.text[split..];
            if name.len() == rest.len() && self.same(name, rest) {
                return true;
            }
            if submodule
                && rest.len() == name.len() + 1
                && rest[name.len()] == b'/'
                && self.same(name, &rest[..name.len()])
            {
                return true;
            }
            return self.literal < len
                && self.glob(rest, name, self.literal.saturating_sub(split), meter);
        }
        if self.literal == len {
            return false;
        }
        if self.literal > 0 && !self.same_start(folder, self.literal.min(split)) {
            return false;
        }
        self.glob(&self.text, path, self.literal, meter)
    }

    fn glob(&self, pattern: &[u8], text: &[u8], literal: usize, meter: &mut Meter) -> bool {
        if literal > text.len()
            || literal > pattern.len()
            || !self.same(&pattern[..literal], &text[..literal])
        {
            return false;
        }
        let pattern = &pattern[literal..];
        let text = &text[literal..];
        if self.one_star && !pattern.is_empty() {
            let tail = &pattern[1..];
            return text.len() >= tail.len() && self.same(tail, &text[text.len() - tail.len()..]);
        }
        let mut flags = 0;
        if self.magic & GLOB != 0 {
            flags |= PATHNAME;
        }
        if self.magic & ICASE != 0 {
            flags |= CASEFOLD;
        }
        wildmatch_until(pattern, text, flags, meter)
    }
}

fn is_wild(byte: u8) -> bool {
    byte == b'*' || byte == b'?' || byte == b'[' || byte == b'\\'
}

fn plain_length(text: &[u8]) -> usize {
    match text.iter().position(|byte| is_wild(*byte)) {
        Some(at) => at,
        None => text.len(),
    }
}

fn parse_item(
    entry: &str,
    prefix: &str,
    work_tree: Option<&str>,
    git_dir: &str,
) -> Result<Item, String> {
    let mut magic = 0u32;
    let mut attrs = Vec::new();
    let mut start = 0;
    if entry.starts_with(":(") {
        start = long_magic(entry, &mut magic, &mut attrs)?;
    } else if entry.starts_with(':') {
        start = short_magic(entry, &mut magic)?;
    }
    if magic & LITERAL != 0 && magic & GLOB != 0 {
        return Err(format!(
            "fatal: {entry}: 'literal' and 'glob' are incompatible"
        ));
    }
    let rest = &entry[start..];
    let mut kept = 0;
    let text = if magic & TOP != 0 {
        rest.as_bytes().to_vec()
    } else {
        kept = prefix.len();
        match resolve(rest, prefix, &mut kept, work_tree) {
            Some(text) => text,
            None => {
                let place = match work_tree {
                    Some(tree) => tree,
                    None => git_dir,
                };
                return Err(format!(
                    "fatal: {entry}: '{rest}' is outside repository at '{place}'"
                ));
            }
        }
    };
    let len = text.len();
    let literal = if magic & LITERAL != 0 {
        len
    } else {
        plain_length(&text).max(kept).min(len)
    };
    let one_star = magic & GLOB == 0
        && literal < len
        && text[literal] == b'*'
        && plain_length(&text[literal + 1..]) == len - literal - 1;
    Ok(Item {
        text,
        magic,
        literal,
        prefix: kept,
        one_star,
        attrs,
    })
}

/// Путь от корня дерева: приписать текущую папку, убрать `.`, `..` и лишние черты.
fn resolve(path: &str, prefix: &str, kept: &mut usize, work_tree: Option<&str>) -> Option<Vec<u8>> {
    if path.starts_with('/') {
        *kept = 0;
        let mut full = vec![b'/'];
        full.extend_from_slice(&normalize(path.as_bytes(), kept)?);
        let tree = work_tree?.as_bytes();
        if !full.starts_with(tree) {
            return None;
        }
        if full.get(tree.len()) == Some(&b'/') {
            return Some(full[tree.len() + 1..].to_vec());
        }
        if tree == b"/" || full.len() == tree.len() {
            return Some(full[tree.len()..].to_vec());
        }
        return None;
    }
    let joined = format!("{prefix}{path}");
    normalize(joined.as_bytes(), kept)
}

/// `None` — путь поднимается выше корня.
pub fn normalize(path: &[u8], kept: &mut usize) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = Vec::with_capacity(path.len());
    let mut at = 0;
    while at < path.len() {
        let end = match path[at..].iter().position(|byte| *byte == b'/') {
            Some(offset) => at + offset,
            None => path.len(),
        };
        let part = &path[at..end];
        let closed = end < path.len();
        if part == b".." {
            out.pop()?;
            while !out.is_empty() && out[out.len() - 1] != b'/' {
                out.pop();
            }
            if *kept > out.len() {
                *kept = out.len();
            }
        } else if !part.is_empty() && part != b"." {
            out.extend_from_slice(part);
            if closed {
                out.push(b'/');
            }
        }
        at = end + 1;
    }
    Some(out)
}

fn short_magic(entry: &str, magic: &mut u32) -> Result<usize, String> {
    let bytes = entry.as_bytes();
    let mut at = 1;
    while at < bytes.len() && bytes[at] != b':' {
        let byte = bytes[at];
        match byte {
            b'^' | b'!' => *magic |= EXCLUDE,
            b'/' => *magic |= TOP,
            b'"' | b'#' | b'%' | b'&' | b'\'' | b',' | b'-' | b';' | b'<' | b'=' | b'>' | b'@'
            | b'_' | b'`' | b'~' => {
                return Err(format!(
                    "fatal: Unimplemented pathspec magic '{}' in '{entry}'",
                    byte as char
                ));
            }
            _ => break,
        }
        at += 1;
    }
    if at < bytes.len() && bytes[at] == b':' {
        at += 1;
    }
    Ok(at)
}

fn long_magic(
    entry: &str,
    magic: &mut u32,
    attrs: &mut Vec<(String, AttrWant)>,
) -> Result<usize, String> {
    let bytes = entry.as_bytes();
    let mut at = 2;
    let mut seen_attr = false;
    while at < bytes.len() && bytes[at] != b')' {
        let mut end = at;
        while end < bytes.len() && bytes[end] != b',' && bytes[end] != b')' {
            // Экранированный знак не завершает слово.
            end += if bytes[end] == b'\\' && end + 1 < bytes.len() {
                2
            } else {
                1
            };
        }
        let end = end.min(bytes.len());
        let word = String::from_utf8_lossy(&bytes[at..end]).to_string();
        at = if end < bytes.len() && bytes[end] == b',' {
            end + 1
        } else {
            end
        };
        if word.is_empty() {
            continue;
        }
        if let Some(body) = word.strip_prefix("attr:") {
            if seen_attr {
                return Err("fatal: Only one 'attr:' specification is allowed.".to_string());
            }
            seen_attr = true;
            parse_attrs(body, attrs)?;
            *magic |= ATTR;
            continue;
        }
        *magic |= match word.as_str() {
            "top" => TOP,
            "literal" => LITERAL,
            "glob" => GLOB,
            "icase" => ICASE,
            "exclude" => EXCLUDE,
            _ => {
                return Err(format!(
                    "fatal: Invalid pathspec magic '{word}' in '{entry}'"
                ));
            }
        };
    }
    if at >= bytes.len() {
        return Err(format!(
            "fatal: Missing ')' at the end of pathspec magic in '{entry}'"
        ));
    }
    Ok(at + 1)
}

fn parse_attrs(body: &str, attrs: &mut Vec<(String, AttrWant)>) -> Result<(), String> {
    if body.is_empty() {
        return Err("fatal: attr spec must not be empty".to_string());
    }
    for word in body.split(' ') {
        if word.is_empty() {
            continue;
        }
        let (name, want) = if let Some(name) = word.strip_prefix('!') {
            (name.to_string(), AttrWant::Unspecified)
        } else if let Some(name) = word.strip_prefix('-') {
            (name.to_string(), AttrWant::Unset)
        } else if let Some((name, value)) = word.split_once('=') {
            (name.to_string(), AttrWant::Value(unescape(value)?))
        } else {
            (word.to_string(), AttrWant::Set)
        };
        if !valid_attr_name(name.as_str()) {
            return Err(format!("fatal: invalid attribute name {name}"));
        }
        attrs.push((name, want));
    }
    Ok(())
}

pub fn valid_attr_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes[0] == b'-' {
        return false;
    }
    for byte in bytes.iter() {
        let good = byte.is_ascii_alphanumeric() || *byte == b'-' || *byte == b'.' || *byte == b'_';
        if !good {
            return false;
        }
    }
    true
}

fn unescape(value: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut escaped = false;
    for letter in value.chars() {
        if letter == '\\' && !escaped {
            escaped = true;
            continue;
        }
        escaped = false;
        if !letter.is_ascii_alphanumeric() && letter != ',' && letter != '-' && letter != '_' {
            return Err(format!("fatal: cannot use '{letter}' for value matching"));
        }
        out.push(letter);
    }
    if escaped {
        return Err(
            "fatal: Escape character '\\' not allowed as last character in attr value".to_string(),
        );
    }
    Ok(out)
}
