//! Поиск репозитория, его расположение и настройки.

use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::rc::Rc;

use crate::clock::Clock;
use crate::config::{Config, Place, expand_home, parse_number, read_small, real_path};
use crate::object::{Commit, parse_commit};
use crate::odb::{Kind, Odb, is_dir, is_file};
use crate::oid::Oid;
use crate::refs::Refs;

pub struct Repo {
    /// Каталог git этого рабочего дерева (абсолютный путь).
    pub git_dir: String,
    /// Общий каталог: у связанных рабочих деревьев он другой.
    pub common_dir: String,
    pub work_tree: Option<String>,
    /// Текущая папка от корня рабочего дерева с косой чертой на конце или пусто.
    pub prefix: String,
    pub bare: bool,
    pub shallow: bool,
    pub home: String,
    pub config: Config,
    pub odb: Odb,
    pub refs: Refs,
    pub grafts: BTreeMap<Oid, Vec<Oid>>,
    /// До какого момента можно работать.
    pub clock: Clock,
    /// Почему ответа нет, если дело в пределах самой программы: этот текст важнее
    /// обычного «не найдено».
    pub trouble: Option<String>,
    /// Уже разобранные коммиты.
    commits: BTreeMap<Oid, Option<Rc<Commit>>>,
}

/// Где лежит репозиторий: результат поиска вверх от папки.
struct Found {
    git_dir: String,
    /// Папка, в которой поиск закончился.
    top: String,
    /// Папка сама оказалась каталогом git.
    inside: bool,
}

/// Разделы `core` и `extensions`, которые git читает до остальных настроек.
struct Format {
    bare: Option<bool>,
    work_tree: Option<String>,
}

impl Repo {
    /// Открыть репозиторий, которому принадлежит папка. Ошибка — текст stderr git.
    pub fn open(folder: &str) -> Result<Repo, String> {
        Repo::open_until(folder, Clock::default())
    }

    /// То же, но не дольше срока.
    pub fn open_until(folder: &str, clock: Clock) -> Result<Repo, String> {
        let real = match std::fs::canonicalize(folder) {
            Ok(real) if real.is_dir() => real,
            Ok(_) => {
                return Err(format!(
                    "fatal: cannot change to '{folder}': Not a directory"
                ));
            }
            Err(_) => {
                return Err(format!(
                    "fatal: cannot change to '{folder}': No such file or directory"
                ));
            }
        };
        let real = match real.to_str() {
            Some(real) => real.to_string(),
            None => return Err("fatal: путь к репозиторию не в UTF-8".to_string()),
        };
        let found = search(&real)?;
        Repo::load(found.git_dir, Some((real, found.top, found.inside)), clock)
    }

    /// Открыть каталог git по явному пути, как с `--git-dir`: рабочего дерева нет.
    pub fn open_bare(git_dir: &str, clock: Clock) -> Result<Repo, String> {
        if !is_git_dir(git_dir) {
            return Err(format!("fatal: not a git repository: '{git_dir}'"));
        }
        Repo::load(real_path(git_dir), None, clock)
    }

    fn load(
        git_dir: String,
        place: Option<(String, String, bool)>,
        clock: Clock,
    ) -> Result<Repo, String> {
        let (common_dir, linked) = common_dir(&git_dir)?;
        let format = read_format(&git_dir, &common_dir, linked)?;
        let mut work_tree = None;
        let mut prefix = String::new();
        if let Some((folder, top, inside)) = place {
            if let Some(tree) = &format.work_tree {
                if format.bare != Some(true) {
                    let full = if tree.starts_with('/') {
                        tree.clone()
                    } else {
                        format!("{git_dir}/{tree}")
                    };
                    work_tree = Some(real_path(&full));
                }
            } else if !inside && format.bare != Some(true) {
                work_tree = Some(top);
            }
            if let Some(tree) = &work_tree {
                prefix = inside_of(&folder, tree).unwrap_or_default();
            }
        }
        let bare = format.bare != Some(false) && work_tree.is_none();
        let home = std::env::var("HOME").unwrap_or_default();
        let mut refs = Refs::new(&git_dir, &common_dir);
        refs.clock = clock;
        let config = load_config(&git_dir, &common_dir, &home, &mut refs)?;
        let odb = Odb::open_until(&format!("{common_dir}/objects"), clock);
        let shallow = is_shallow(&format!("{common_dir}/shallow"));
        let grafts = read_grafts(&format!("{common_dir}/info/grafts"));
        let mut repo = Repo {
            git_dir,
            common_dir,
            work_tree,
            prefix,
            bare,
            shallow,
            home,
            config,
            odb,
            refs,
            grafts,
            clock,
            trouble: None,
            commits: BTreeMap::new(),
        };
        repo.load_replacements();
        Ok(repo)
    }

