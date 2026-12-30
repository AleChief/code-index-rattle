//! Файлы нового рабочего дерева: что сделал бы `git worktree add`, раскладывая коммит.
//!
//! Внешний фильтр (`filter=…`) здесь не запустить. Его результат уже лежит в исходнике,
//! если файл там тот же и без правок, а для LFS — ещё и в хранилище. Если взять негде,
//! `plan` отказывает до того, как что-нибудь создано.

use crate::changed::Source;
use crate::convert::{self, Action, Conversion, Eol};
use crate::encode;
use crate::lfs;
use crate::paths;
use crate::sparse::Sparse;
use crate::stop;
use crate::tree::{Tree, TreeFile};
use ci_git::attr::Attrs;
use ci_git::object::{MODE_LINK, MODE_SUBMODULE};
use ci_git::odb::Kind;
use ci_git::repo::Repo;
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, symlink};

const MODE_PROGRAM: u32 = 0o100755;

/// Откуда берётся содержимое файла.
#[derive(Debug, Clone, PartialEq)]
enum Origin {
    /// Объект git с заменой концов строк, `$Id$` и кодировки.
    Object(Conversion),
    /// Готовый результат фильтра.
    File(String),
    Link,
    Submodule,
    /// Вне выборочного рабочего дерева: на диск не кладётся.
    Skipped,
}

pub struct Plan {
    /// По одному на файл дерева, в том же порядке.
    origins: Vec<Origin>,
}

impl Plan {
    /// Для каждого файла: раскрывается ли в нём `$Id$`.
    pub fn idents(&self) -> Vec<bool> {
        let mut out = Vec::with_capacity(self.origins.len());
        for origin in &self.origins {
            out.push(match origin {
                Origin::Object(conversion) => conversion.ident,
                _ => false,
            });
        }
        out
    }
}

struct Planner<'a> {
    attrs: Attrs,
    eol: Eol,
    sparse: Option<Sparse>,
    root: &'a str,
}

/// Решает, как получить каждый файл дерева. Ничего не создаёт.
///
/// # Ошибки
///
/// Объекта нет, фильтр нужно было бы запустить или кодировка неизвестна.
pub fn plan(
    repo: &mut Repo,
    source: &mut Source<'_>,
    root: &str,
    tree: &Tree,
    is_raw: bool,
) -> Result<Plan, String> {
    let mut planner = Planner {
        attrs: Attrs::of_tree(repo, &tree.root.oid)?,
        eol: Eol::of(&repo.config, is_raw),
        sparse: crate::sparse::of(repo),
        root,
    };
    let mut origins = Vec::with_capacity(tree.files.len());
    for file in &tree.files {
        stop::check()?;
        origins.push(planner.origin(repo, source, file)?);
    }
    // Правил атрибутов сверх предела: решения выше приняты не по всем.
    if let Some(trouble) = repo.trouble.take() {
        return Err(trouble);
    }
    Ok(Plan { origins })
}

impl Planner<'_> {
    fn origin(
        &mut self,
        repo: &mut Repo,
        source: &mut Source<'_>,
        file: &TreeFile,
    ) -> Result<Origin, String> {
        if let Some(sparse) = &mut self.sparse {
            if !sparse.includes(file.path.as_bytes()) {
                return Ok(Origin::Skipped);
            }
        }
        if file.mode == MODE_SUBMODULE {
            return Ok(Origin::Submodule);
        }
        if !repo.odb.exists(&file.oid) {
            return Err(format!(
                "error: unable to read sha1 file of {} ({}): объекта нет в репозитории, а \
                 скачать его порт не может",
                file.path,
                file.oid.to_hex()
            ));
        }
        if file.mode == MODE_LINK {
            return Ok(Origin::Link);
        }
        let values = self.attrs.values(repo, file.path.as_bytes());
        let mut conversion = convert::conversion(&values, self.eol)?;
        if let Some(name) = &conversion.encoding {
            if !encode::is_known(name) {
                return Err(format!(
                    "{}: порт не умеет записывать файлы в кодировке '{name}'",
                    file.path
                ));
            }
        }
        if let Some(name) = conversion.filter.take() {
            for key in ["process", "smudge", "clean"] {
                let key = format!("filter.{name}.{key}");
                conversion.is_whole |= repo.config.get(key.as_str()).is_some();
            }
            if let Some(origin) = self.filtered(repo, source, file, name.as_str())? {
                return Ok(origin);
            }
        }
        Ok(Origin::Object(conversion))
    }

    /// `None` — фильтр файл не меняет.
    fn filtered(
        &self,
        repo: &mut Repo,
        source: &mut Source<'_>,
        file: &TreeFile,
        name: &str,
    ) -> Result<Option<Origin>, String> {
        let mut command = String::new();
        for key in ["process", "smudge"] {
            if command.is_empty() {
                command = match repo.config.get(format!("filter.{name}.{key}").as_str()) {
                    Some(command) => command.to_string(),
                    None => String::new(),
                };
            }
        }
        if command.is_empty() {
            if repo.config.flag(format!("filter.{name}.required").as_str()) == Some(true) {
                return Err(format!("fatal: {}: smudge filter {name} failed", file.path));
            }
            return Ok(None);
        }
        let is_lfs = command.starts_with("git-lfs ") || command.starts_with("git lfs ");
        if is_lfs {
            let blob = match repo.odb.read(&file.oid) {
                Ok(object) if object.kind == Kind::Blob => object.data,
                _ => return Ok(None),
            };
            let pointer = match lfs::pointer(&blob) {
                Some(pointer) if !lfs::is_skipped(command.as_str()) => pointer,
                // Не указатель git-lfs отдаёт как есть.
                _ => return Ok(None),
            };
            if let Some(path) = lfs::stored(repo, &pointer) {
                return Ok(Some(Origin::File(path)));
            }
        }
        if source.is_clean(file) {
            return Ok(Some(Origin::File(paths::join(
                self.root,
                file.path.as_str(),
            ))));
        }
        let reason = if is_lfs {
            "содержимое LFS не скачано: выполните `git lfs pull` в исходнике"
        } else {
            "порт не запускает программ, а в исходнике файл правлен или только что сохранён"
        };
        Err(format!(
            "{}: фильтр {name} не применить: {reason}. Копия без --worktree фильтров не \
             требует",
            file.path
        ))
    }
}

