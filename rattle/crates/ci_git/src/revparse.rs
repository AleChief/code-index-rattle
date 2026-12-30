//! Разбор ревизий: `main~3`, `v1.2^{commit}`, `HEAD@{yesterday}`, `:/текст`.
//!
//! Порядок попыток — как у git: от него зависит, что значит неоднозначное имя.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use crate::approxidate::approxidate;
use crate::clock::Meter;
use crate::ere::{Options, Regex, Trouble, too_big};
use crate::object::{find_entry, parse_tag};
use crate::odb::{Kind, Object};
use crate::oid::{Oid, hex_value};
use crate::repo::Repo;
use crate::tz::Zone;

/// Предел вложенности записи `a^{…}^{…}` и `@{…}`.
const MAX_DEPTH: usize = 200;
const MAX_TAGS: usize = 1000;

/// Какого типа объект ожидается: разводит совпавшие сокращения.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    Any,
    Commit,
    Committish,
    Tree,
    Treeish,
    Blob,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// Не нашлось: можно попробовать прочитать запись иначе.
    Missing,
    /// git завершился бы сразу, не пробуя остального.
    Fatal,
}

/// Условия разбора вложенной записи.
#[derive(Clone, Copy, Debug)]
struct Mode {
    depth: usize,
    /// Разбор без `--quiet`: ветка без `@{upstream}` — ошибка сразу. Так git
    /// читает части диапазона и основу записей `X~N` и `X^N`.
    loud: bool,
}

impl Mode {
    fn deeper(self) -> Mode {
        Mode {
            depth: self.depth + 1,
            loud: self.loud,
        }
    }
}

/// Правила, по которым короткое имя ссылки становится полным.
fn full_names(name: &str) -> [String; 6] {
    [
        name.to_string(),
        format!("refs/{name}"),
        format!("refs/tags/{name}"),
        format!("refs/heads/{name}"),
        format!("refs/remotes/{name}"),
        format!("refs/remotes/{name}/HEAD"),
    ]
}

/// То же, что `git rev-parse --verify --quiet TEXT`: текст stdout без перевода
/// строки в конце. `None` — git завершился бы с ошибкой. Концовки `^-`, `^!` и `^@`
/// не разбираются: инструменты всегда дописывают после записи `^{commit}` или путь.
pub fn verify(repo: &mut Repo, text: &str) -> Option<String> {
    let mut out = match range(repo, text)? {
        Range::No => String::new(),
        Range::Printed(lines) => lines,
        Range::Yes => return None,
    };
    let name = match text.strip_prefix('^') {
        Some(rest) => {
            out.push('^');
            rest
        }
        None => text,
    };
    match resolve(repo, name, Want::Any) {
        Ok(oid) => {
            out.push_str(&oid.to_hex());
            Some(out)
        }
        Err(_) => None,
    }
}

enum Range {
    No,
    /// Обе части нашлись, и git их уже напечатал, но они не коммиты: после
    /// этого он ещё раз пробует запись целиком.
    Printed(String),
    Yes,
}

/// `A..B`, где обе части находятся: это диапазон, а не одна ревизия.
/// `None` — git завершился с ошибкой при разборе.
fn range(repo: &mut Repo, text: &str) -> Option<Range> {
    let at = match text.find("..") {
        Some(at) => at,
        None => return Some(Range::No),
    };
    let rest = &text[at + 2..];
    let symmetric = rest.starts_with('.');
    let rest = if symmetric { &rest[1..] } else { rest };
    if at == 0 && rest.is_empty() && !symmetric {
        return Some(Range::No);
    }
    let start = if at == 0 { "HEAD" } else { &text[..at] };
    let end = if rest.is_empty() { "HEAD" } else { rest };
    let mut ends = Vec::new();
    for part in [start, end] {
        match resolve_as(repo, part, Want::Committish, true) {
            Ok(oid) => ends.push(oid),
            Err(Failure::Missing) => return Some(Range::No),
            Err(Failure::Fatal) => return None,
        }
    }
    if symmetric {
        let commits = ends.iter().all(|oid: &Oid| commit_of(repo, oid).is_some());
        if !commits {
            return Some(Range::Printed(format!(
                "{}\n{}\n",
                ends[1].to_hex(),
                ends[0].to_hex()
            )));
        }
    }
    Some(Range::Yes)
}

