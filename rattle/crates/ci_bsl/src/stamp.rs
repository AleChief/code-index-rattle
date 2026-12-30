//! Отпечаток файлов, из которых построены данные 1С.
//!
//! О файлах из индекса говорит `content_hash`. Выгрузка читается с диска, поэтому в счёт
//! идёт и то, чего в индексе нет: `ConfigDumpInfo.xml`, XML сверх предела размера,
//! исключённые шаблоном файлы, двоичные макеты. Их хеши считаются здесь.
//!
//! Эти файлы находит обход папки. Но разбор ходит и туда, куда обход не заходит: в
//! исключённые папки и по ссылкам. Такие места он запоминает (`Repo::visits`), и следующая
//! сверка смотрит на них же.

use ci_base::hash::sha256;
use ci_base::index::{Category, Index};
use ci_bsl_graph::sources::{Need, is_source, need};
use ci_bsl_meta::common::is_dump_folder;
use ci_bsl_meta::files::{Place, Repo};
use ci_bsl_meta::paths;
use ci_bsl_parts::MAX_SCHEMA_BYTES;
pub use ci_bsl_store::{Hash, Side};
use ci_index::clock;
use ci_words::bytes::{put_number, put_text};
use std::time::{SystemTime, UNIX_EPOCH};

/// Файл не читается: такая запись никогда не считается проверенной.
const UNREADABLE: Hash = [0; 32];
/// Места вне обхода: ничего нет; есть файл, а содержимое на данные не влияет.
const MISSING: Hash = [1; 32];
const PRESENT: Hash = [2; 32];

/// По началу макета видно, текст ли это.
const HEAD: usize = 64 * 1024;

/// Файлу, изменённому прямо перед чтением, верить нельзя: следующая правка могла не
/// сдвинуть его время. То же правило у `ci_index`.
const RACY_SECONDS: u64 = 2;

#[derive(Debug, Clone, PartialEq)]
pub struct Stamp {
    pub digest: Hash,
    /// По возрастанию пути.
    pub sides: Vec<Side>,
}

fn now() -> u64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(passed) => passed.as_secs(),
        Err(_) => 0,
    }
}

fn find<'a>(sides: &'a [Side], path: &str) -> Option<&'a Side> {
    let found = sides.binary_search_by(|side: &Side| side.path.as_str().cmp(path));
    sides.get(found.ok()?)
}

/// Прежний хеш и время его чтения, если файл с тех пор не менялся.
fn known_hash(known: &[Side], path: &str, size: u64, mtime: u64) -> Option<(u64, Hash)> {
    let side = find(known, path)?;
    let is_settled = mtime / 1_000_000_000 + RACY_SECONDS < side.read_at;
    if side.size == size && side.mtime == mtime && is_settled && side.hash != UNREADABLE {
        Some((side.read_at, side.hash))
    } else {
        None
    }
}

/// Бывает ли с таким началом текст. Два последних байта начала могли разрезать знак.
fn is_text(head: &[u8]) -> bool {
    if head.starts_with(&[0xFF, 0xFE]) || head.starts_with(&[0xFE, 0xFF]) {
        return true;
    }
    match std::str::from_utf8(head) {
        Ok(_) => true,
        Err(error) => error.error_len().is_none(),
    }
}

fn hash_of(repo: &Repo, path: &str, size: u64, need: Need) -> Hash {
    if need == Need::Head {
        // Разбор ищет в макете схему и читает её всю. Из остальных нужен только размер.
        let head = repo.head(path, HEAD);
        if size > MAX_SCHEMA_BYTES || !is_text(&head) {
            return sha256(&head);
        }
    }
    match std::fs::read(repo.full(path).as_str()) {
        Ok(bytes) => sha256(&bytes),
        Err(_) => UNREADABLE,
    }
}

/// Содержимое папки: разбор берёт из неё имена.
fn listing(repo: &Repo, path: &str) -> Hash {
    let mut text = Vec::new();
    for entry in repo.entries(path).unwrap_or_default() {
        put_text(&mut text, entry.name.as_str());
        text.push(if entry.is_dir { 1 } else { 0 });
        text.push(if entry.is_file { 1 } else { 0 });
    }
    sha256(&text)
}

