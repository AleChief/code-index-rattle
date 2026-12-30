//! Проекты 1C:EDT в репозитории: папки `src` с `Configuration/Configuration.mdo`.

use crate::common::in_extension_dir;
use crate::files::Repo;
use crate::paths;
use std::cmp::Ordering;

const MARKER: &str = "Configuration/Configuration.mdo";

/// На какой глубине папка `src` ещё считается признаком проекта EDT.
const MARKER_DEPTH: usize = 2;

/// Проект — расширение: в его описании есть назначение или префикс расширения.
pub fn src_is_extension(repo: &Repo, src: &str) -> bool {
    match repo.read(paths::join(src, MARKER).as_str()) {
        Ok(text) => text.contains("<configurationExtensionPurpose") || text.contains("<namePrefix"),
        Err(_) => false,
    }
}

/// Папка `src` проекта по пути его `Configuration.mdo`.
pub fn marker_root(path: &str) -> Option<&str> {
    if paths::file_name(path)? != "Configuration.mdo" {
        return None;
    }
    let dir = paths::parent(path)?;
    if paths::file_name(dir)? != "Configuration" {
        return None;
    }
    paths::parent(dir)
}

/// Основные конфигурации раньше расширений, внутри групп — менее глубокие,
/// затем по пути. Первая запись об объекте побеждает, поэтому объект основы не
/// перекрывается заимствованным.
pub fn order_srcs(repo: &Repo, found: &[String]) -> Vec<String> {
    let mut keyed: Vec<(bool, usize, String)> = Vec::new();
    for src in found {
        let extension = src_is_extension(repo, src.as_str()) || in_extension_dir(src.as_str());
        keyed.push((extension, paths::depth(src.as_str()), src.clone()));
    }
    keyed.sort_by(|a: &(bool, usize, String), b: &(bool, usize, String)| {
        match (a.0, a.1).cmp(&(b.0, b.1)) {
            Ordering::Equal => paths::compare(a.2.as_str(), b.2.as_str()),
            order => order,
        }
    });
    let mut ordered: Vec<String> = Vec::new();
    for item in keyed {
        if ordered.last() != Some(&item.2) {
            ordered.push(item.2);
        }
    }
    ordered
}

/// Проекты EDT для полного прохода. Формат узнают по маркеру на небольшой
/// глубине; если он есть, в счёт идут все маркеры из `found`: расширения лежат
/// глубже основы.
pub fn srcs_for_full(repo: &Repo, found: &[String]) -> Vec<String> {
    let mut shallow = false;
    for src in found {
        if paths::depth(src.as_str()) <= MARKER_DEPTH {
            shallow = true;
        }
    }
    if shallow {
        order_srcs(repo, found)
    } else {
        Vec::new()
    }
}

/// Проекты EDT на небольшой глубине — без обхода всего репозитория.
pub fn detect_srcs(repo: &Repo) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    if repo.is_excluded("Configuration") {
        return found;
    }
    let mut level: Vec<String> = vec![String::new()];
    let mut depth = 0usize;
    loop {
        let mut next: Vec<String> = Vec::new();
        for dir in &level {
            if has_marker(repo, dir.as_str()) {
                found.push(dir.clone());
            }
            if depth < MARKER_DEPTH {
                for entry in repo.list(dir.as_str()).unwrap_or_default() {
                    if entry.is_dir && !repo.is_excluded(entry.name.as_str()) {
                        next.push(paths::join(dir.as_str(), entry.name.as_str()));
                    }
                }
            }
        }
        if depth == MARKER_DEPTH {
            return order_srcs(repo, &found);
        }
        depth += 1;
        level = next;
    }
}

/// Маркер по записям каталогов: символические ссылки не считаются, регистр важен.
fn has_marker(repo: &Repo, src: &str) -> bool {
    let dir = paths::join(src, "Configuration");
    if !repo.is_file(paths::join(dir.as_str(), "Configuration.mdo").as_str()) {
        return false;
    }
    let mut real_dir = false;
    for entry in repo.list(src).unwrap_or_default() {
        if entry.is_dir && entry.name == "Configuration" {
            real_dir = true;
        }
    }
    if !real_dir {
        return false;
    }
    for entry in repo.list(dir.as_str()).unwrap_or_default() {
        if entry.is_file && entry.name == "Configuration.mdo" {
            return true;
        }
    }
    false
}
