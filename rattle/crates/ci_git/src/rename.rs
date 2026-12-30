//! Переименования и копии: какой добавленный файл сделан из какого удалённого.
//!
//! Порядок поиска тот же, что у git: сначала точные совпадения, затем файлы
//! с одинаковым именем, затем сравнение каждого с каждым.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use crate::clock::Meter;
use crate::failure::LATE;
use crate::files::Files;
use crate::odb::MAX_OBJECT;
use crate::oid::Oid;
use crate::repo::Repo;
use crate::treediff::{Change, File, Status};

pub const MAX_SCORE: u64 = 60_000;
const MIN_SCORE: u64 = 30_000;
/// Сколько лучших источников помнить для каждого файла.
const BEST: usize = 4;
const HASH_BASE: u32 = 107_927;
/// Сколько отпечатков помнить между сравнениями.
const MAX_KEPT: usize = 40_000_000;

/// Сколько байт текста приходится на каждый отпечаток куска.
type Pieces = Vec<(u32, u64)>;

/// Разбить текст на куски до 64 байт или до конца строки. Последний неполный
/// кусок git 2.43 не считает.
fn pieces(text: &[u8], binary: bool) -> Pieces {
    let mut counts: BTreeMap<u32, u64> = BTreeMap::new();
    let (mut first, mut second) = (0u32, 0u32);
    let mut length = 0u64;
    for index in 0..text.len() {
        let byte = text[index];
        if !binary && byte == b'\r' && text.get(index + 1) == Some(&b'\n') {
            continue;
        }
        let before = first;
        first = (first << 7) ^ (second >> 25);
        second = (second << 7) ^ (before >> 25);
        first = first.wrapping_add(byte as u32);
        length += 1;
        if length < 64 && byte != b'\n' {
            continue;
        }
        let hash = first.wrapping_add(second.wrapping_mul(0x61)) % HASH_BASE;
        *counts.entry(hash).or_insert(0) += length;
        length = 0;
        first = 0;
        second = 0;
    }
    counts.into_iter().collect()
}

/// Сколько байт источника нашлось в новом файле.
fn copied(old: &Pieces, new: &Pieces) -> u64 {
    let mut total = 0;
    let mut at = 0;
    for (hash, count) in old.iter() {
        while at < new.len() && new[at].0 < *hash {
            at += 1;
        }
        if at < new.len() && new[at].0 == *hash {
            total += (*count).min(new[at].1);
        }
    }
    total
}

fn base_name(path: &[u8]) -> &[u8] {
    match path.iter().rposition(|byte| *byte == b'/') {
        Some(at) => &path[at + 1..],
        None => path,
    }
}

struct Source {
    /// Номер изменения в исходном списке.
    change: usize,
    path: Rc<Vec<u8>>,
    file: File,
    /// Сколько раз уже использован; у изменённого файла начинается с единицы.
    used: usize,
    is_changed: bool,
}

struct Target {
    change: usize,
    path: Rc<Vec<u8>>,
    file: File,
    /// Найденный источник и сходство.
    found: Option<(usize, u64)>,
}

#[derive(Clone, Copy)]
struct Candidate {
    /// `None` — место не занято.
    pair: Option<(usize, usize)>,
    score: u64,
    same_name: bool,
}

impl Candidate {
    /// Стоит ли кандидат после другого.
    fn is_worse(&self, other: &Candidate) -> bool {
        match (self.pair, other.pair) {
            (None, Some(_)) => true,
            (_, None) => false,
            _ => (self.score, self.same_name) < (other.score, other.same_name),
        }
    }
}

struct Finder<'a> {
    files: &'a mut Files,
    sources: Vec<Source>,
    targets: Vec<Target>,
    pieces: BTreeMap<(Rc<Vec<u8>>, Oid), Rc<Pieces>>,
    kept: usize,
    copies: bool,
    meter: Meter,
}

/// Найти переименования. `limit` — предел из `diff.renameLimit`, 0 — нет предела.
pub fn detect(
    repo: &mut Repo,
    changes: Vec<Change>,
    copies: bool,
    limit: u64,
    files: &mut Files,
) -> Result<Vec<Change>, String> {
    let mut finder = Finder {
        files,
        sources: Vec::new(),
        targets: Vec::new(),
        pieces: BTreeMap::new(),
        kept: 0,
        copies,
        meter: Meter::new(repo.clock),
    };
    for (index, change) in changes.iter().enumerate() {
        match (&change.old, &change.new) {
            (None, Some(file)) => finder.targets.push(Target {
                change: index,
                path: change.path.clone(),
                file: *file,
                found: None,
            }),
            (Some(file), new) => {
                if new.is_none() || copies {
                    finder.sources.push(Source {
                        change: index,
                        path: change.path.clone(),
                        file: *file,
                        used: usize::from(new.is_some()),
                        is_changed: change.old != change.new,
                    });
                }
            }
            (None, None) => {}
        }
    }
    if finder.sources.is_empty() || finder.targets.is_empty() {
        return Ok(changes);
    }
    finder.exact();
    if !copies {
        finder.by_name(repo)?;
    }
    finder.by_content(repo, limit)?;
    Ok(finder.collect(changes))
}

