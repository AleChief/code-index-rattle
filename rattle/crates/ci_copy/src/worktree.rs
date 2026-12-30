//! Отдельное рабочее дерево: то же, что `git worktree add -b ВЕТКА ПАПКА КОММИТ` и
//! `git worktree remove --force`. Хуки репозитория не исполняются.

use crate::checkout::{self, Plan};
use crate::gitfiles::{self, Shared, add_to_log, branch_ref, make_folder};
use crate::paths;
use crate::staging;
use crate::tree::Tree;
use ci_git::config::{parse, read_small};
use ci_git::odb::list_names;
use ci_git::oid::Oid;
use ci_git::repo::Repo;
use std::fs::File;
use std::io::{self, Write};

pub struct New<'a> {
    pub dest: &'a str,
    pub branch: &'a str,
    pub commit: Oid,
    pub who: &'a str,
}

/// Рабочее дерево не создано.
pub struct Failed {
    pub message: String,
    /// Файлы копии уже убраны.
    pub is_cleaned: bool,
}

fn early(message: String) -> Failed {
    Failed {
        message,
        is_cleaned: false,
    }
}

/// Создаёт рабочее дерево на уже созданной ветке. Возвращает папку записи о нём. При ошибке
/// убирает всё, что успел.
pub fn add(repo: &mut Repo, new: &New<'_>, tree: &Tree, plan: &Plan) -> Result<String, Failed> {
    if let Some(folder) = find(repo, new.dest) {
        let is_locked = std::fs::symlink_metadata(format!("{folder}/locked")).is_ok();
        return Err(early(if is_locked {
            format!(
                "fatal: '{}' is a missing but locked worktree;\nuse 'add -f -f' to override, or \
                 'unlock' and 'prune' or 'remove' to clear",
                new.dest
            )
        } else {
            format!(
                "fatal: '{}' is a missing but already registered worktree;\nuse 'add -f' to \
                 override, or 'prune' or 'remove' to clear",
                new.dest
            )
        }));
    }
    let has_dest = std::fs::metadata(new.dest).is_ok();
    // Ссылка в никуда: папки по ней нет, а уборка после отказа стёрла бы саму ссылку.
    if !has_dest && std::fs::symlink_metadata(new.dest).is_ok() {
        return Err(early(format!("fatal: '{}' already exists", new.dest)));
    }
    let shared = Shared::of(&repo.config);
    let folder = reserve(repo, new.dest, shared).map_err(early)?;
    let mut is_ours = false;
    match fill(repo, new, tree, plan, folder.as_str(), shared, &mut is_ours) {
        Ok(()) => Ok(folder),
        Err(error) => {
            let _ = remove_record(repo, folder.as_str());
            // Папка, которая была до нас, остаётся, но снова пустой. Чужая остаётся как есть: её
            // мог занять такой же запуск, начатый одновременно с этим.
            let _ = if !is_ours {
                // Папку, созданную перед самой ошибкой, убрать можно: занятую система не отдаст.
                if has_dest {
                    Ok(())
                } else {
                    std::fs::remove_dir(new.dest)
                }
            } else if has_dest {
                paths::empty(new.dest)
            } else {
                std::fs::remove_dir_all(new.dest)
            };
            Err(Failed {
                message: error,
                is_cleaned: true,
            })
        }
    }
}

/// Занимает незанятое имя в `.git/worktrees`.
fn reserve(repo: &Repo, dest: &str, shared: Shared) -> Result<String, String> {
    let all = format!("{}/worktrees", repo.common_dir);
    make_folder(all.as_str(), shared)?;
    let name = admin_name(paths::file_name(dest));
    let mut number = 0;
    loop {
        let path = if number == 0 {
            format!("{all}/{name}")
        } else {
            format!("{all}/{name}{number}")
        };
        match std::fs::create_dir(path.as_str()) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => number += 1,
            Err(error) => {
                return Err(format!(
                    "fatal: could not create directory of '{path}': {error}"
                ));
            }
        }
    }
}

/// Имя папки копии, исправленное до допустимого имени ссылки.
pub fn admin_name(name: &str) -> String {
    let mut out: Vec<char> = Vec::new();
    for letter in name.chars() {
        let last = out.last().copied();
        let is_bad = letter as u32 <= 32
            || letter as u32 == 127
            || matches!(letter, '~' | '^' | ':' | '?' | '[' | '\\' | '*');
        if letter == '.' && last == Some('.') {
            continue;
        }
        if is_bad || (letter == '{' && last == Some('@')) {
            out.push('-');
        } else {
            out.push(letter);
        }
    }
    if out.first() == Some(&'.') {
        out[0] = '-';
    }
    let mut out: String = out.into_iter().collect();
    while let Some(short) = out.strip_suffix(".lock") {
        out = short.to_string();
    }
    if out == "@" || out.is_empty() {
        return "-".to_string();
    }
    out
}