/// Имя объекта по записи ревизии.
pub fn resolve(repo: &mut Repo, text: &str, want: Want) -> Result<Oid, Failure> {
    resolve_as(repo, text, want, false)
}

fn resolve_as(repo: &mut Repo, text: &str, want: Want, loud: bool) -> Result<Oid, Failure> {
    let mode = Mode { depth: 0, loud };
    // Для git запись — строка C.
    let text = match text.find('\0') {
        Some(end) => &text[..end],
        None => text,
    };
    match simple(repo, text, want, mode) {
        Err(Failure::Missing) => {}
        other => return other,
    }
    if let Some(rest) = text.strip_prefix(':') {
        if text.len() > 2 && rest.starts_with('/') {
            let tips = all_tips(repo);
            return search_message(repo, &rest[1..], tips);
        }
        return staged(repo, rest);
    }
    let mut depth = 0usize;
    let mut colon = None;
    for (at, byte) in text.bytes().enumerate() {
        if byte == b'{' {
            depth += 1;
        } else if byte == b'}' && depth > 0 {
            depth -= 1;
        } else if byte == b':' && depth == 0 {
            colon = Some(at);
            break;
        }
    }
    let colon = colon.ok_or(Failure::Missing)?;
    let tree = simple(repo, &text[..colon], Want::Treeish, mode)?;
    let path = relative_path(repo, &text[colon + 1..])?;
    match entry_at(repo, &tree, path.as_bytes()) {
        Some((_, oid)) => Ok(oid),
        None => Err(Failure::Missing),
    }
}

fn staged(repo: &mut Repo, rest: &str) -> Result<Oid, Failure> {
    let bytes = rest.as_bytes();
    let mut stage = 0;
    let mut path = rest;
    if bytes.len() >= 2 && bytes[1] == b':' && (b'0'..=b'3').contains(&bytes[0]) {
        stage = bytes[0] - b'0';
        path = &rest[2..];
    }
    let path = relative_path(repo, path)?;
    let entries = crate::staged::read(&repo.git_dir);
    match entries.get(&(path.into_bytes(), stage)) {
        Some(entry) if entry.mode != crate::object::MODE_TREE => Ok(entry.oid),
        _ => Err(Failure::Missing),
    }
}

/// `./имя` и `../имя` отсчитываются от текущей папки.
fn relative_path(repo: &Repo, path: &str) -> Result<String, Failure> {
    if !path.starts_with("./") && !path.starts_with("../") {
        return Ok(path.to_string());
    }
    if repo.work_tree.is_none() {
        return Err(Failure::Fatal);
    }
    let full = format!("{}{path}", repo.prefix);
    let mut parts: Vec<&str> = Vec::new();
    for part in full.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Err(Failure::Fatal);
                }
            }
            _ => parts.push(part),
        }
    }
    let mut out = parts.join("/");
    if !out.is_empty() && (full.ends_with('/') || full.ends_with("/.") || full.ends_with("/..")) {
        out.push('/');
    }
    Ok(out)
}

/// Режим и имя объекта по пути внутри дерева. Пустой путь — само дерево.
pub fn entry_at(repo: &mut Repo, root: &Oid, path: &[u8]) -> Option<(u32, Oid)> {
    let mut tree = tree_of(repo, root)?;
    if path.is_empty() {
        return Some((crate::object::MODE_TREE, tree));
    }
    let mut rest = path;
    loop {
        let object = repo.odb.read(&tree).ok()?;
        if object.kind != Kind::Tree {
            return None;
        }
        let end = match rest.iter().position(|byte| *byte == b'/') {
            Some(end) => end,
            None => rest.len(),
        };
        let entry = find_entry(&object.data, &rest[..end])?;
        if end == rest.len() {
            return Some((entry.mode, entry.oid));
        }
        if !entry.is_tree() {
            return None;
        }
        rest = &rest[end + 1..];
        if rest.is_empty() {
            return Some((entry.mode, entry.oid));
        }
        tree = entry.oid;
    }
}