/// Что лежит на диске после раскладки.
pub struct Written {
    /// `None` — файл вне выборочного рабочего дерева.
    pub meta: Vec<Option<Metadata>>,
}

/// Раскладывает файлы по пустой папке `dest`.
pub fn write(repo: &mut Repo, tree: &Tree, plan: &Plan, dest: &str) -> Result<Written, String> {
    let has_links = repo.config.flag("core.symlinks") != Some(false);
    let mut meta = Vec::with_capacity(tree.files.len());
    let mut folder = String::new();
    for at in 0..tree.files.len() {
        stop::check()?;
        let file = &tree.files[at];
        let origin = &plan.origins[at];
        if *origin == Origin::Skipped {
            meta.push(None);
            continue;
        }
        let parent = match file.path.rfind('/') {
            Some(end) => &file.path[..end],
            None => "",
        };
        if folder != parent {
            make_folders(dest, parent)?;
            folder = parent.to_string();
        }
        let path = paths::join(dest, file.path.as_str());
        write_one(repo, file, origin, path.as_str(), has_links)?;
        match std::fs::symlink_metadata(path.as_str()) {
            Ok(found) => meta.push(Some(found)),
            Err(error) => return Err(format!("error: unable to stat '{}': {error}", file.path)),
        }
    }
    Ok(Written { meta })
}

/// Создаёт папки по одной: ни одна не должна оказаться символической ссылкой.
fn make_folders(dest: &str, folder: &str) -> Result<(), String> {
    let mut full = dest.to_string();
    for part in folder.split('/') {
        if part.is_empty() {
            continue;
        }
        full = paths::join(full.as_str(), part);
        match std::fs::create_dir(full.as_str()) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                let is_folder = match std::fs::symlink_metadata(full.as_str()) {
                    Ok(meta) => meta.is_dir(),
                    Err(_) => false,
                };
                if !is_folder {
                    return Err(format!("error: '{full}' — не папка"));
                }
            }
            Err(error) => {
                return Err(format!(
                    "fatal: cannot create directory at '{full}': {error}"
                ));
            }
        }
    }
    Ok(())
}

fn write_one(
    repo: &mut Repo,
    file: &TreeFile,
    origin: &Origin,
    path: &str,
    has_links: bool,
) -> Result<(), String> {
    let failed = |error: io::Error| format!("error: unable to write file {}: {error}", file.path);
    if *origin == Origin::Submodule {
        // Содержимое подмодуля git при этом тоже не раскладывает.
        return std::fs::create_dir(path).map_err(failed);
    }
    if let Origin::File(from) = origin {
        return copy_content(from.as_str(), path, file.mode).map_err(failed);
    }
    let object = match repo.odb.read(&file.oid) {
        Ok(object) if object.kind == Kind::Blob => object,
        _ => {
            return Err(format!(
                "error: unable to read sha1 file of {} ({})",
                file.path,
                file.oid.to_hex()
            ));
        }
    };
    if *origin == Origin::Link && has_links {
        let target = match std::str::from_utf8(&object.data) {
            Ok(target) => target,
            Err(_) => return Err(format!("error: {}: цель ссылки не в UTF-8", file.path)),
        };
        return match symlink(target, path) {
            Ok(()) => Ok(()),
            Err(error) => Err(format!(
                "error: unable to create symlink {}: {error}",
                file.path
            )),
        };
    }
    let conversion = match origin {
        Origin::Object(conversion) => conversion.clone(),
        _ => Conversion {
            action: Action::Binary,
            ..Conversion::default()
        },
    };
    let mut output = create(path, file.mode).map_err(failed)?;
    match conversion.to_file(&object.data, &file.oid) {
        Some(changed) => output.write_all(&changed).map_err(failed),
        None => output.write_all(&object.data).map_err(failed),
    }
}

fn copy_content(from: &str, to: &str, mode: u32) -> io::Result<()> {
    let mut input = File::open(from)?;
    let mut output = create(to, mode)?;
    let mut part = vec![0u8; 256 * 1024];
    loop {
        let size = input.read(&mut part)?;
        if size == 0 {
            return Ok(());
        }
        output.write_all(&part[..size])?;
    }
}

fn create(path: &str, mode: u32) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(if mode == MODE_PROGRAM { 0o777 } else { 0o666 })
        .open(path)
}