    /// Коммит с учётом подмен и `info/grafts`. `None` — нет, повреждён или не коммит.
    pub fn commit(&mut self, oid: &Oid) -> Option<Rc<Commit>> {
        if let Some(known) = self.commits.get(oid) {
            return known.clone();
        }
        let mut found = None;
        if let Ok(object) = self.odb.read(oid) {
            if object.kind == Kind::Commit {
                if let Some(mut commit) = parse_commit(&object.data) {
                    if let Some(parents) = self.grafts.get(oid) {
                        commit.parents = parents.clone();
                    }
                    found = Some(Rc::new(commit));
                }
            }
        }
        self.commits.insert(*oid, found.clone());
        found
    }

    fn load_replacements(&mut self) {
        if std::env::var_os("GIT_NO_REPLACE_OBJECTS").is_some()
            || self.config.flag("core.usereplacerefs") == Some(false)
        {
            return;
        }
        for (name, oid) in self.refs.list_all("refs/replace/") {
            if let Some(hex) = name.rsplit('/').next() {
                if let Some(original) = Oid::from_hex(hex.as_bytes()) {
                    // Повреждённая подмена не означает «подмены нет»: объект недоступен.
                    self.odb
                        .replace
                        .insert(original, oid.unwrap_or(Oid::zero()));
                }
            }
        }
    }
}

/// История обрезана, если есть файл `shallow`, даже пустой.
fn is_shallow(path: &str) -> bool {
    is_file(path)
}

fn load_config(
    git_dir: &str,
    common_dir: &str,
    home: &str,
    refs: &mut Refs,
) -> Result<Config, String> {
    let branch = match refs.head_branch() {
        Some(name) => match name.strip_prefix("refs/heads/") {
            Some(short) => short.to_string(),
            None => String::new(),
        },
        None => String::new(),
    };
    let place = Place {
        git_dir: git_dir.to_string(),
        branch,
        home: home.to_string(),
        clock: refs.clock,
    };
    let mut config = Config::default();
    if std::env::var("GIT_CONFIG_NOSYSTEM")
        .ok()
        .and_then(|value: String| crate::config::parse_bool(&value))
        != Some(true)
    {
        let path = match std::env::var("GIT_CONFIG_SYSTEM") {
            Ok(path) => path,
            Err(_) => "/etc/gitconfig".to_string(),
        };
        config.add_file(&path, &path, &place)?;
    }
    match std::env::var("GIT_CONFIG_GLOBAL") {
        Ok(path) => {
            if !path.is_empty() {
                config.add_file(&path, &path, &place)?;
            }
        }
        Err(_) => {
            let folder = match std::env::var("XDG_CONFIG_HOME") {
                Ok(folder) if !folder.is_empty() => folder,
                _ => {
                    if home.is_empty() {
                        String::new()
                    } else {
                        format!("{home}/.config")
                    }
                }
            };
            if !folder.is_empty() {
                let path = format!("{folder}/git/config");
                config.add_file(&path, &path, &place)?;
            }
            if !home.is_empty() {
                let path = format!("{home}/.gitconfig");
                config.add_file(&path, &path, &place)?;
            }
        }
    }
    config.add_file(
        &format!("{common_dir}/config"),
        &label(git_dir, common_dir),
        &place,
    )?;
    if config.flag("extensions.worktreeconfig") == Some(true) {
        let path = format!("{git_dir}/config.worktree");
        config.add_file(&path, &path, &place)?;
    }
    config.add_environment()?;
    Ok(config)
}

/// Как git называет файл настроек в сообщениях: внутри обычного репозитория — от корня.
fn label(git_dir: &str, common_dir: &str) -> String {
    if git_dir == common_dir && git_dir.ends_with("/.git") {
        return ".git/config".to_string();
    }
    format!("{common_dir}/config")
}

/// Путь `folder` от `tree` с косой чертой на конце; пусто — это сам корень.
fn inside_of(folder: &str, tree: &str) -> Option<String> {
    if folder == tree {
        return Some(String::new());
    }
    let rest = if tree == "/" {
        folder.strip_prefix('/')?
    } else {
        folder.strip_prefix(tree)?.strip_prefix('/')?
    };
    Some(format!("{rest}/"))
}