/// Дерево коммита, тега или само дерево.
pub fn tree_of(repo: &mut Repo, oid: &Oid) -> Option<Oid> {
    let mut current = *oid;
    for _ in 0..MAX_TAGS {
        let object = repo.odb.read(&current).ok()?;
        match object.kind {
            Kind::Tree => return Some(current),
            Kind::Commit => current = crate::object::parse_commit(&object.data)?.tree,
            Kind::Tag => current = parse_tag(&object.data)?.0,
            Kind::Blob => return None,
        }
    }
    None
}

/// Снять теги, проверяя содержимое. Возвращает то, на что они указывают.
fn untag(repo: &mut Repo, oid: &Oid) -> Option<(Oid, Object)> {
    let mut current = *oid;
    for _ in 0..MAX_TAGS {
        let object = repo.odb.read_checked(&current).ok()?;
        if object.kind != Kind::Tag {
            return Some((current, object));
        }
        current = parse_tag(&object.data)?.0;
    }
    None
}

/// Коммит, на который указывает имя, возможно через теги.
fn commit_of(repo: &mut Repo, oid: &Oid) -> Option<Oid> {
    let (oid, object) = untag(repo, oid)?;
    if object.kind == Kind::Commit {
        Some(oid)
    } else {
        None
    }
}

/// Запись без `:` — основной разбор.
fn simple(repo: &mut Repo, text: &str, want: Want, mode: Mode) -> Result<Oid, Failure> {
    if mode.depth > MAX_DEPTH {
        return Err(Failure::Missing);
    }
    let bytes = text.as_bytes();
    let mut at = bytes.len();
    while at > 0 && bytes[at - 1].is_ascii_digit() {
        at -= 1;
    }
    if at > 0 && (bytes[at - 1] == b'~' || bytes[at - 1] == b'^') {
        let count = if at == bytes.len() {
            1
        } else {
            match text[at..].parse::<u32>() {
                Ok(count) if count <= i32::MAX as u32 => count,
                _ => return Err(Failure::Missing),
            }
        };
        let base = simple(
            repo,
            &text[..at - 1],
            Want::Committish,
            Mode {
                depth: mode.depth + 1,
                loud: true,
            },
        )?;
        let base = commit_of(repo, &base).ok_or(Failure::Missing)?;
        return if bytes[at - 1] == b'^' {
            parent(repo, &base, count)
        } else {
            ancestor(repo, &base, count)
        };
    }
    match peel(repo, text, mode) {
        Err(Failure::Missing) => {}
        other => return other,
    }
    match basic(repo, text, mode) {
        Err(Failure::Missing) => {}
        other => return other,
    }
    if let Some(oid) = described(repo, text) {
        return Ok(oid);
    }
    short(repo, text, want).ok_or(Failure::Missing)
}

fn parent(repo: &mut Repo, base: &Oid, number: u32) -> Result<Oid, Failure> {
    let commit = repo.commit(base).ok_or(Failure::Missing)?;
    if number == 0 {
        return Ok(*base);
    }
    match commit.parents.get(number as usize - 1) {
        Some(oid) => Ok(*oid),
        None => Err(Failure::Missing),
    }
}

fn ancestor(repo: &mut Repo, base: &Oid, count: u32) -> Result<Oid, Failure> {
    let mut current = *base;
    let mut meter = Meter::new(repo.clock);
    for _ in 0..count {
        // `info/grafts` бывает кольцом: тогда предков столько, сколько попросили.
        if meter.spend(64) {
            return Err(Failure::Fatal);
        }
        let commit = repo.commit(&current).ok_or(Failure::Missing)?;
        match commit.parents.first() {
            Some(oid) => current = *oid,
            None => return Err(Failure::Missing),
        }
    }
    Ok(current)
}

