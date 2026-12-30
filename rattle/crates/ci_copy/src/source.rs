//! Исходник: корень рабочего дерева, список файлов под git и их концы строк.

use crate::convert::eol_name;
use crate::paths;
use ci_git::object::{MODE_LINK, MODE_SUBMODULE, MODE_TREE};
use ci_git::odb::Kind;
use ci_git::repo::Repo;
use ci_git::staged::{self, Entries, Staged};

/// Файл из `index` исходника.
#[derive(Debug, Clone)]
pub struct Listed {
    pub path: Vec<u8>,
    pub entry: Staged,
}

/// Открывает репозиторий. Ошибка — текст, который напечатал бы git.
pub fn open(folder: &str) -> Result<(Repo, String), String> {
    let repo = Repo::open(folder)?;
    for value in repo.config.all("core.autocrlf") {
        let is_known = value.eq_ignore_ascii_case("input")
            || ci_git::config::parse_bool(value.as_str()).is_some();
        if !is_known {
            return Err(format!(
                "fatal: bad boolean config value '{value}' for 'core.autocrlf'"
            ));
        }
    }
    let top = match &repo.work_tree {
        Some(top) => top.clone(),
        None => return Err("fatal: this operation must be run in a work tree".to_string()),
    };
    Ok((repo, top))
}

/// Записи `index` по пути и ступени.
pub fn entries(repo: &Repo) -> Result<Entries, String> {
    let path = format!("{}/index", repo.git_dir);
    if std::fs::symlink_metadata(path.as_str()).is_err() {
        return Ok(Entries::new());
    }
    staged::load(&repo.git_dir)
}

/// То же, что `git ls-files`: у файла с конфликтом слияния записей несколько.
pub fn listed(repo: &mut Repo, entries: &Entries) -> Result<Vec<Listed>, String> {
    let mut out = Vec::new();
    for ((path, _), entry) in entries {
        if entry.mode == MODE_TREE {
            // Сжатый index: папка вне выборочного дерева записана одной строкой.
            let prefix = String::from_utf8_lossy(path).to_string();
            for file in crate::tree::read(repo, &entry.oid)?.files {
                let mut entry = *entry;
                entry.mode = file.mode;
                entry.oid = file.oid;
                out.push(Listed {
                    path: format!("{prefix}{}", file.path).into_bytes(),
                    entry,
                });
            }
        } else {
            out.push(Listed {
                path: path.clone(),
                entry: *entry,
            });
        }
    }
    Ok(out)
}

fn contains(text: &[u8], part: &[u8]) -> bool {
    text.windows(part.len()).any(|window: &[u8]| window == part)
}

/// Лежат ли в исходнике файлы с LF там, где в git тоже LF, и нет ни одного с CRLF.
///
/// Оригинал ищет `w/lf` и `w/crlf` во всей строке `git ls-files --eol`, вместе с путём
/// файла. Содержимое объектов читается, только если от него зависит ответ.
pub fn eol_raw(repo: &mut Repo, root: &str, files: &[Listed]) -> bool {
    let mut has_lf = false;
    for file in files {
        let is_link = file.entry.mode == MODE_LINK || file.entry.mode == MODE_SUBMODULE;
        if is_link {
            continue;
        }
        let mut on_disk = "";
        if let Ok(path) = std::str::from_utf8(&file.path) {
            let path = paths::join(root, path);
            if let Ok(meta) = std::fs::symlink_metadata(path.as_str()) {
                if meta.is_file() {
                    if let Ok(data) = std::fs::read(path.as_str()) {
                        on_disk = eol_name(&data);
                    }
                }
            }
        }
        let is_lf = on_disk == "lf" || contains(&file.path, b"w/lf");
        let is_crlf = on_disk == "crlf" || contains(&file.path, b"w/crlf");
        if !is_crlf && (!is_lf || has_lf) {
            continue;
        }
        let is_stored_lf = match repo.odb.read(&file.entry.oid) {
            Ok(object) => object.kind == Kind::Blob && eol_name(&object.data) == "lf",
            Err(_) => false,
        };
        if is_stored_lf {
            if is_crlf {
                return false;
            }
            has_lf = true;
        }
    }
    has_lf
}
