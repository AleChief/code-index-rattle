//! Копирование файлов и выравнивание времени изменения.

use crate::changed::Source;
use crate::paths;
use crate::report::Report;
use crate::source::Listed;
use crate::stop;
use crate::tree::{Tree, TreeFile};
use ci_git::repo::Repo;
use std::collections::BTreeSet;
use std::fs::{File, Metadata, Permissions};
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt};

const INDEX_CONFIG: &str = ".code-index/config.json";

/// Разложенное рабочее дерево.
pub struct Laid {
    pub tree: Tree,
    /// Для каждого файла: действует ли в нём `$Id$`. Тогда неправленый файл исходника может
    /// отличаться от файла копии и при той же длине: после коммита в нём прежнее имя объекта.
    pub has_ident: Vec<bool>,
}

/// Сколько раз перечитывать файл, который правят во время копирования.
const ATTEMPTS: usize = 5;

/// Чем закончилось копирование файла.
enum Copied {
    Whole,
    /// Файл правят не переставая: что именно скопировано, неизвестно, и время у копии своё.
    Moving,
    /// Файла в исходнике уже нет.
    Gone,
}

/// Ставит файлу `to` время изменения файла, описанного в `from`, в том числе если `to`
/// закрыт от записи.
fn set_time(from: &Metadata, to: &str) -> Result<(), String> {
    match try_set_time(from, to) {
        Ok(()) => Ok(()),
        Err(error) => Err(format!("не удалось установить время {to}: {error}")),
    }
}

fn try_set_time(from: &Metadata, to: &str) -> io::Result<()> {
    let modified = from.modified()?;
    let mode = std::fs::metadata(to)?.permissions().mode();
    let is_readonly = mode & 0o222 == 0;
    if is_readonly {
        std::fs::set_permissions(to, Permissions::from_mode(mode | 0o200))?;
    }
    let result = match File::options().write(true).open(to) {
        Ok(file) => file.set_modified(modified),
        Err(error) => Err(error),
    };
    if is_readonly {
        std::fs::set_permissions(to, Permissions::from_mode(mode))?;
    }
    result
}

/// Остался ли файл тем же, каким был.
fn is_same(before: &Metadata, after: &Metadata) -> bool {
    before.ino() == after.ino()
        && before.len() == after.len()
        && (before.mtime(), before.mtime_nsec()) == (after.mtime(), after.mtime_nsec())
        && (before.ctime(), before.ctime_nsec()) == (after.ctime(), after.ctime_nsec())
}

/// Копирует содержимое, права и время. Время у копии — от того же состояния файла, что и
/// содержимое: по размеру и времени демон копии решает, верить ли индексу.
fn copy_file(from: &str, to: &str) -> Result<Copied, String> {
    if let Err(error) = std::fs::create_dir_all(paths::parent(to)) {
        return Err(format!("{}: {error}", paths::parent(to)));
    }
    let failed = |error: io::Error| {
        if is_gone(from) {
            let _ = std::fs::remove_file(to);
            return Ok(Copied::Gone);
        }
        Err(format!("не удалось скопировать {from}: {error}"))
    };
    let mut before = match std::fs::metadata(from) {
        Ok(meta) => meta,
        Err(error) => return failed(error),
    };
    for attempt in 0..ATTEMPTS {
        // Копия закрытого от записи файла второй раз не откроется.
        if attempt > 0 {
            if let Err(error) = std::fs::remove_file(to) {
                return Err(format!("{to}: {error}"));
            }
        }
        if let Err(error) = std::fs::copy(from, to) {
            return failed(error);
        }
        let after = match std::fs::metadata(from) {
            Ok(meta) => meta,
            Err(error) => return failed(error),
        };
        if is_same(&before, &after) {
            set_time(&before, to)?;
            return Ok(Copied::Whole);
        }
        before = after;
    }
    Ok(Copied::Moving)
}

fn is_gone(path: &str) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(_) => false,
        Err(error) => error.kind() == io::ErrorKind::NotFound,
    }
}