/// `X^{тип}`, `X^{}` и `X^{/текст}`.
fn peel(repo: &mut Repo, text: &str, mode: Mode) -> Result<Oid, Failure> {
    if text.len() < 4 || !text.ends_with('}') {
        return Err(Failure::Missing);
    }
    let at = match text.rfind("^{") {
        Some(at) if at > 0 => at,
        _ => return Err(Failure::Missing),
    };
    let body = &text[at + 2..];
    let mut kind = None;
    let mut inner = Want::Any;
    if body.starts_with("commit}") || body.starts_with('/') {
        kind = Some(Kind::Commit);
        inner = Want::Committish;
    } else if body.starts_with("tag}") {
        kind = Some(Kind::Tag);
    } else if body.starts_with("tree}") {
        kind = Some(Kind::Tree);
        inner = Want::Treeish;
    } else if body.starts_with("blob}") {
        kind = Some(Kind::Blob);
    } else if !body.starts_with("object}") && !body.starts_with('}') {
        return Err(Failure::Missing);
    }
    let outer = simple(repo, &text[..at], inner, mode.deeper())?;
    let object = repo
        .odb
        .read_checked(&outer)
        .map_err(|_| Failure::Missing)?;
    if body.starts_with("object}") {
        return Ok(outer);
    }
    let kind = match kind {
        Some(kind) => kind,
        None => {
            return match untag(repo, &outer) {
                Some((oid, _)) => Ok(oid),
                None => Err(Failure::Missing),
            };
        }
    };
    let found = peel_to(repo, outer, object, kind).ok_or(Failure::Missing)?;
    if let Some(pattern) = body.strip_prefix('/') {
        if pattern.starts_with('}') {
            return Ok(found);
        }
        return search_message(repo, &pattern[..pattern.len() - 1], vec![found]);
    }
    Ok(found)
}

fn peel_to(repo: &mut Repo, start: Oid, first: Object, kind: Kind) -> Option<Oid> {
    let mut oid = start;
    let mut object = first;
    for _ in 0..MAX_TAGS {
        if object.kind == kind {
            return Some(oid);
        }
        oid = match object.kind {
            Kind::Tag => parse_tag(&object.data)?.0,
            Kind::Commit => crate::object::parse_commit(&object.data)?.tree,
            Kind::Tree | Kind::Blob => return None,
        };
        object = repo.odb.read_checked(&oid).ok()?;
    }
    None
}

/// Путь из одних точек и косых черт или с пустой частью ссылкой быть не может.
fn is_vague(text: &str) -> bool {
    let mut slash = true;
    for byte in text.bytes() {
        match byte {
            b'/' => {
                if slash {
                    return true;
                }
                slash = true;
            }
            b'.' => {}
            _ => slash = false,
        }
    }
    slash
}

fn starts_with_mark(text: &str, marks: &[&str]) -> bool {
    marks
        .iter()
        .any(|mark: &&str| match text.get(..mark.len()) {
            Some(head) => head.eq_ignore_ascii_case(mark),
            None => false,
        })
}

const UPSTREAM: [&str; 2] = ["@{upstream}", "@{u}"];
const PUSH: [&str; 1] = ["@{push}"];

