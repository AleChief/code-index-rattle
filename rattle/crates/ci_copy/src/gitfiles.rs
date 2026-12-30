//! Запись служебных файлов git: права по `core.sharedRepository`, замена целиком, ветки
//! и журналы ссылок.

use crate::paths;
use ci_git::config::Config;
use ci_git::oid::Oid;
use ci_git::repo::Repo;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;

/// Кому, кроме владельца, доступен репозиторий.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shared {
    /// Как велит umask.
    No,
    /// Добавить эти права.
    Add(u32),
    /// Поставить ровно эти права.
    Exactly(u32),
}

impl Shared {
    pub fn of(config: &Config) -> Shared {
        let text = match config.get("core.sharedrepository") {
            Some(text) => text.to_ascii_lowercase(),
            None => return Shared::No,
        };
        match text.as_str() {
            "umask" | "false" | "no" | "off" | "0" | "" => return Shared::No,
            "group" | "true" | "yes" | "on" | "1" => return Shared::Add(0o660),
            "all" | "world" | "everybody" | "2" => return Shared::Add(0o664),
            _ => {}
        }
        match u32::from_str_radix(text.as_str(), 8) {
            // Владелец без права на чтение и запись — ошибка настройки.
            Ok(mode) if mode & 0o600 == 0o600 => Shared::Exactly(mode & 0o666),
            _ => Shared::No,
        }
    }

    fn apply(self, path: &str) -> io::Result<()> {
        let (mut wanted, is_exact) = match self {
            Shared::No => return Ok(()),
            Shared::Add(mode) => (mode, false),
            Shared::Exactly(mode) => (mode, true),
        };
        let meta = std::fs::symlink_metadata(path)?;
        let old = meta.permissions().mode();
        if old & 0o200 == 0 {
            wanted &= !0o222;
        }
        if old & 0o100 != 0 {
            wanted |= (wanted & 0o444) >> 2;
        }
        let mut mode = if is_exact {
            (old & !0o777) | wanted
        } else {
            old | wanted
        };
        if meta.is_dir() {
            mode |= (mode & 0o444) >> 2;
            // Новые файлы в папке получают её группу.
            mode |= 0o2000;
        }
        if mode == old {
            return Ok(());
        }
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode & 0o7777))
    }
}

fn failed(path: &str, error: io::Error) -> String {
    format!("fatal: {path}: {error}")
}

/// Создаёт папку вместе с недостающими родителями.
pub fn make_folder(path: &str, shared: Shared) -> Result<(), String> {
    let mut missing: Vec<&str> = Vec::new();
    let mut current = path;
    while std::fs::symlink_metadata(current).is_err() {
        missing.push(current);
        let parent = paths::parent(current);
        if parent == current {
            break;
        }
        current = parent;
    }
    for folder in missing.into_iter().rev() {
        match std::fs::create_dir(folder) {
            Ok(()) => shared
                .apply(folder)
                .map_err(|error: io::Error| failed(folder, error))?,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(failed(folder, error)),
        }
    }
    Ok(())
}

pub fn write(path: &str, data: &[u8], shared: Shared) -> Result<(), String> {
    match std::fs::write(path, data) {
        Ok(()) => shared
            .apply(path)
            .map_err(|error: io::Error| failed(path, error)),
        Err(error) => Err(failed(path, error)),
    }
}

/// Полное имя ветки.
pub fn branch_ref(branch: &str) -> String {
    format!("refs/heads/{branch}")
}

/// Убирает пустые папки на месте будущего файла: git оставляет их после удалённых веток.
fn remove_empty(path: &str) {
    let is_folder = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta.is_dir(),
        Err(_) => false,
    };
    if !is_folder {
        return;
    }
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            if let Some(inner) = entry.path().to_str() {
                remove_empty(inner);
            }
        }
    }
    let _ = std::fs::remove_dir(path);
}

/// Создаёт ветку и начинает её журнал.
pub fn create_branch(repo: &mut Repo, branch: &str, commit: &Oid, who: &str) -> Result<(), String> {
    let name = branch_ref(branch);
    let shared = Shared::of(&repo.config);
    for (other, _) in repo.refs.list_all("refs/") {
        if other == name {
            return Err(format!("fatal: a branch named '{branch}' already exists"));
        }
        if other.starts_with(format!("{name}/").as_str())
            || name.starts_with(format!("{other}/").as_str())
        {
            return Err(format!(
                "fatal: cannot lock ref '{name}': '{other}' exists; cannot create '{name}'"
            ));
        }
    }
    let path = format!("{}/{name}", repo.common_dir);
    make_folder(paths::parent(path.as_str()), shared)?;
    remove_empty(path.as_str());
    let lock = format!("{path}.lock");
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(lock.as_str());
    let written = match file {
        Ok(mut file) => file.write_all(format!("{}\n", commit.to_hex()).as_bytes()),
        // Чужую блокировку трогать нельзя.
        Err(error) => {
            return Err(format!(
                "fatal: cannot lock ref '{name}': Unable to create '{lock}': {error}"
            ));
        }
    };
    let placed = match written {
        Ok(()) => match shared.apply(lock.as_str()) {
            Ok(()) => std::fs::rename(lock.as_str(), path.as_str()),
            Err(error) => Err(error),
        },
        Err(error) => Err(error),
    };
    if let Err(error) = placed {
        let _ = std::fs::remove_file(lock.as_str());
        return Err(failed(path.as_str(), error));
    }
    let hex = commit.to_hex();
    let line = format!(
        "{} {hex} {who}\tbranch: Created from {hex}\n",
        Oid::zero().to_hex()
    );
    let log = format!("{}/logs/{name}", repo.common_dir);
    remove_empty(log.as_str());
    let added = add_to_log(&repo.config, log.as_str(), line.as_str());
    if added.is_err() {
        remove_branch(repo, branch);
    }
    added
}

/// Дописывает строку в журнал ссылки, если журналы включены или этот уже есть.
pub fn add_to_log(config: &Config, path: &str, line: &str) -> Result<(), String> {
    let is_enabled = config.flag("core.logallrefupdates") != Some(false);
    if !is_enabled && std::fs::symlink_metadata(path).is_err() {
        return Ok(());
    }
    let shared = Shared::of(config);
    make_folder(paths::parent(path), shared)?;
    let written = match OpenOptions::new().append(true).create(true).open(path) {
        Ok(mut file) => file.write_all(line.as_bytes()),
        Err(error) => Err(error),
    };
    match written {
        Ok(()) => shared
            .apply(path)
            .map_err(|error: io::Error| failed(path, error)),
        Err(error) => Err(failed(path, error)),
    }
}

/// Убирает ветку вместе с журналом и опустевшими папками. `false` — файл не удалить.
pub fn remove_branch(repo: &Repo, branch: &str) -> bool {
    let name = branch_ref(branch);
    let mut is_removed = false;
    for (path, top) in [
        (format!("{}/{name}", repo.common_dir), "refs/heads"),
        (
            format!("{}/logs/{name}", repo.common_dir),
            "logs/refs/heads",
        ),
    ] {
        let result = std::fs::remove_file(path.as_str());
        is_removed = is_removed || result.is_ok();
        let top = format!("{}/{top}", repo.common_dir);
        let mut folder = paths::parent(path.as_str()).to_string();
        while paths::is_inside(folder.as_str(), top.as_str()) && folder != top {
            if std::fs::remove_dir(folder.as_str()).is_err() {
                break;
            }
            folder = paths::parent(folder.as_str()).to_string();
        }
    }
    is_removed
}
