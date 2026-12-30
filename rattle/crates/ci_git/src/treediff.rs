//! Сравнение двух деревьев: какие файлы добавлены, удалены и изменены.

use std::cmp::Ordering;
use std::rc::Rc;

use crate::attr::Attrs;
use crate::clock::Meter;
use crate::failure::LATE;
use crate::object::{TreeEntry, parse_tree};
use crate::odb::{Kind, ReadError};
use crate::oid::Oid;
use crate::pathspec::{Item, Pathspec};
use crate::repo::Repo;

/// Пределы на случай деревьев, которые многократно ссылаются на одно и то же:
/// несколько килобайт таких деревьев описывают миллиарды файлов.
const MAX_CHANGES: usize = 3_000_000;
const MAX_PATH_BYTES: usize = 512 * 1024 * 1024;
const MAX_VISITED: u64 = 400_000_000;
/// Сколько байт деревьев держать разобранными: в памяти они в три раза больше.
const MAX_TREES: usize = 256 * 1024 * 1024;

/// Файл на одной стороне сравнения.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct File {
    pub mode: u32,
    pub oid: Oid,
}

impl File {
    pub fn is_regular(&self) -> bool {
        self.mode & 0o170000 == 0o100000
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Added,
    Deleted,
    Modified,
    /// Обычный файл стал ссылкой или подмодулем либо наоборот.
    Retyped,
    Renamed,
    Copied,
}

impl Status {
    pub fn letter(self) -> char {
        match self {
            Status::Added => 'A',
            Status::Deleted => 'D',
            Status::Modified => 'M',
            Status::Retyped => 'T',
            Status::Renamed => 'R',
            Status::Copied => 'C',
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub old_path: Rc<Vec<u8>>,
    pub path: Rc<Vec<u8>>,
    pub old: Option<File>,
    pub new: Option<File>,
    pub status: Status,
    /// Сходство переименованного файла, от 0 до 60000.
    pub score: u32,
}

/// Два дерева, которые сравниваются одновременно.
struct Frame {
    folder: Vec<u8>,
    old: Vec<TreeEntry>,
    new: Vec<TreeEntry>,
    old_at: usize,
    new_at: usize,
    /// Размер обоих деревьев до разбора.
    size: usize,
}

/// Порядок записей дерева: папка сравнивается так, будто её имя кончается на `/`.
fn compare_names(left: &TreeEntry, right: &TreeEntry) -> Ordering {
    let common = left.name.len().min(right.name.len());
    let order = left.name[..common].cmp(&right.name[..common]);
    if order != Ordering::Equal {
        return order;
    }
    let next = |entry: &TreeEntry| match entry.name.get(common) {
        Some(byte) => *byte,
        None => {
            if entry.is_tree() {
                b'/'
            } else {
                0
            }
        }
    };
    next(left).cmp(&next(right))
}

/// Записи дерева. `held` — сколько байт деревьев уже в памяти вместе с этим.
fn load(repo: &mut Repo, oid: Option<&Oid>, held: &mut usize) -> Result<Vec<TreeEntry>, String> {
    let oid = match oid {
        Some(oid) => oid,
        None => return Ok(Vec::new()),
    };
    let object = match repo.odb.read(oid) {
        Ok(object) if object.kind == Kind::Tree => object,
        Ok(_) | Err(ReadError::Missing | ReadError::Corrupt | ReadError::TooLarge) => {
            return Err(format!("fatal: unable to read tree ({})", oid.to_hex()));
        }
    };
    *held += object.data.len();
    if *held > MAX_TREES {
        return Err(format!("fatal: дерево {} слишком велико", oid.to_hex()));
    }
    match parse_tree(&object.data) {
        Some(entries) => Ok(entries),
        None => Err("fatal: malformed mode in tree entry".to_string()),
    }
}

/// Что и как искать в деревьях.
pub struct Search<'a> {
    pub spec: &'a Pathspec,
    /// Нужны только условиям `:(attr:…)`.
    pub attrs: Option<&'a mut Attrs>,
    /// Остановиться на первом отличии.
    pub quick: bool,
    pub meter: Meter,
}

impl<'a> Search<'a> {
    fn wants(&mut self, repo: &mut Repo, path: &[u8], entry: &TreeEntry) -> bool {
        if self.spec.is_empty() {
            return true;
        }
        if entry.is_tree() {
            let mut folder = path.to_vec();
            folder.push(b'/');
            return self.spec.may_enter(&folder);
        }
        let attrs = &mut self.attrs;
        self.spec.matches(
            path,
            entry.is_submodule(),
            &mut self.meter,
            |item: &Item| match attrs {
                Some(attrs) => attrs.satisfies(repo, item, path),
                None => false,
            },
        )
    }

