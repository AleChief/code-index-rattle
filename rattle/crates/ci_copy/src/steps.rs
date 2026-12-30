//! Шаги копирования и откат. Порядок шагов, тексты и коды — как у оригинала.

use crate::changed::Source;
use crate::checkout::{self, Plan};
use crate::cli::Cli;
use crate::configs::{self, Settings};
use crate::database;
use crate::files::{self, Laid};
use crate::gitfiles::{self, branch_ref};
use crate::ident;
use crate::paths;
use crate::report::{ExitKind, Report, Rollback};
use crate::source::{self, Listed};
use crate::stop;
use crate::tree::{self, Tree};
use crate::worktree::{self, New};
use ci_git::oid::Oid;
use ci_git::refs::is_valid_name;
use ci_git::repo::Repo;
use ci_git::revparse::{Want, resolve, tree_of, verify};
use ci_git::staged::Entries;
use std::collections::BTreeSet;
use std::fs::File;
use std::path::Path;
use std::time::Instant;

pub struct Failure {
    pub kind: ExitKind,
    pub stage: &'static str,
    pub message: String,
}

/// Проверенный исходник.
struct Checked {
    repo: Repo,
    root: String,
    has_dest: bool,
    has_home: bool,
    /// Коммит рабочего дерева, как его напечатал бы `git rev-parse --verify`.
    commit: Option<String>,
}

/// Что программа уже создала.
struct Done {
    has_dest: bool,
    has_home: bool,
    has_branch: bool,
    commit: Option<Oid>,
    /// Папка записи в `.git/worktrees`.
    record: Option<String>,
    /// Убирать в приёмнике нечего: неудачное создание рабочего дерева уже убрало его файлы или
    /// папку успел занять кто-то другой.
    is_cleaned: bool,
    /// Приёмник, занятый до конца работы: второй запуск в пустую папку поверх этого не пишет.
    held: Option<File>,
    /// До дома индекса дело дошло.
    is_home_ours: bool,
}

fn elapsed(from: Instant) -> u128 {
    from.elapsed().as_millis()
}

fn note(text: &str) {
    eprintln!("{text}");
}

fn check(cli: &Cli) -> Result<Checked, String> {
    let (mut repo, top) = match source::open(cli.source.as_str()) {
        Ok(opened) => opened,
        Err(error) => {
            return Err(format!(
                "исходник не является рабочим деревом Git: git rev-parse --show-toplevel: {}",
                error.trim()
            ));
        }
    };
    let root = paths::real(top.as_str())?;
    if root != paths::real(cli.source.as_str())? {
        return Err(format!(
            "исходник — подкаталог рабочего дерева, укажите корень {root}"
        ));
    }
    let dest = paths::normalized(cli.dest.as_str())?;
    if paths::is_inside(dest.as_str(), root.as_str())
        || paths::is_inside(root.as_str(), dest.as_str())
    {
        return Err("исходник и приёмник вложены друг в друга".to_string());
    }
    if let Some(home) = &cli.index_home {
        if paths::is_inside(paths::normalized(home.as_str())?.as_str(), dest.as_str()) {
            return Err("--index-home находится внутри приёмника".to_string());
        }
    }
    let has_dest = paths::ensure_empty(cli.dest.as_str())?;
    let has_home = match &cli.index_home {
        Some(home) => paths::ensure_empty(home.as_str())?,
        None => false,
    };
    let commit = match &cli.branch {
        Some(branch) if cli.worktree => Some(check_branch(
            &mut repo,
            branch.as_str(),
            cli.commit.as_deref(),
        )?),
        _ => None,
    };
    Ok(Checked {
        repo,
        root,
        has_dest,
        has_home,
        commit,
    })
}