fn search(start: &str) -> Result<Found, String> {
    let mut top = start.to_string();
    let device = match std::fs::metadata(&top) {
        Ok(meta) => meta.dev(),
        Err(_) => return Err(format!("fatal: failed to stat '{top}'")),
    };
    loop {
        let dot = if top == "/" {
            "/.git".to_string()
        } else {
            format!("{top}/.git")
        };
        if let Some(target) = read_gitfile(&dot)? {
            return Ok(Found {
                git_dir: target,
                top,
                inside: false,
            });
        }
        if is_git_dir(&dot) {
            return Ok(Found {
                git_dir: dot,
                top,
                inside: false,
            });
        }
        if is_git_dir(&top) {
            return Ok(Found {
                git_dir: top.clone(),
                top,
                inside: true,
            });
        }
        if top == "/" {
            return Err(
                "fatal: not a git repository (or any of the parent directories): .git".to_string(),
            );
        }
        let parent = crate::config::folder_of(&top).to_string();
        let same = match std::fs::metadata(&parent) {
            Ok(meta) => meta.dev() == device,
            Err(_) => return Err(format!("fatal: failed to stat '{parent}'")),
        };
        if !same {
            return Err(format!(
                "fatal: not a git repository (or any parent up to mount point {parent})\nStopping at filesystem boundary (GIT_DISCOVERY_ACROSS_FILESYSTEM not set)."
            ));
        }
        top = parent;
    }
}

/// Файл `.git` подмодуля или связанного рабочего дерева. `None` — это не файл.
fn read_gitfile(path: &str) -> Result<Option<String>, String> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(_) => return Ok(None),
    };
    if !meta.is_file() {
        return Ok(None);
    }
    if meta.len() > 1 << 20 {
        return Err(format!("fatal: too large to be a .git file: '{path}'"));
    }
    let raw = match read_small(path) {
        Some(raw) => raw,
        None => return Err(format!("fatal: error opening '{path}': Permission denied")),
    };
    let rest = match raw.strip_prefix(b"gitdir: ") {
        Some(rest) => rest,
        None => return Err(format!("fatal: invalid gitfile format: {path}")),
    };
    let mut end = rest.len();
    while end > 0 && (rest[end - 1] == b'\n' || rest[end - 1] == b'\r') {
        end -= 1;
    }
    if end == 0 {
        return Err(format!("fatal: no path in gitfile: {path}"));
    }
    let target = String::from_utf8_lossy(&rest[..end]).to_string();
    let full = if target.starts_with('/') {
        target
    } else {
        format!("{}/{target}", crate::config::folder_of(path))
    };
    if !is_git_dir(&full) {
        return Err(format!("fatal: not a git repository: {full}"));
    }
    Ok(Some(real_path(&full)))
}

/// Общий каталог и признак, что он задан файлом `commondir`.
fn common_dir(git_dir: &str) -> Result<(String, bool), String> {
    let path = format!("{git_dir}/commondir");
    if std::fs::symlink_metadata(&path).is_err() {
        return Ok((git_dir.to_string(), false));
    }
    let raw = match read_small(&path) {
        Some(raw) if !raw.is_empty() => raw,
        _ => return Err(format!("fatal: failed to read {path}: Success")),
    };
    let mut end = raw.len();
    while end > 0 && (raw[end - 1] == b'\n' || raw[end - 1] == b'\r') {
        end -= 1;
    }
    let text = String::from_utf8_lossy(&raw[..end]).to_string();
    let full = if text.starts_with('/') {
        text
    } else {
        format!("{git_dir}/{text}")
    };
    Ok((real_path(&full), true))
}

/// Похоже ли на каталог git: правильный HEAD и папки `objects` и `refs`.
pub fn is_git_dir(path: &str) -> bool {
    if !is_head(&format!("{path}/HEAD")) {
        return false;
    }
    let common = match common_dir(path) {
        Ok((common, _)) => common,
        Err(_) => return false,
    };
    is_dir(&format!("{common}/objects")) && is_dir(&format!("{common}/refs"))
}

fn is_head(path: &str) -> bool {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(_) => return false,
    };
    if meta.file_type().is_symlink() {
        return match std::fs::read_link(path) {
            Ok(target) => match target.to_str() {
                Some(target) => target.starts_with("refs/"),
                None => false,
            },
            Err(_) => false,
        };
    }
    let raw = match read_small(path) {
        Some(raw) => raw,
        None => return false,
    };
    let raw = &raw[..raw.len().min(255)];
    // Имя ветки здесь не разбирается: оно бывает и не в UTF-8.
    if let Some(name) = raw.strip_prefix(b"ref:") {
        if name.trim_ascii_start().starts_with(b"refs/") {
            return true;
        }
    }
    raw.len() >= 40 && Oid::from_hex(&raw[..40]).is_some()
}