/// Полное имя, ссылка или запись журнала `ссылка@{…}`.
fn basic(repo: &mut Repo, text: &str, mode: Mode) -> Result<Oid, Failure> {
    if let Some(oid) = Oid::from_hex(text.as_bytes()) {
        return Ok(oid);
    }
    let bytes = text.as_bytes();
    let mut name = text;
    let mut selector = None;
    let mut prior = false;
    if text.ends_with('}') && bytes.len() >= 4 {
        let mut at = bytes.len() - 3;
        while at > 0 {
            at -= 1;
            if bytes[at] != b'@' || bytes[at + 1] != b'{' {
                continue;
            }
            if bytes[at + 2] == b'-' {
                if at != 0 {
                    return Err(Failure::Missing);
                }
                prior = true;
                continue;
            }
            let rest = &text[at..];
            if !starts_with_mark(rest, &UPSTREAM) && !starts_with_mark(rest, &PUSH) {
                selector = Some(&text[at + 2..text.len() - 1]);
                name = &text[..at];
            }
            break;
        }
    }
    let selector = selector.filter(|selector: &&str| !selector.is_empty());
    if !name.is_empty() && is_vague(name) {
        return Err(Failure::Missing);
    }
    if prior {
        if let Some((branch, _)) = prior_branch(repo, name) {
            if let Some(oid) = Oid::from_hex(branch.as_bytes()) {
                return Ok(oid);
            }
        }
    }
    let selector = match selector {
        None => {
            let name = substitute(repo, name, mode)?.unwrap_or_else(|| name.to_string());
            for full in full_names(&name).iter() {
                if let Some((_, oid)) = repo.refs.resolve(full) {
                    return Ok(oid);
                }
            }
            return Err(Failure::Missing);
        }
        Some(selector) => selector,
    };
    let mut found = None;
    if name.is_empty() {
        for full in full_names("HEAD").iter() {
            if let Some(hit) = repo.refs.resolve(full) {
                found = Some(hit);
                break;
            }
        }
    } else {
        let loud = Mode {
            depth: mode.depth,
            loud: true,
        };
        let name = substitute(repo, name, loud)?.unwrap_or_else(|| name.to_string());
        for full in full_names(&name).iter() {
            let (last, oid) = match repo.refs.resolve(full) {
                Some(hit) => hit,
                None => continue,
            };
            if repo.refs.has_log(full) {
                found = Some((full.clone(), oid));
            } else if last != *full && repo.refs.has_log(&last) {
                found = Some((last, oid));
            } else {
                continue;
            }
            break;
        }
    }
    let (log, oid) = found.ok_or(Failure::Missing)?;
    from_log(repo, &log, oid, selector)
}

/// Состояние ссылки по её журналу: `@{3}` или `@{yesterday}`.
fn from_log(repo: &mut Repo, log: &str, current: Oid, selector: &str) -> Result<Oid, Failure> {
    let mut number = -1i64;
    let mut moment = 0u64;
    if selector.bytes().all(|byte: u8| byte.is_ascii_digit()) {
        number = selector.parse::<i64>().unwrap_or(-1);
        if number > i32::MAX as i64 {
            number = -1;
        }
    }
    if number >= 100_000_000 {
        moment = number as u64;
        number = -1;
    } else if number < 0 {
        let (time, good) = approxidate(selector, now(), &Zone::system());
        if !good {
            return Err(Failure::Missing);
        }
        moment = time;
    }
    let entries = repo.refs.log(log);
    if number == 0 {
        return match entries.last() {
            Some(entry) => Ok(entry.new),
            None => Ok(current),
        };
    }
    let oldest = match entries.first() {
        Some(entry) => entry,
        None => return Err(Failure::Fatal),
    };
    let mut newer: Option<Oid> = None;
    let mut left = number;
    for entry in entries.iter().rev() {
        if left > 0 {
            left -= 1;
        }
        if left == 0 && !entry.old.is_zero() {
            return Ok(entry.old);
        }
        if entry.time <= moment {
            let gap = matches!(newer, Some(old) if !old.is_zero());
            return Ok(if gap || entry.time == moment {
                entry.new
            } else {
                current
            });
        }
        newer = Some(entry.old);
    }
    // У `@{never}` момент нулевой: git тогда жалуется, как на номер.
    if number > 0 || moment == 0 {
        return Err(Failure::Fatal);
    }
    Ok(if oldest.old.is_zero() {
        oldest.new
    } else {
        oldest.old
    })
}

/// Сейчас, в секундах от 1970 года.
pub fn now() -> i64 {
    match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(passed) => passed.as_secs() as i64,
        Err(_) => 0,
    }
}