impl<'a> Finder<'a> {
    /// Источники, которые ещё можно использовать.
    fn free_sources(&self) -> Vec<usize> {
        let mut out = Vec::new();
        for (index, source) in self.sources.iter().enumerate() {
            if self.copies || source.used == 0 {
                out.push(index);
            }
        }
        out
    }

    fn record(&mut self, target: usize, source: usize, score: u64) {
        self.targets[target].found = Some((source, score));
        self.sources[source].used += 1;
    }

    /// Файлы с тем же содержимым.
    fn exact(&mut self) {
        let mut same: BTreeMap<Oid, Vec<usize>> = BTreeMap::new();
        for (index, source) in self.sources.iter().enumerate() {
            same.entry(source.file.oid).or_default().push(index);
        }
        for number in 0..self.targets.len() {
            let target = &self.targets[number];
            let list = match same.get(&target.file.oid) {
                Some(list) => list,
                None => continue,
            };
            let mut best: Option<(usize, usize)> = None;
            let mut left = 100;
            for index in list.iter() {
                let source = &self.sources[*index];
                let regular = source.file.is_regular() && target.file.is_regular();
                if !regular && source.file.mode != target.file.mode {
                    continue;
                }
                if source.used > 0 && !self.copies {
                    continue;
                }
                let score = usize::from(source.used == 0)
                    + usize::from(base_name(&source.path) == base_name(&target.path));
                if best.is_none_or(|best: (usize, usize)| score > best.1) {
                    best = Some((*index, score));
                    if score == 2 {
                        break;
                    }
                }
                left -= 1;
                if left == 0 {
                    break;
                }
            }
            if let Some((source, _)) = best {
                self.record(number, source, MAX_SCORE);
            }
        }
    }

    fn pieces_of(
        &mut self,
        repo: &mut Repo,
        path: &Rc<Vec<u8>>,
        file: &File,
    ) -> Result<Rc<Pieces>, String> {
        let key = (path.clone(), file.oid);
        if let Some(known) = self.pieces.get(&key) {
            return Ok(known.clone());
        }
        let text = self.files.open(repo, path, file)?;
        let binary = self.files.is_binary(repo, path, Some(file))?;
        let found = Rc::new(pieces(&text, binary));
        self.kept += found.len();
        if self.kept > MAX_KEPT {
            self.pieces.clear();
            self.kept = found.len();
        }
        if self.meter.spend(text.len() / 8) {
            return Err(LATE.to_string());
        }
        self.pieces.insert(key, found.clone());
        Ok(found)
    }

    /// Сходство от 0 до 60000; 0 — заведомо меньше `least`.
    fn similarity(
        &mut self,
        repo: &mut Repo,
        source: usize,
        target: usize,
        least: u64,
    ) -> Result<u64, String> {
        let (old_path, old) = (self.sources[source].path.clone(), self.sources[source].file);
        let (new_path, new) = (self.targets[target].path.clone(), self.targets[target].file);
        if !old.is_regular() || !new.is_regular() {
            return Ok(0);
        }
        let old_size = self.files.size(repo, &old)?;
        let new_size = self.files.size(repo, &new)?;
        let largest = old_size.max(new_size);
        let gap = largest - old_size.min(new_size);
        if largest.saturating_mul(MAX_SCORE - least) < gap.saturating_mul(MAX_SCORE)
            || new_size == 0
            || largest > MAX_OBJECT as u64
        {
            return Ok(0);
        }
        let old_pieces = self.pieces_of(repo, &old_path, &old)?;
        let new_pieces = self.pieces_of(repo, &new_path, &new)?;
        if self.meter.spend(old_pieces.len() + new_pieces.len()) {
            return Err(LATE.to_string());
        }
        Ok(copied(&old_pieces, &new_pieces) * MAX_SCORE / largest)
    }