/// Проверить версию и расширения репозитория.
fn read_format(git_dir: &str, common_dir: &str, linked: bool) -> Result<Format, String> {
    let empty = Format {
        bare: None,
        work_tree: None,
    };
    let raw = match read_small(&format!("{common_dir}/config")) {
        Some(raw) => raw,
        None => return Ok(empty),
    };
    let entries = match crate::config::parse(&raw) {
        Ok(entries) => entries,
        Err(line) => {
            let label = label(git_dir, common_dir);
            return Err(format!("fatal: bad config line {line} in file {label}"));
        }
    };
    let config = Config { entries };
    let version = match config.get("core.repositoryformatversion") {
        Some(text) => match parse_number(text) {
            Some(version) => version,
            None => {
                return Err(format!(
                    "fatal: bad numeric config value '{text}' for 'core.repositoryformatversion' in file {}: invalid unit",
                    label(git_dir, common_dir)
                ));
            }
        },
        None => return Ok(empty),
    };
    if version > 1 {
        return Err(format!(
            "fatal: Expected git repo version <= 1, found {version}"
        ));
    }
    check_extensions(&config, version)?;
    let own = config.flag("extensions.worktreeconfig") == Some(true);
    let mut format = Format {
        bare: config.flag("core.bare"),
        work_tree: config
            .get("core.worktree")
            .map(|value: &str| value.to_string()),
    };
    if own {
        if let Some(raw) = read_small(&format!("{git_dir}/config.worktree")) {
            if let Ok(entries) = crate::config::parse(&raw) {
                let extra = Config { entries };
                if extra.has("core.bare") {
                    format.bare = extra.flag("core.bare");
                }
                if let Some(tree) = extra.get("core.worktree") {
                    format.work_tree = Some(tree.to_string());
                }
            }
        }
    }
    if linked && !own {
        return Ok(empty);
    }
    Ok(format)
}

fn check_extensions(config: &Config, version: i64) -> Result<(), String> {
    let mut unknown = Vec::new();
    let mut newer = Vec::new();
    for (key, value) in config.entries.iter() {
        let name = match key.strip_prefix("extensions.") {
            Some(name) => name,
            None => continue,
        };
        let value = match value {
            Some(value) => value.as_str(),
            None => "",
        };
        match name {
            "noop" | "preciousobjects" | "partialclone" | "worktreeconfig" => {}
            // Пути между деревьями могут быть относительными: они читаются всегда.
            "noop-v1" | "relativeworktrees" => newer.push(name.to_string()),
            "objectformat" => {
                if value == "sha256" && version >= 1 {
                    return Err("fatal: репозиторий хранит объекты под именами SHA-256: поддерживаются только репозитории SHA-1".to_string());
                }
                if value != "sha1" && value != "sha256" {
                    return Err(format!(
                        "error: invalid value for 'extensions.objectformat': '{value}'\nfatal: bad config"
                    ));
                }
                newer.push(name.to_string());
            }
            "refstorage" => {
                if value != "files" {
                    return Err(format!(
                        "fatal: ссылки репозитория хранятся в формате '{value}': поддерживаются только файлы ссылок и packed-refs"
                    ));
                }
            }
            _ => unknown.push(name.to_string()),
        }
    }
    if version >= 1 && !unknown.is_empty() {
        let word = if unknown.len() == 1 {
            "extension"
        } else {
            "extensions"
        };
        return Err(format!(
            "fatal: unknown repository {word} found:\n\t{}",
            unknown.join("\n\t")
        ));
    }
    if version == 0 && !newer.is_empty() {
        let word = if newer.len() == 1 {
            "extension"
        } else {
            "extensions"
        };
        return Err(format!(
            "fatal: repo version is 0, but v1-only {word} found:\n\t{}",
            newer.join("\n\t")
        ));
    }
    Ok(())
}

fn read_grafts(path: &str) -> BTreeMap<Oid, Vec<Oid>> {
    let mut out = BTreeMap::new();
    let raw = match read_small(path) {
        Some(raw) => raw,
        None => return out,
    };
    for line in raw.split(|byte| *byte == b'\n') {
        let text = String::from_utf8_lossy(line).to_string();
        let text = text.trim_end();
        if text.is_empty() || text.starts_with('#') {
            continue;
        }
        let mut names = Vec::new();
        let mut good = true;
        for word in text.split(' ') {
            match Oid::from_hex(word.as_bytes()) {
                Some(oid) => names.push(oid),
                None => good = false,
            }
        }
        if good && !names.is_empty() {
            let commit = names.remove(0);
            out.insert(commit, names);
        }
    }
    out
}

/// Путь из настроек с раскрытым `~/`.
pub fn config_path(repo: &Repo, key: &str) -> Option<String> {
    repo.config
        .get(key)
        .map(|value: &str| expand_home(value, &repo.home))
}