/// `@{-N}` в начале: ветка, с которой ушли N переключений назад, и длина записи.
fn prior_branch(repo: &mut Repo, text: &str) -> Option<(String, usize)> {
    let rest = text.strip_prefix("@{-")?;
    let end = rest.find('}')?;
    let digits = &rest[..end];
    if digits.is_empty() || !digits.bytes().all(|byte: u8| byte.is_ascii_digit()) {
        return None;
    }
    let mut left = digits.parse::<u64>().unwrap_or(u64::MAX);
    if left == 0 {
        return None;
    }
    for entry in repo.refs.log("HEAD").iter().rev() {
        let rest = match entry.message.strip_prefix("checkout: moving from ") {
            Some(rest) => rest,
            None => continue,
        };
        if let Some(at) = rest.find(" to ") {
            left -= 1;
            if left == 0 {
                return Some((rest[..at].to_string(), end + 4));
            }
        }
    }
    None
}

/// Подставить имя ветки вместо `@`, `@{-N}`, `ветка@{u}`. `None` — подставлять
/// нечего или запись разобрана не до конца.
fn substitute(repo: &mut Repo, text: &str, mode: Mode) -> Result<Option<String>, Failure> {
    if mode.depth > MAX_DEPTH {
        return Ok(None);
    }
    if text.starts_with("@{-") {
        if let Some((branch, used)) = prior_branch(repo, text) {
            let full = format!("{branch}{}", &text[used..]);
            if used == text.len() {
                return Ok(Some(branch));
            }
            return substitute(repo, &full, mode.deeper());
        }
    }
    if text == "@" {
        return Ok(Some("HEAD".to_string()));
    }
    if text.starts_with("@@{") {
        return substitute(repo, &format!("HEAD{}", &text[1..]), mode.deeper());
    }
    for (at, byte) in text.bytes().enumerate() {
        if byte == b':' {
            break;
        }
        if byte != b'@' {
            continue;
        }
        if repo.clock.is_over() {
            return Err(Failure::Fatal);
        }
        let rest = &text[at..];
        let (found, whole) = if starts_with_mark(rest, &UPSTREAM) {
            let whole = UPSTREAM
                .iter()
                .any(|mark: &&str| rest.eq_ignore_ascii_case(mark));
            (crate::upstream::upstream(repo, &text[..at]), whole)
        } else if starts_with_mark(rest, &PUSH) {
            (
                crate::upstream::push(repo, &text[..at]),
                rest.len() == PUSH[0].len(),
            )
        } else {
            continue;
        };
        if found.is_some() {
            return Ok(if whole { found } else { None });
        }
        if mode.loud {
            return Err(Failure::Fatal);
        }
    }
    Ok(None)
}

/// Хвост `-gСОКРАЩЕНИЕ` из вывода `git describe`.
fn described(repo: &mut Repo, text: &str) -> Option<Oid> {
    let bytes = text.as_bytes();
    let mut at = bytes.len();
    while at > 2 {
        at -= 1;
        if hex_value(bytes[at]).is_none() && bytes[at] == b'g' && bytes[at - 1] == b'-' {
            return short(repo, &text[at + 1..], Want::Commit);
        }
    }
    None
}

/// Сокращённое имя объекта: от четырёх цифр.
fn short(repo: &mut Repo, text: &str, want: Want) -> Option<Oid> {
    if text.len() < 4 || text.len() > 40 {
        return None;
    }
    if !text.bytes().all(|byte: u8| hex_value(byte).is_some()) {
        return None;
    }
    let found = repo.odb.with_prefix(text);
    if found.len() == 1 {
        return found.first().copied();
    }
    let want = if want == Want::Any {
        default_want(repo)
    } else {
        want
    };
    if want == Want::Any {
        return None;
    }
    let mut good = None;
    for oid in found.iter() {
        if repo.clock.is_over() {
            return None;
        }
        if suits(repo, oid, want) {
            if good.is_some() {
                return None;
            }
            good = Some(*oid);
        }
    }
    good
}

