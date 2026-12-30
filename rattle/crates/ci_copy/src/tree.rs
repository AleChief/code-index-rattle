//! Дерево коммита: какие файлы лягут в копию.

use crate::stop;
use ci_git::object::{MODE_LINK, MODE_TREE, parse_tree};
use ci_git::odb::Kind;
use ci_git::oid::Oid;
use ci_git::repo::Repo;

/// Глубже путь не поместится в предел Linux на длину пути.
const MAX_DEPTH: usize = 2048;
/// Сколько байт деревьев держать разобранными и сколько байт путей помнить: деревья, которые
/// многократно ссылаются друг на друга, в нескольких килобайтах описывают миллиарды файлов.
const MAX_TREES: usize = 256 * 1024 * 1024;
const MAX_PATHS: usize = 1024 * 1024 * 1024;
/// Чего стоит путь сверх своей длины.
const PATH_COST: usize = 64;

/// Израсходованное из этих пределов.
struct Limits {
    held: usize,
    paths: usize,
}

#[derive(Debug, Clone)]
pub struct TreeFile {
    /// Путь от корня через `/`.
    pub path: String,
    pub mode: u32,
    pub oid: Oid,
}

/// Папка для расширения `TREE` файла `index`.
#[derive(Debug, Clone)]
pub struct Folder {
    pub name: Vec<u8>,
    pub oid: Oid,
    /// Файлов вместе с вложенными папками.
    pub files: usize,
    pub folders: Vec<Folder>,
}

pub struct Tree {
    /// В порядке `index`: по байтам полного пути.
    pub files: Vec<TreeFile>,
    pub root: Folder,
}

pub fn read(repo: &mut Repo, tree: &Oid) -> Result<Tree, String> {
    let mut files = Vec::new();
    let mut limits = Limits { held: 0, paths: 0 };
    let root = folder(repo, tree, Vec::new(), "", &mut files, &mut limits, 0)?;
    // У испорченного дерева записи стоят не по порядку, а в `index` он обязателен.
    files.sort_by(|a: &TreeFile, b: &TreeFile| a.path.as_bytes().cmp(b.path.as_bytes()));
    Ok(Tree { files, root })
}

fn folder(
    repo: &mut Repo,
    oid: &Oid,
    name: Vec<u8>,
    prefix: &str,
    files: &mut Vec<TreeFile>,
    limits: &mut Limits,
    depth: usize,
) -> Result<Folder, String> {
    stop::check()?;
    let mut size = 0;
    let entries = match repo.odb.read(oid) {
        Ok(object) if object.kind == Kind::Tree => {
            size = object.data.len();
            limits.held += size;
            if limits.held > MAX_TREES {
                None
            } else {
                parse_tree(&object.data)
            }
        }
        _ => None,
    };
    let entries = match entries {
        Some(entries) if depth < MAX_DEPTH => entries,
        _ => {
            return Err(format!(
                "fatal: failed to unpack tree object {}",
                oid.to_hex()
            ));
        }
    };
    let first = files.len();
    let mut out = Folder {
        name,
        oid: *oid,
        files: 0,
        folders: Vec::new(),
    };
    let mut previous: Option<Vec<u8>> = None;
    for entry in entries {
        let shown = format!("{prefix}{}", String::from_utf8_lossy(&entry.name));
        // Два одинаковых имени подряд — способ провести запись через символическую ссылку.
        if !is_allowed(&entry.name, entry.mode) || previous.as_ref() == Some(&entry.name) {
            return Err(format!("error: invalid path '{shown}'"));
        }
        if std::str::from_utf8(&entry.name).is_err() {
            return Err(format!(
                "error: имя файла не в UTF-8, порт такой файл создать не может: '{shown}'"
            ));
        }
        if entry.mode == MODE_TREE {
            let inner = format!("{shown}/");
            let folder = folder(
                repo,
                &entry.oid,
                entry.name.clone(),
                inner.as_str(),
                files,
                limits,
                depth + 1,
            )?;
            // Пустая папка в `index` не попадает.
            if folder.files > 0 {
                out.folders.push(folder);
            }
        } else {
            limits.paths += shown.len() + PATH_COST;
            if limits.paths > MAX_PATHS {
                return Err("fatal: в дереве коммита слишком много файлов".to_string());
            }
            files.push(TreeFile {
                path: shown,
                mode: entry.mode,
                oid: entry.oid,
            });
        }
        previous = Some(entry.name);
    }
    limits.held -= size;
    out.files = files.len() - first;
    // Порядок папок в `index` свой: сначала короткие имена.
    out.folders
        .sort_by(|a: &Folder, b: &Folder| (a.name.len(), &a.name).cmp(&(b.name.len(), &b.name)));
    Ok(out)
}

/// Имена, которые git в рабочее дерево не пускает.
fn is_allowed(name: &[u8], mode: u32) -> bool {
    if name.is_empty() || name == b"." || name == b".." || name.contains(&b'/') {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    if mode == MODE_LINK && lower.starts_with(b".gitmodules") {
        return false;
    }
    for reserved in [b".git".as_slice(), b"git~1".as_slice()] {
        if let Some(rest) = lower.strip_prefix(reserved) {
            // В Windows такие хвосты отбрасываются, и имя снова значит `.git`.
            let end = rest
                .iter()
                .position(|byte: &u8| *byte != b' ' && *byte != b'.');
            match end {
                None => return false,
                Some(at) if rest[at] == b':' || rest[at] == b'\\' => return false,
                Some(_) => {}
            }
        }
    }
    true
}