fn check_branch(repo: &mut Repo, branch: &str, commit: Option<&str>) -> Result<String, String> {
    let name = branch_ref(branch);
    if branch.starts_with('-') || branch == "HEAD" || !is_valid_name(name.as_str()) {
        return Err(format!("недопустимое имя ветки: {branch}"));
    }
    if resolve(repo, name.as_str(), Want::Any).is_ok() {
        return Err(format!("ветка {branch} уже существует"));
    }
    let wanted = format!("{}^{{commit}}", commit.unwrap_or("HEAD"));
    match verify(repo, wanted.as_str()) {
        Some(found) => Ok(found),
        None => Err(format!(
            "git rev-parse --verify {wanted}: fatal: Needed a single revision"
        )),
    }
}

/// Код и шаг для отказа на проверках.
fn refusal(message: String) -> Failure {
    let kind = if message.contains("не является рабочим деревом Git")
        || message.contains("подкаталог рабочего дерева")
    {
        ExitKind::Checks
    } else if message.contains("существует и не пуст") {
        ExitKind::Occupied
    } else {
        ExitKind::Args
    };
    Failure {
        kind,
        stage: if kind == ExitKind::Args {
            "args"
        } else {
            "checks"
        },
        message,
    }
}

/// Коммит, его дерево и способ получить каждый файл.
struct Prepared {
    commit: Oid,
    tree: Tree,
    plan: Plan,
}

/// Всё, что нужно знать до первой записи на диск.
fn prepare(
    repo: &mut Repo,
    source: &mut Source<'_>,
    root: &str,
    commit: &str,
    is_raw: bool,
) -> Result<Prepared, String> {
    let commit = match Oid::from_hex(commit.as_bytes()) {
        Some(commit) => commit,
        None => return Err(format!("fatal: invalid reference: {commit}")),
    };
    let root_tree = match tree_of(repo, &commit) {
        Some(found) => found,
        None => return Err(format!("fatal: invalid reference: {}", commit.to_hex())),
    };
    let tree = tree::read(repo, &root_tree)?;
    let plan = checkout::plan(repo, source, root, &tree, is_raw)?;
    Ok(Prepared { commit, tree, plan })
}

/// Создаёт ветку и рабочее дерево на ней.
fn add_worktree(
    cli: &Cli,
    repo: &mut Repo,
    source: &mut Source<'_>,
    root: &str,
    commit: &str,
    is_raw: bool,
    done: &mut Done,
) -> Result<Laid, String> {
    let branch = cli.branch.as_deref().unwrap_or_default();
    let prepared = prepare(repo, source, root, commit, is_raw)?;
    let who = ident::committer(repo);
    let title = format!("Preparing worktree (new branch '{branch}')\n");
    if let Err(error) = gitfiles::create_branch(repo, branch, &prepared.commit, who.as_str()) {
        return Err(format!("{title}{error}"));
    }
    done.has_branch = true;
    done.commit = Some(prepared.commit);
    // Относительный путь — от текущего каталога, как и для остальных шагов.
    let dest = paths::normalized(cli.dest.as_str())?;
    let new = New {
        dest: dest.as_str(),
        branch,
        commit: prepared.commit,
        who: who.as_str(),
    };
    match worktree::add(repo, &new, &prepared.tree, &prepared.plan) {
        Ok(record) => {
            done.record = Some(record);
            Ok(Laid {
                has_ident: prepared.plan.idents(),
                tree: prepared.tree,
            })
        }
        Err(error) => {
            done.is_cleaned = error.is_cleaned;
            Err(format!("{title}{}", error.message))
        }
    }
}

/// Скопированное.
struct Copied {
    /// Есть только у рабочего дерева.
    laid: Option<Laid>,
    /// Файлы, которые правили, пока их копировали.
    moving: BTreeSet<String>,
}