    /// Файлы, имя которых встречается среди удалённых и добавленных один раз.
    fn by_name(&mut self, repo: &mut Repo) -> Result<(), String> {
        let percent = match std::env::var("GIT_BASENAME_FACTOR") {
            Ok(value) => leading_number(&value).min(100),
            Err(_) => 50,
        };
        let least = MIN_SCORE + (MAX_SCORE - MIN_SCORE) * percent / 100;
        let free = self.free_sources();
        let mut old: BTreeMap<Vec<u8>, Option<usize>> = BTreeMap::new();
        for index in free.iter() {
            let name = base_name(&self.sources[*index].path).to_vec();
            old.entry(name)
                .and_modify(|entry| *entry = None)
                .or_insert(Some(*index));
        }
        let mut new: BTreeMap<Vec<u8>, Option<usize>> = BTreeMap::new();
        for (index, target) in self.targets.iter().enumerate() {
            if target.found.is_none() {
                let name = base_name(&target.path).to_vec();
                new.entry(name)
                    .and_modify(|entry| *entry = None)
                    .or_insert(Some(index));
            }
        }
        for source in free {
            let name = base_name(&self.sources[source].path).to_vec();
            if let (Some(Some(_)), Some(Some(target))) = (old.get(&name), new.get(&name)) {
                let target = *target;
                let score = self.similarity(repo, source, target, least)?;
                if score >= least {
                    self.record(target, source, score);
                }
            }
        }
        Ok(())
    }

    fn by_content(&mut self, repo: &mut Repo, limit: u64) -> Result<(), String> {
        let mut sources = self.free_sources();
        let mut targets = Vec::new();
        for (index, target) in self.targets.iter().enumerate() {
            if target.found.is_none() {
                targets.push(index);
            }
        }
        let most = match limit {
            0 => u64::MAX,
            _ => limit.saturating_mul(limit) / (targets.len() as u64).max(1),
        };
        if sources.len() as u64 > most {
            // Слишком много: неизменённые файлы отпадают первыми.
            sources.retain(|index: &usize| self.sources[*index].is_changed);
        }
        if sources.is_empty() || targets.is_empty() || sources.len() as u64 > most {
            return Ok(());
        }
        let empty = Candidate {
            pair: None,
            score: 0,
            same_name: false,
        };
        let mut all: Vec<Candidate> = Vec::with_capacity(targets.len() * BEST);
        for target in targets.iter() {
            let mut best = [empty; BEST];
            for source in sources.iter() {
                if self.meter.spend(32) {
                    return Err(LATE.to_string());
                }
                let score = self.similarity(repo, *source, *target, MIN_SCORE)?;
                let same_name = base_name(&self.sources[*source].path)
                    == base_name(&self.targets[*target].path);
                let candidate = Candidate {
                    pair: Some((*source, *target)),
                    score,
                    same_name,
                };
                let mut worst = 0;
                for index in 1..BEST {
                    if best[index].is_worse(&best[worst]) {
                        worst = index;
                    }
                }
                if best[worst].is_worse(&candidate) {
                    best[worst] = candidate;
                }
            }
            all.extend_from_slice(&best);
        }
        // Сортировка устойчивая: равные остаются в прежнем порядке.
        all.sort_by(|left: &Candidate, right: &Candidate| {
            (right.pair.is_some(), right.score, right.same_name).cmp(&(
                left.pair.is_some(),
                left.score,
                left.same_name,
            ))
        });
        for reuse in [false, true] {
            if reuse && !self.copies {
                break;
            }
            for candidate in all.iter() {
                let (source, target) = match candidate.pair {
                    Some(pair) if candidate.score >= MIN_SCORE => pair,
                    _ => break,
                };
                if self.targets[target].found.is_some() || (!reuse && self.sources[source].used > 0)
                {
                    continue;
                }
                self.record(target, source, candidate.score);
            }
        }
        Ok(())
    }

    fn collect(self, changes: Vec<Change>) -> Vec<Change> {
        let mut consumed = BTreeSet::new();
        let mut left: Vec<usize> = Vec::new();
        for source in self.sources.iter() {
            left.push(source.used);
            if source.used > 0 && changes[source.change].new.is_none() {
                consumed.insert(source.change);
            }
        }
        let mut renames: BTreeMap<usize, (usize, u64)> = BTreeMap::new();
        for target in self.targets.iter() {
            if let Some(found) = target.found {
                renames.insert(target.change, found);
            }
        }
        let mut out = Vec::with_capacity(changes.len());
        for (index, mut change) in changes.into_iter().enumerate() {
            if consumed.contains(&index) {
                continue;
            }
            if let Some((source, score)) = renames.get(&index) {
                change.old_path = self.sources[*source].path.clone();
                change.old = Some(self.sources[*source].file);
                change.score = *score as u32;
                // Последнее использование удалённого файла — переименование.
                left[*source] -= 1;
                change.status = if left[*source] > 0 {
                    Status::Copied
                } else {
                    Status::Renamed
                };
            }
            out.push(change);
        }
        out
    }
}

fn leading_number(text: &str) -> u64 {
    let mut value = 0u64;
    for byte in text.trim_start().bytes() {
        if !byte.is_ascii_digit() {
            break;
        }
        value = value
            .saturating_mul(10)
            .saturating_add((byte - b'0') as u64);
    }
    value
}