fn default_want(repo: &Repo) -> Want {
    match repo.config.get("core.disambiguate") {
        Some("commit") => Want::Commit,
        Some("committish") => Want::Committish,
        Some("tree") => Want::Tree,
        Some("treeish") => Want::Treeish,
        Some("blob") => Want::Blob,
        _ => Want::Any,
    }
}

fn suits(repo: &mut Repo, oid: &Oid, want: Want) -> bool {
    let kind = match repo.odb.info(oid) {
        Some((kind, _)) => kind,
        None => return false,
    };
    match want {
        Want::Any => true,
        Want::Commit => kind == Kind::Commit,
        Want::Tree => kind == Kind::Tree,
        Want::Blob => kind == Kind::Blob,
        Want::Committish | Want::Treeish => {
            let last = if kind == Kind::Tag {
                match untag(repo, oid) {
                    Some((_, object)) => object.kind,
                    None => return false,
                }
            } else {
                kind
            };
            last == Kind::Commit || (want == Want::Treeish && last == Kind::Tree)
        }
    }
}

/// Коммиты всех ссылок и HEAD: с них начинается поиск `:/текст`.
fn all_tips(repo: &mut Repo) -> Vec<Oid> {
    let mut out = Vec::new();
    for (_, oid) in repo.refs.list("refs/") {
        if repo.clock.is_over() {
            break;
        }
        if let Some(oid) = commit_of(repo, &oid) {
            out.push(oid);
        }
    }
    if let Some((_, oid)) = repo.refs.resolve("HEAD") {
        if let Some(oid) = commit_of(repo, &oid) {
            out.push(oid);
        }
    }
    out.reverse();
    out
}

/// Самый новый коммит, сообщение которого подходит под выражение.
fn search_message(repo: &mut Repo, pattern: &str, tips: Vec<Oid>) -> Result<Oid, Failure> {
    let mut pattern = pattern;
    let mut negative = false;
    if let Some(rest) = pattern.strip_prefix('!') {
        if let Some(rest) = rest.strip_prefix('-') {
            negative = true;
            pattern = rest;
        } else if rest.starts_with('!') {
            pattern = rest;
        } else {
            return Err(Failure::Missing);
        }
    }
    let options = Options {
        extended: true,
        ignore_case: false,
    };
    let regex = match Regex::new(pattern.as_bytes(), options) {
        Ok(regex) => regex,
        Err(Trouble::Invalid) => return Err(Failure::Missing),
        Err(Trouble::TooBig) => {
            repo.trouble = Some(too_big(pattern));
            return Err(Failure::Fatal);
        }
    };
    let mut meter = Meter::new(repo.clock);
    // Очередь по убыванию времени, при равном — в порядке поступления.
    let mut queue: BTreeMap<(Reverse<u64>, u64), Oid> = BTreeMap::new();
    let mut seen: BTreeSet<Oid> = BTreeSet::new();
    let mut number = 0u64;
    let mut wave = tips;
    loop {
        if meter.spend(1024) {
            return Err(Failure::Fatal);
        }
        for oid in wave.iter() {
            if seen.insert(*oid) {
                if let Some(commit) = repo.commit(oid) {
                    queue.insert((Reverse(commit.time), number), *oid);
                    number += 1;
                }
            }
        }
        let oid = match queue.pop_first() {
            Some((_, oid)) => oid,
            None => return Err(Failure::Missing),
        };
        wave = match repo.commit(&oid) {
            Some(commit) => commit.parents.clone(),
            None => Vec::new(),
        };
        let object = match repo.odb.read(&oid) {
            Ok(object) => object,
            Err(_) => continue,
        };
        let end = match object.data.iter().position(|byte| *byte == 0) {
            Some(end) => end,
            None => object.data.len(),
        };
        let text = &object.data[..end];
        let hit = match text.windows(2).position(|pair: &[u8]| pair == b"\n\n") {
            Some(at) => regex.is_match(&text[at + 2..], &mut meter),
            None => false,
        };
        if hit != negative {
            return Ok(oid);
        }
    }
}