    /// Отличия деревьев в порядке git. Дерева может не быть: оно пустое.
    pub fn run(
        &mut self,
        repo: &mut Repo,
        old: Option<&Oid>,
        new: Option<&Oid>,
    ) -> Result<Vec<Change>, String> {
        let mut out: Vec<Change> = Vec::new();
        if old == new {
            return Ok(out);
        }
        let mut held = 0;
        let mut stack = vec![Frame {
            folder: Vec::new(),
            old: load(repo, old, &mut held)?,
            new: load(repo, new, &mut held)?,
            old_at: 0,
            new_at: 0,
            size: held,
        }];
        let mut path_bytes = 0;
        let mut visited = 0u64;
        while let Some(frame) = stack.last_mut() {
            let order = match (frame.old.get(frame.old_at), frame.new.get(frame.new_at)) {
                (None, None) => {
                    held -= frame.size;
                    stack.pop();
                    continue;
                }
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (Some(old), Some(new)) => compare_names(old, new),
            };
            let mut old_entry = None;
            let mut new_entry = None;
            if order != Ordering::Greater {
                old_entry = frame.old.get(frame.old_at).cloned();
                frame.old_at += 1;
            }
            if order != Ordering::Less {
                new_entry = frame.new.get(frame.new_at).cloned();
                frame.new_at += 1;
            }
            visited += 1;
            if self.meter.spend(1) {
                return Err(LATE.to_string());
            }
            let entry = match (&old_entry, &new_entry) {
                (Some(old), Some(new)) => {
                    if old.oid == new.oid && old.mode == new.mode {
                        continue;
                    }
                    new
                }
                (Some(old), None) => old,
                (None, Some(new)) => new,
                (None, None) => continue,
            };
            let mut path = Vec::with_capacity(frame.folder.len() + entry.name.len() + 1);
            path.extend_from_slice(&frame.folder);
            path.extend_from_slice(&entry.name);
            if !self.wants(repo, &path, entry) {
                continue;
            }
            path_bytes += path.len();
            if visited > MAX_VISITED || path_bytes > MAX_PATH_BYTES || out.len() >= MAX_CHANGES {
                return Err("fatal: слишком много отличий между деревьями".to_string());
            }
            if entry.is_tree() {
                path.push(b'/');
                let before = held;
                let old = old_entry.as_ref().map(|entry: &TreeEntry| &entry.oid);
                let new = new_entry.as_ref().map(|entry: &TreeEntry| &entry.oid);
                stack.push(Frame {
                    folder: path,
                    old: load(repo, old, &mut held)?,
                    new: load(repo, new, &mut held)?,
                    old_at: 0,
                    new_at: 0,
                    size: held - before,
                });
                continue;
            }
            out.push(change(path, old_entry, new_entry));
            if self.quick {
                return Ok(out);
            }
        }
        Ok(out)
    }
}

fn change(path: Vec<u8>, old: Option<TreeEntry>, new: Option<TreeEntry>) -> Change {
    let file = |entry: TreeEntry| File {
        mode: entry.mode,
        oid: entry.oid,
    };
    let old = old.map(file);
    let new = new.map(file);
    let path = Rc::new(path);
    let mut change = Change {
        old_path: path.clone(),
        path,
        old,
        new,
        status: Status::Modified,
        score: 0,
    };
    change.status = plain_status(&change);
    change
}

/// Вид изменения без учёта переименований.
pub fn plain_status(change: &Change) -> Status {
    match (&change.old, &change.new) {
        (None, _) => Status::Added,
        (_, None) => Status::Deleted,
        (Some(old), Some(new)) => {
            if old.mode & 0o170000 != new.mode & 0o170000 {
                Status::Retyped
            } else {
                Status::Modified
            }
        }
    }
}
