//! Файл `index`: какие файлы лежат в рабочем дереве и под какими именами объектов.
//!
//! Нужен для `:путь` и для сверки рабочего дерева с коммитом.

use std::collections::BTreeMap;
use std::io::ErrorKind;

use crate::oid::Oid;
use crate::paged::be32;

const MAX_INDEX: u64 = 2 * 1024 * 1024 * 1024;
/// Сколько байт имён держать в памяти: в версии 4 каждое имя достраивается из прошлого,
/// и короткий файл разворачивается в терабайты.
const MAX_NAMES: usize = 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Staged {
    pub mode: u32,
    pub oid: Oid,
    pub stat: Stat,
    /// `git update-index --assume-unchanged`: файл в рабочем дереве не проверяется.
    pub is_assumed: bool,
    /// Файл вне выборочного рабочего дерева (sparse-checkout).
    pub is_skipped: bool,
}

/// Каким git видел файл на диске, когда сверял его с объектом. От чисел в `index`
/// остаются младшие 32 бита.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stat {
    pub ctime: (u32, u32),
    pub mtime: (u32, u32),
    pub dev: u32,
    pub ino: u32,
    pub uid: u32,
    pub gid: u32,
    pub size: u32,
}

/// Записи по пути и ступени слияния (0 — обычная).
pub type Entries = BTreeMap<(Vec<u8>, u8), Staged>;

type Named = (Vec<u8>, u8, Staged);

/// Записи `index` каталога git; нет файла или он испорчен — пусто.
pub fn read(git_dir: &str) -> Entries {
    let mut out = load(git_dir).unwrap_or_default();
    out.retain(|key: &(Vec<u8>, u8), _| !key.0.is_empty());
    out
}

/// То же с причиной отказа: это текст, который напечатал бы git.
pub fn load(git_dir: &str) -> Result<Entries, String> {
    let corrupt = || "fatal: index file corrupt".to_string();
    let raw = read_index(git_dir, "index")?;
    let (own, end) = listed(&raw).ok_or_else(corrupt)?;
    let split = match split_of(&raw, end) {
        Some(split) => split,
        None => {
            let mut out = Entries::new();
            for (name, stage, entry) in own {
                out.insert((name, stage), entry);
            }
            return Ok(out);
        }
    };
    let shared = read_index(git_dir, &format!("sharedindex.{}", split.shared))?;
    joined(&shared, own, split.changes).ok_or_else(corrupt)
}

fn read_index(git_dir: &str, name: &str) -> Result<Vec<u8>, String> {
    let path = format!("{git_dir}/{name}");
    // В обычном репозитории git называет файл от корня рабочего дерева.
    let label = if git_dir.ends_with("/.git") {
        format!(".git/{name}")
    } else {
        path.clone()
    };
    let read = match std::fs::metadata(&path) {
        Ok(meta) if meta.len() > MAX_INDEX => {
            return Err(format!("fatal: {label}: index file too large"));
        }
        Ok(_) => std::fs::read(&path),
        Err(error) => Err(error),
    };
    match read {
        // Заголовок и контрольная сумма.
        Ok(raw) if raw.len() < 32 => {
            Err(format!("fatal: {label}: index file smaller than expected"))
        }
        Ok(raw) => Ok(raw),
        Err(error) => {
            let reason = match error.kind() {
                ErrorKind::NotFound => "No such file or directory".to_string(),
                ErrorKind::PermissionDenied => "Permission denied".to_string(),
                _ => error.to_string(),
            };
            Err(format!("fatal: {label}: index file open failed: {reason}"))
        }
    }
}

/// Разобрать записи. Повреждённый файл — `None`.
pub fn parse(raw: &[u8]) -> Option<Entries> {
    let mut out = Entries::new();
    for (name, stage, entry) in listed(raw)?.0 {
        out.insert((name, stage), entry);
    }
    Some(out)
}

/// Записи по порядку и место, где они кончаются.
fn listed(raw: &[u8]) -> Option<(Vec<Named>, usize)> {
    let (count, version) = header(raw)?;
    let mut out: Vec<Named> = Vec::new();
    let mut at = 12;
    let mut previous: Vec<u8> = Vec::new();
    let mut names = 0;
    for _ in 0..count {
        let (name, stage, entry, next) = one(raw, at, version, &previous)?;
        names += name.len();
        if names > MAX_NAMES {
            return None;
        }
        previous = name.clone();
        out.push((name, stage, entry));
        at = next;
    }
    Some((out, at))
}

/// Записи общего файла без удалённых, с замененными и новыми из `own`.
fn joined(shared: &[u8], own: Vec<Named>, changes: &[u8]) -> Option<Entries> {
    let base = listed(shared)?.0;
    let (removed, next) = numbers(changes, 0, base.len())?;
    let (replaced, _) = numbers(changes, next, base.len())?;
    let mut out = Entries::new();
    // Замены стоят по порядку заменяемых записей и без имён, новые записи — после них.
    let mut own = own.into_iter();
    for (number, (name, stage, entry)) in base.into_iter().enumerate() {
        let mut found = (stage, entry);
        if replaced[number] {
            let (name, stage, entry) = own.next()?;
            if !name.is_empty() {
                return None;
            }
            found = (stage, entry);
        }
        if !removed[number] {
            out.insert((name, found.0), found.1);
        }
    }
    for (name, stage, entry) in own {
        if name.is_empty() {
            return None;
        }
        out.insert((name, stage), entry);
    }
    Some(out)
}