fn side(path: String, size: u64, mtime: u64, read_at: u64, hash: Hash) -> Side {
    Side {
        path,
        size,
        mtime,
        read_at,
        hash,
    }
}

/// Запись о месте, которое лежит вне индекса. Хеш из `known` берётся, если место не менялось.
fn side_of(repo: &Repo, path: String, place: Place, known: &[Side]) -> Side {
    let need = need(paths::file_name(path.as_str()).unwrap_or(""));
    let (size, mtime) = match place {
        Place::Missing => return side(path, 0, 0, 0, MISSING),
        Place::File(_, _) if need == Need::Nothing => return side(path, 0, 0, 0, PRESENT),
        Place::File(size, mtime) => (size, mtime),
        Place::Folder(mtime) => (0, mtime),
    };
    if let Some((read_at, hash)) = known_hash(known, path.as_str(), size, mtime) {
        return side(path, size, mtime, read_at, hash);
    }
    let read_at = now();
    let hash = match place {
        Place::Folder(_) => listing(repo, path.as_str()),
        _ => hash_of(repo, path.as_str(), size, need),
    };
    side(path, size, mtime, read_at, hash)
}

fn is_in_dump(path: &str) -> bool {
    for part in path.split('/') {
        if is_dump_folder(part) {
            return true;
        }
    }
    false
}

/// Места, которые видит обход: файлы выгрузки не из индекса, ссылки на папки и исключённые
/// папки внутри выгрузки — у тех путь кончается на `/` и важно одно то, что они есть.
/// `known` — прежний список: неизменившиеся файлы из него не перечитываются.
fn walked(repo: &Repo, index: &Index, known: &[Side]) -> Vec<Side> {
    let mut out: Vec<Side> = Vec::new();
    let mut stack = vec![String::new()];
    while let Some(dir) = stack.pop() {
        for entry in repo.entries(dir.as_str()).unwrap_or_default() {
            let path = paths::join(dir.as_str(), entry.name.as_str());
            if entry.is_dir {
                if !repo.is_excluded(entry.name.as_str()) {
                    stack.push(path);
                } else if is_in_dump(path.as_str()) {
                    out.push(side(format!("{path}/"), 0, 0, 0, PRESENT));
                }
                continue;
            }
            let is_needed = need(entry.name.as_str()) != Need::Nothing;
            if entry.is_file && (!is_needed || index.find(path.as_str()).is_some()) {
                continue;
            }
            // По ссылкам разбор ходит, поэтому здесь свойства их цели.
            let place = repo.look(path.as_str());
            match place {
                Place::Missing => {}
                Place::File(_, _) if !is_needed => {}
                _ => out.push(side_of(repo, path, place, known)),
            }
        }
    }
    out.sort_by(|a: &Side, b: &Side| a.path.cmp(&b.path));
    out
}

/// Лежит ли место там, куда обход не заходит.
fn is_outside(repo: &Repo, side: &Side) -> bool {
    !side.path.ends_with('/') && repo.is_outside(side.path.as_str())
}

/// Есть ли среди `others` такая же запись. Места вне обхода не в счёт.
fn is_kept(repo: &Repo, side: &Side, others: &[Side]) -> bool {
    match find(others, side.path.as_str()) {
        Some(other) if other.size == side.size && other.hash == side.hash => true,
        _ => is_outside(repo, side),
    }
}

/// Одинаково ли то, что видит обход.
fn is_walked_same(repo: &Repo, old: &[Side], new: &[Side]) -> bool {
    for side in old {
        if !is_kept(repo, side, new) {
            return false;
        }
    }
    for side in new {
        if !is_kept(repo, side, old) {
            return false;
        }
    }
    true
}

impl Stamp {
    /// Места вне обхода — те же, что в `known`: пока ни одно из них не изменилось, разбор
    /// прочитал бы их и сейчас.
    pub fn take(index: &Index, known: &[Side]) -> Stamp {
        let repo = Repo::open(index.root.as_str());
        let sides = walked(&repo, index, known);
        let mut outside = Vec::new();
        for side in known {
            // Обычно обход нашёл все прежние места, и смотреть на папки незачем.
            if find(&sides, side.path.as_str()).is_none() && is_outside(&repo, side) {
                outside.push(side.path.clone());
            }
        }
        Stamp::of(&repo, index, known, sides, outside)
    }