fn fill(
    repo: &mut Repo,
    new: &New<'_>,
    tree: &Tree,
    plan: &Plan,
    folder: &str,
    shared: Shared,
    is_ours: &mut bool,
) -> Result<(), String> {
    let write = |name: &str, text: &str| {
        gitfiles::write(format!("{folder}/{name}").as_str(), text.as_bytes(), shared)
    };
    // Пока дерево не готово, `git worktree prune` его не тронет.
    write("locked", "initializing\n")?;
    make_folder(new.dest, shared)?;
    let dest = paths::real(new.dest)?;
    write_private(folder, "gitdir", format!("{dest}/.git\n").as_str())?;
    let real = paths::real(folder)?;
    let link = format!("{dest}/.git");
    // Чей файл `.git`, того и папка.
    let created = File::options()
        .write(true)
        .create_new(true)
        .open(link.as_str());
    let written = match created {
        Ok(mut file) => {
            *is_ours = true;
            file.write_all(format!("gitdir: {real}\n").as_bytes())
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            return Err(format!("fatal: '{}' already exists", new.dest));
        }
        Err(error) => Err(error),
    };
    if let Err(error) = written {
        return Err(format!("fatal: could not write to '{link}': {error}"));
    }
    write_private(folder, "commondir", "../..\n")?;
    copy_settings(repo, folder, shared)?;
    let hex = new.commit.to_hex();
    write(
        "HEAD",
        format!("ref: {}\n", branch_ref(new.branch)).as_str(),
    )?;
    let log = format!("{folder}/logs/HEAD");
    let zero = Oid::zero().to_hex();
    add_to_log(
        &repo.config,
        log.as_str(),
        format!("{zero} {hex} {}\n", new.who).as_str(),
    )?;
    let written = checkout::write(repo, tree, plan, dest.as_str())?;
    gitfiles::write(
        format!("{folder}/index").as_str(),
        &staging::encode(tree, &written),
        shared,
    )?;
    write("ORIG_HEAD", format!("{hex}\n").as_str())?;
    // У ORIG_HEAD журнал бывает, только если просят вести все.
    let is_every = match repo.config.get("core.logallrefupdates") {
        Some(value) => value.eq_ignore_ascii_case("always"),
        None => false,
    };
    if is_every {
        add_to_log(
            &repo.config,
            format!("{folder}/logs/ORIG_HEAD").as_str(),
            format!("{zero} {hex} {}\treset: updating ORIG_HEAD\n", new.who).as_str(),
        )?;
    }
    add_to_log(
        &repo.config,
        log.as_str(),
        format!("{hex} {hex} {}\treset: moving to HEAD\n", new.who).as_str(),
    )?;
    match std::fs::remove_file(format!("{folder}/locked")) {
        Ok(()) => Ok(()),
        Err(error) => Err(format!("fatal: {folder}/locked: {error}")),
    }
}

/// Этим двум файлам git общих прав не даёт.
fn write_private(folder: &str, name: &str, text: &str) -> Result<(), String> {
    gitfiles::write(
        format!("{folder}/{name}").as_str(),
        text.as_bytes(),
        Shared::No,
    )
}

/// Настройки рабочего дерева исходника: `config.worktree` и правила выборочного дерева.
fn copy_settings(repo: &Repo, folder: &str, shared: Shared) -> Result<(), String> {
    if repo.config.flag("extensions.worktreeconfig") == Some(true) {
        let path = format!("{}/config.worktree", repo.git_dir);
        if let Some(raw) = read_small(path.as_str()) {
            for (name, value) in parse(&raw).unwrap_or_default() {
                let is_bare = name == "core.bare"
                    && match &value {
                        Some(value) => ci_git::config::parse_bool(value.as_str()) != Some(false),
                        None => true,
                    };
                // Git вычёркивает эти два ключа: у копии своё рабочее дерево.
                if is_bare || name == "core.worktree" {
                    return Err(format!(
                        "fatal: {path} задаёт {name}: перенести такие настройки порт не умеет"
                    ));
                }
            }
            gitfiles::write(format!("{folder}/config.worktree").as_str(), &raw, shared)?;
        }
    }
    if repo.config.flag("core.sparsecheckout") == Some(true) {
        if let Some(raw) = read_small(crate::sparse::file(repo).as_str()) {
            make_folder(format!("{folder}/info").as_str(), shared)?;
            gitfiles::write(
                format!("{folder}/info/sparse-checkout").as_str(),
                &raw,
                shared,
            )?;
        }
    }
    Ok(())
}

/// Запись о рабочем дереве `dest` в `.git/worktrees`.
fn find(repo: &Repo, dest: &str) -> Option<String> {
    let all = format!("{}/worktrees", repo.common_dir);
    let wanted = format!("{}/.git", paths::normalized(dest).ok()?);
    for name in list_names(all.as_str()) {
        let folder = format!("{all}/{name}");
        if let Some(raw) = read_small(format!("{folder}/gitdir").as_str()) {
            let mut path = String::from_utf8_lossy(&raw).trim_end().to_string();
            // Новый git пишет и относительный путь: он считается от папки записи.
            if !path.starts_with('/') {
                path = paths::normalized(format!("{folder}/{path}").as_str()).ok()?;
            }
            if path == wanted {
                return Some(folder);
            }
        }
    }
    None
}

/// Убирает запись о рабочем дереве, созданную этим запуском. Чужие записи, даже устаревшие,
/// не трогаются: их папка может вернуться вместе со съёмным диском.
pub fn remove_record(repo: &Repo, folder: &str) -> Result<(), String> {
    if let Err(error) = std::fs::remove_dir_all(folder) {
        return Err(format!("error: failed to delete '{folder}': {error}"));
    }
    let _ = std::fs::remove_dir(format!("{}/worktrees", repo.common_dir));
    Ok(())
}

/// Можно ли удалить ветку: достижим ли её коммит из HEAD.
pub fn is_merged(repo: &mut Repo, commit: &Oid) -> bool {
    let head = match repo.refs.resolve("HEAD") {
        Some((_, head)) => head,
        None => return false,
    };
    let mut seen = std::collections::BTreeSet::new();
    let mut stack = vec![head];
    while let Some(oid) = stack.pop() {
        if oid == *commit {
            return true;
        }
        if !seen.insert(oid) {
            continue;
        }
        if let Some(commit) = repo.commit(&oid) {
            for parent in &commit.parents {
                stack.push(*parent);
            }
        }
    }
    false
}