fn header(raw: &[u8]) -> Option<(usize, u32)> {
    if raw.len() < 32 || !raw.starts_with(b"DIRC") {
        return None;
    }
    let version = be32(raw, 4);
    if !(2..=4).contains(&version) {
        return None;
    }
    Some((be32(raw, 8) as usize, version))
}

fn one(
    raw: &[u8],
    start: usize,
    version: u32,
    previous: &[u8],
) -> Option<(Vec<u8>, u8, Staged, usize)> {
    let head = raw.get(start..start + 62)?;
    let mode = be32(head, 24);
    let oid = Oid::at(head, 40)?;
    let flags = head[60] as usize * 256 + head[61] as usize;
    let mut at = start + 62;
    let mut is_skipped = false;
    if flags & 0x4000 != 0 {
        is_skipped = raw.get(at)? & 0x40 != 0;
        at += 2;
    }
    let mut name = Vec::new();
    if version == 4 {
        let (strip, next) = offset(raw, at)?;
        at = next;
        name.extend_from_slice(previous.get(..previous.len().checked_sub(strip)?)?);
    }
    let length = raw.get(at..)?.iter().position(|byte| *byte == 0)?;
    name.extend_from_slice(&raw[at..at + length]);
    at += length + 1;
    if version != 4 {
        // Записи выровнены на восемь байт.
        at = start + (at - start).div_ceil(8) * 8;
    }
    let entry = Staged {
        mode,
        oid,
        stat: stat_of(head),
        is_assumed: flags & 0x8000 != 0,
        is_skipped,
    };
    Some((name, (flags >> 12 & 3) as u8, entry, at))
}

fn stat_of(head: &[u8]) -> Stat {
    Stat {
        ctime: (be32(head, 0), be32(head, 4)),
        mtime: (be32(head, 8), be32(head, 12)),
        dev: be32(head, 16),
        ino: be32(head, 20),
        uid: be32(head, 28),
        gid: be32(head, 32),
        size: be32(head, 36),
    }
}

/// Число переменной длины, как у смещений в pack.
fn offset(raw: &[u8], start: usize) -> Option<(usize, usize)> {
    let mut at = start;
    let mut byte = *raw.get(at)?;
    let mut value = (byte & 127) as usize;
    while byte & 128 != 0 {
        at += 1;
        byte = *raw.get(at)?;
        value = value.checked_add(1)?.checked_mul(128)? + (byte & 127) as usize;
    }
    Some((value, at + 1))
}

/// Разделённый index (расширение `link`): имя общего файла и две битовые карты —
/// удалённые и заменённые записи.
struct Split<'a> {
    shared: String,
    changes: &'a [u8],
}

fn split_of(raw: &[u8], end: usize) -> Option<Split<'_>> {
    let mut at = end;
    while at.checked_add(28)? <= raw.len() {
        let size = be32(raw, at + 4) as usize;
        if &raw[at..at + 4] == b"link" {
            let body = raw.get(at + 8..at.checked_add(8)?.checked_add(size)?)?;
            let shared = Oid::at(body, 0)?;
            if shared.is_zero() {
                return None;
            }
            return Some(Split {
                shared: shared.to_hex(),
                changes: &body[20..],
            });
        }
        at = at.checked_add(8)?.checked_add(size)?;
    }
    None
}

/// Какие из `count` записей отмечены в сжатой битовой карте EWAH, и место за ней.
/// Отметка за последней записью — порча: в восьми байтах умещаются миллиарды единиц.
fn numbers(raw: &[u8], start: usize, count: usize) -> Option<(Vec<bool>, usize)> {
    let mut out = vec![false; count];
    if start == raw.len() {
        return Some((out, start));
    }
    raw.get(start..start.checked_add(8)?)?;
    let words = be32(raw, start + 4) as usize;
    let end = words.checked_mul(8)?.checked_add(start + 8)?;
    let body = raw.get(start + 8..end)?;
    let word =
        |index: usize| (be32(body, index * 8) as u64) << 32 | be32(body, index * 8 + 4) as u64;
    let mut position = 0usize;
    let mut index = 0;
    while index < words {
        // Слово-заголовок: повторяемый бит, число одинаковых слов, число обычных.
        let head = word(index);
        index += 1;
        let run = ((head >> 1 & 0xffff_ffff) * 64) as usize;
        let next = position.checked_add(run)?;
        if head & 1 == 1 {
            out.get_mut(position..next)?.fill(true);
        }
        position = next;
        for _ in 0..head >> 33 {
            if index >= words {
                return None;
            }
            let value = word(index);
            index += 1;
            for bit in 0..64 {
                if value >> bit & 1 == 1 {
                    *out.get_mut(position.checked_add(bit)?)? = true;
                }
            }
            position = position.checked_add(64)?;
        }
    }
    Some((out, end.checked_add(4)?))
}