    /// Состояние после разбора, который читал через `repo`. `false` — пока он шёл, что-то
    /// изменилось.
    pub fn after(index: &Index, before: &Stamp, repo: &Repo) -> (Stamp, bool) {
        let sides = walked(repo, index, &before.sides);
        let mut is_same = is_walked_same(repo, &before.sides, &sides);
        let mut outside = Vec::new();
        for (path, place) in repo.visits() {
            is_same = is_same && repo.look(path.as_str()) == place;
            outside.push(path);
        }
        let stamp = Stamp::of(repo, index, &before.sides, sides, outside);
        (stamp, is_same)
    }

    /// `sides` — что нашёл обход, `outside` — места, которых он не видит.
    fn of(
        repo: &Repo,
        index: &Index,
        known: &[Side],
        mut sides: Vec<Side>,
        outside: Vec<String>,
    ) -> Stamp {
        for path in outside {
            let place = repo.look(path.as_str());
            sides.push(side_of(repo, path, place, known));
        }
        sides.sort_by(|a: &Side, b: &Side| a.path.cmp(&b.path));
        Stamp {
            digest: digest(index, &sides),
            sides,
        }
    }
}

/// Места вне обхода, от которых зависят данные, какими они были при построении.
#[derive(Clone)]
pub struct Outside {
    repo: Repo,
    places: Vec<Side>,
}

impl Outside {
    pub fn new(root: &str, sides: &[Side]) -> Outside {
        let repo = Repo::open(root);
        let mut places = Vec::new();
        for side in sides {
            if is_outside(&repo, side) {
                places.push(side.clone());
            }
        }
        Outside { repo, places }
    }

    /// Пора ли обновить данные. Файлы не читаются, поэтому спрашивать можно часто.
    pub fn is_changed(&self) -> bool {
        for old in &self.places {
            let is_same = match self.repo.look(old.path.as_str()) {
                Place::Missing => old.hash == MISSING,
                Place::File(_, _) if old.hash == PRESENT => true,
                Place::File(size, time) => old.size == size && old.mtime == time,
                Place::Folder(time) => old.size == 0 && old.mtime == time,
            };
            if !is_same {
                return true;
            }
        }
        false
    }
}

/// Отпечаток файлов из индекса и файлов `sides`.
pub fn digest(index: &Index, sides: &[Side]) -> Hash {
    let mut text = Vec::new();
    // Новый разбор кода даёт другой граф при тех же файлах.
    put_number(&mut text, u64::from(ci_index::FORMAT_VERSION));
    for entry in &index.files {
        if is_source(entry) {
            put_text(&mut text, entry.path.as_str());
            put_text(&mut text, entry.content_hash.as_str());
            put_text(&mut text, entry.language.as_str());
            text.push(if entry.category == Category::Code {
                1
            } else {
                0
            });
            text.push(if entry.oversize { 1 } else { 0 });
        }
    }
    // Пустого пути у файла не бывает: здесь кончается индекс.
    put_text(&mut text, "");
    for side in sides {
        put_text(&mut text, side.path.as_str());
        put_number(&mut text, side.size);
        text.extend_from_slice(&side.hash);
    }
    sha256(&text)
}

/// Чем файлы на диске отличаются от индекса. `None` — ничем.
///
/// Код берётся из индекса, а выгрузка — с диска. Если файл изменился после обновления
/// индекса, данные построены из смеси двух состояний, и хранить их нельзя.
pub fn drift(index: &Index) -> Option<Hash> {
    let mut text = Vec::new();
    for entry in &index.files {
        if !is_source(entry) {
            continue;
        }
        let full = paths::join(index.root.as_str(), entry.path.as_str());
        let (size, mtime) = match std::fs::symlink_metadata(full.as_str()) {
            Ok(meta) => match meta.modified() {
                Ok(time) => (meta.len(), clock::seconds(time)),
                Err(_) => (meta.len(), 0),
            },
            Err(_) => (u64::MAX, 0),
        };
        if i64::try_from(size) != Ok(entry.size) || mtime != entry.mtime {
            put_text(&mut text, entry.path.as_str());
            put_number(&mut text, size);
            text.extend_from_slice(&mtime.to_le_bytes());
        }
    }
    if text.is_empty() {
        None
    } else {
        Some(sha256(&text))
    }
}