/// Копирует файлы.
fn copy(
    cli: &Cli,
    checked: &mut Checked,
    entries: &Entries,
    source: &mut Source<'_>,
    done: &mut Done,
    report: &mut Report,
) -> Result<Copied, String> {
    let root = checked.root.as_str();
    let listed: Vec<Listed> = source::listed(&mut checked.repo, entries)
        .map_err(|error: String| format!("git ls-files -z: {error}"))?;
    let mut out = Copied {
        laid: None,
        moving: BTreeSet::new(),
    };
    if let Some(commit) = &checked.commit {
        report.eol_raw = source::eol_raw(&mut checked.repo, root, &listed);
        let added = add_worktree(
            cli,
            &mut checked.repo,
            source,
            root,
            commit.as_str(),
            report.eol_raw,
            done,
        );
        let added = match added {
            Ok(added) => added,
            Err(error) => return Err(format!("git worktree add: {error}")),
        };
        files::count(cli.dest.as_str(), &added.tree.files, report);
        out.laid = Some(added);
    } else {
        out.moving = files::copy_tracked(root, cli.dest.as_str(), &listed, report)?;
    }
    report.index_config_copied = files::copy_index_config(root, cli.dest.as_str())?;
    Ok(out)
}

pub fn execute(cli: &Cli, report: &mut Report) -> Result<(), Failure> {
    let step = Instant::now();
    note("Проверка исходника и приёмника");
    let checked = check(cli);
    report.timings.checks = elapsed(step);
    let mut checked = match checked {
        Ok(checked) => checked,
        Err(message) => return Err(refusal(message)),
    };
    report.branch = cli.branch.clone();
    report.commit = checked.commit.clone();
    let mut done = Done {
        has_dest: checked.has_dest,
        has_home: checked.has_home,
        has_branch: false,
        commit: None,
        record: None,
        is_cleaned: false,
        held: None,
        is_home_ours: false,
    };
    let result = build(cli, &mut checked, &mut done, report);
    if result.is_err() {
        report.rollback = Some(rollback(cli, &mut checked.repo, &done));
    }
    result
}

fn build(
    cli: &Cli,
    checked: &mut Checked,
    done: &mut Done,
    report: &mut Report,
) -> Result<(), Failure> {
    let fail = |kind: ExitKind, stage: &'static str, message: String| Failure {
        kind,
        stage,
        message,
    };
    let dest = cli.dest.as_str();
    let root = checked.root.clone();
    let root = root.as_str();

    let step = Instant::now();
    note("Копирование файлов");
    if !cli.worktree {
        // Папки не было, а теперь она есть — её занял другой запуск, и отказ не должен её стереть.
        let made = if done.has_dest {
            Ok(())
        } else {
            paths::make_new(dest)
        };
        let held = match made {
            Ok(()) => paths::hold_empty(dest),
            Err(error) => Err(error),
        };
        match held {
            Ok(held) => done.held = Some(held),
            Err(error) => {
                done.is_cleaned = true;
                return Err(fail(ExitKind::Copy, "copy", error));
            }
        }
    }
    let entries = match source::entries(&checked.repo) {
        Ok(entries) => entries,
        Err(error) => {
            let option = if cli.worktree { "--eol " } else { "" };
            let message = format!("git ls-files {option}-z: {error}");
            return Err(fail(ExitKind::Copy, "copy", message));
        }
    };
    let mut source = match Source::new(&mut checked.repo, root, &entries) {
        Ok(source) => source,
        Err(message) => return Err(fail(ExitKind::Copy, "copy", message)),
    };
    let copied = copy(cli, checked, &entries, &mut source, done, report);
    report.timings.copy = elapsed(step);
    let copied = match copied {
        Ok(copied) => copied,
        Err(message) => return Err(fail(ExitKind::Copy, "copy", message)),
    };

    let mut stale = copied.moving;
    if let Some(laid) = &copied.laid {
        let step = Instant::now();
        note("Выравнивание времени файлов");
        let repo = &mut checked.repo;
        let aligned = files::align(repo, &mut source, root, dest, laid, report);
        report.timings.align = elapsed(step);
        stale = match aligned {
            Ok(stale) => stale,
            Err(message) => return Err(fail(ExitKind::Database, "align", message)),
        };
    }

    let step = Instant::now();
    note("Перенос базы индекса");
    let transferred = match stop::check() {
        Ok(()) => database::transfer(root, report),
        Err(message) => Err(message),
    };
    report.timings.backup = elapsed(step);
    match transferred {
        Ok(Some(index)) => {
            let step = Instant::now();
            note("Очистка базы копии");
            let language = cli.language.as_deref();
            let cleaned = match stop::check() {
                Ok(()) => database::cleanup(&index, root, dest, language, &stale, report),
                Err(message) => Err(message),
            };
            report.timings.cleanup = elapsed(step);
            if let Err(message) = cleaned {
                return Err(fail(ExitKind::Database, "cleanup", message));
            }
        }
        Ok(None) => {}
        Err(message) => return Err(fail(ExitKind::Database, "backup", message)),
    }

    if let Some(home) = &cli.index_home {
        let step = Instant::now();
        note("Запись конфигурации");
        let settings = Settings {
            port: cli.port.unwrap_or_default(),
            alias: cli.alias.as_deref().unwrap_or_default(),
            language: cli.language.as_deref(),
        };
        done.is_home_ours = true;
        let written = configs::write(home.as_str(), dest, &settings);
        report.timings.configs = elapsed(step);
        if let Err(message) = written {
            return Err(fail(ExitKind::Copy, "configs", message));
        }
        report.configs_written = true;
    }
    if let Err(message) = stop::check() {
        return Err(fail(ExitKind::Copy, "copy", message));
    }
    report.ok = true;
    Ok(())
}