/// Копирует обычные файлы, известные git, такими, какие они на диске. Возвращает те, которым
/// в индексе копии не место: пока их копировали, их правили.
pub fn copy_tracked(
    root: &str,
    dest: &str,
    files: &[Listed],
    report: &mut Report,
) -> Result<BTreeSet<String>, String> {
    let mut moving = BTreeSet::new();
    for file in files {
        stop::check()?;
        let from = match std::str::from_utf8(&file.path) {
            Ok(path) => paths::join(root, path),
            Err(_) => {
                report.files_skipped += 1;
                continue;
            }
        };
        let is_file = match std::fs::symlink_metadata(from.as_str()) {
            Ok(meta) => meta.is_file(),
            Err(_) => false,
        };
        if !is_file {
            report.files_skipped += 1;
            continue;
        }
        let path = String::from_utf8_lossy(&file.path).to_string();
        let to = paths::join(dest, path.as_str());
        match copy_file(from.as_str(), to.as_str())? {
            Copied::Whole => report.files_copied += 1,
            Copied::Moving => {
                report.files_copied += 1;
                moving.insert(path);
            }
            Copied::Gone => report.files_skipped += 1,
        }
    }
    Ok(moving)
}

pub fn copy_index_config(root: &str, dest: &str) -> Result<bool, String> {
    let from = paths::join(root, INDEX_CONFIG);
    let is_file = match std::fs::metadata(from.as_str()) {
        Ok(meta) => meta.is_file(),
        Err(_) => false,
    };
    if !is_file {
        return Ok(false);
    }
    match copy_file(from.as_str(), paths::join(dest, INDEX_CONFIG).as_str())? {
        Copied::Gone => Ok(false),
        _ => Ok(true),
    }
}

fn is_regular(meta: &Metadata) -> bool {
    meta.file_type().is_file()
}

/// Сколько файлов рабочего дерева легло на диск.
pub fn count(dest: &str, files: &[TreeFile], report: &mut Report) {
    for file in files {
        let path = paths::join(dest, file.path.as_str());
        match std::fs::symlink_metadata(path.as_str()) {
            Ok(meta) if is_regular(&meta) => report.files_copied += 1,
            _ => report.files_skipped += 1,
        }
    }
}

/// Возвращает файлы копии, которые в исходнике правлены относительно коммита. В индексе
/// записано содержимое исходника, поэтому из индекса копии они убираются: время изменения
/// здесь не защита, оно сравнивается с точностью до секунды.
pub fn align(
    repo: &mut Repo,
    source: &mut Source<'_>,
    root: &str,
    dest: &str,
    laid: &Laid,
    report: &mut Report,
) -> Result<BTreeSet<String>, String> {
    let mut stale = BTreeSet::new();
    for at in 0..laid.tree.files.len() {
        stop::check()?;
        let file = &laid.tree.files[at];
        let from = paths::join(root, file.path.as_str());
        // Время берётся до сверки: правка, которая придёт после неё, его уже не изменит.
        let from_meta = std::fs::symlink_metadata(from.as_str());
        if source.is_changed(repo, file) {
            report.not_aligned_modified += 1;
            stale.insert(file.path.clone());
            continue;
        }
        let to = paths::join(dest, file.path.as_str());
        let to_meta = std::fs::symlink_metadata(to.as_str());
        match (from_meta, to_meta) {
            (Ok(from_meta), Ok(to_meta)) if is_regular(&from_meta) && is_regular(&to_meta) => {
                let is_other = from_meta.len() != to_meta.len()
                    || (laid.has_ident[at] && !has_same_bytes(from.as_str(), to.as_str()));
                if is_other {
                    report.not_aligned_size += 1;
                } else {
                    set_time(&from_meta, to.as_str())?;
                    report.mtime_aligned += 1;
                }
            }
            _ => report.not_aligned_missing += 1,
        }
    }
    if let Some(trouble) = repo.trouble.take() {
        return Err(trouble);
    }
    Ok(stale)
}

fn has_same_bytes(left: &str, right: &str) -> bool {
    match (std::fs::read(left), std::fs::read(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}