/// Убирает папку, а если она была до запуска — только её содержимое. `true` — удалось.
fn remove_folder(path: &str, had: bool, trouble: &str) -> bool {
    if !Path::new(path).exists() {
        return false;
    }
    let removed = if had {
        paths::empty(path)
    } else {
        std::fs::remove_dir_all(path)
    };
    match removed {
        Ok(()) => true,
        Err(error) => {
            note(format!("{trouble}: {error}").as_str());
            false
        }
    }
}

/// Отменяет то, что создал этот запуск.
fn rollback(cli: &Cli, repo: &mut Repo, done: &Done) -> Rollback {
    let mut out = Rollback::default();
    let dest = cli.dest.as_str();
    let mut trouble = "Ошибка удаления копии";
    if cli.worktree {
        trouble = "Ошибка удаления каталога копии";
        // Записи нет — значит, до рабочего дерева дело не дошло, а чужая запись остаётся.
        if let Some(record) = &done.record {
            if let Err(error) = worktree::remove_record(repo, record.as_str()) {
                let text = format!(
                    "Ошибка отката рабочего дерева: git worktree remove --force {dest}: {error}"
                );
                note(text.as_str());
            }
        }
    }
    // Трогать можно только своё: пока шла работа, пустую папку мог занять другой запуск. Папка,
    // до которой дело не дошло, как была пустой, так и осталась.
    if !done.is_cleaned {
        out.files_removed = if cli.worktree && done.record.is_none() {
            done.has_dest
        } else {
            remove_folder(dest, done.has_dest, trouble)
        };
    }
    if let Some(home) = &cli.index_home {
        let trouble = "Ошибка удаления дома индекса";
        out.index_home_removed = if done.is_home_ours {
            remove_folder(home.as_str(), done.has_home, trouble)
        } else {
            done.has_home
        };
    }
    if let (true, Some(branch), Some(commit)) = (done.has_branch, &cli.branch, &done.commit) {
        // `git branch -d` не удаляет ветку, коммиты которой больше нигде не достижимы.
        let refusal = if !worktree::is_merged(repo, commit) {
            Some(format!(
                "error: the branch '{branch}' is not fully merged.\nIf you are sure you want to \
                 delete it, run 'git branch -D {branch}'"
            ))
        } else if gitfiles::remove_branch(repo, branch.as_str()) {
            None
        } else {
            Some(format!(
                "error: could not delete reference refs/heads/{branch}"
            ))
        };
        match refusal {
            None => out.branch_deleted = true,
            Some(reason) => {
                let text = format!("ветка {branch} не удалена: git branch -d {branch}: {reason}");
                note(text.as_str());
                out.branch_note = Some(text);
            }
        }
    }
    out
}
