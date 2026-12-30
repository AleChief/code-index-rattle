//! Какие файлы исходника правлены относительно коммита: `git diff --name-only КОММИТ --`.

use crate::convert::{self, Conversion, Eol};
use crate::lfs;
use crate::paths;
use crate::tree::TreeFile;
use ci_git::attr::Attrs;
use ci_git::object::{MODE_LINK, MODE_SUBMODULE};
use ci_git::odb::Kind;
use ci_git::oid::Oid;
use ci_git::repo::Repo;
use ci_git::sha1::object_id;
use ci_git::staged::{Entries, Staged};
use std::collections::BTreeMap;
use std::fs::Metadata;
use std::os::unix::fs::MetadataExt;

const MODE_FILE: u32 = 0o100644;
const MODE_PROGRAM: u32 = 0o100755;

/// Настройки, от которых зависит, верить ли числам о файле.
#[derive(Debug, Clone, Copy)]
struct Trust {
    ctime: bool,
    /// `core.checkStat = minimal`: только размер и секунды.
    is_minimal: bool,
    mode: bool,
    links: bool,
}

/// Исходник глазами git.
pub struct Source<'a> {
    root: &'a str,
    entries: &'a Entries,
    /// Когда записан `index`, секунды.
    index_time: i64,
    trust: Trust,
    eol: Eol,
    attrs: Attrs,
    /// Папки, до которых путь не проходит через символическую ссылку.
    folders: BTreeMap<String, bool>,
}

impl<'a> Source<'a> {
    pub fn new(repo: &mut Repo, root: &'a str, entries: &'a Entries) -> Result<Source<'a>, String> {
        let index_time = match std::fs::metadata(format!("{}/index", repo.git_dir)) {
            Ok(meta) => meta.mtime(),
            Err(_) => 0,
        };
        let config = &repo.config;
        let trust = Trust {
            ctime: config.flag("core.trustctime") != Some(false),
            is_minimal: match config.get("core.checkstat") {
                Some(text) => text.eq_ignore_ascii_case("minimal"),
                None => false,
            },
            mode: config.flag("core.filemode") != Some(false),
            links: config.flag("core.symlinks") != Some(false),
        };
        let eol = Eol::of(config, false);
        Ok(Source {
            root,
            entries,
            index_time,
            trust,
            eol,
            attrs: Attrs::new(repo)?,
            folders: BTreeMap::new(),
        })
    }

    /// Правлен ли файл относительно записи дерева. Удалённый с диска — тоже правлен.
    pub fn is_changed(&mut self, repo: &mut Repo, file: &TreeFile) -> bool {
        let key = (file.path.as_bytes().to_vec(), 0);
        let entry = match self.entries.get(&key) {
            Some(entry) => *entry,
            None => return !self.is_folded(file),
        };
        if entry.is_assumed || entry.is_skipped {
            return entry.oid != file.oid || entry.mode != file.mode;
        }
        let path = paths::join(self.root, file.path.as_str());
        let meta = match std::fs::symlink_metadata(path.as_str()) {
            Ok(meta) if self.is_reachable(file.path.as_str()) => meta,
            _ => return true,
        };
        if entry.mode == MODE_SUBMODULE {
            return self.is_submodule_changed(path.as_str(), &meta, &entry, file);
        }
        if self.is_known(&entry, &meta) {
            return entry.oid != file.oid || entry.mode != file.mode;
        }
        if self.mode_of(&meta, &entry) != Some(file.mode) {
            return true;
        }
        self.is_content_changed(repo, path.as_str(), &meta, &entry, file)
    }

    /// Лежит ли файл в папке, которую сжатый index хранит одной записью того же дерева.
    /// Такие файлы вне выборочного дерева, и git их не сравнивает.
    fn is_folded(&self, file: &TreeFile) -> bool {
        let bytes = file.path.as_bytes();
        for at in 0..bytes.len() {
            if bytes[at] == b'/' && self.entries.contains_key(&(bytes[..=at].to_vec(), 0)) {
                return true;
            }
        }
        false
    }

    /// Файл с таким именем и без правок: на диске ровно то, что git положил бы сам.
    pub fn is_clean(&mut self, file: &TreeFile) -> bool {
        let key = (file.path.as_bytes().to_vec(), 0);
        let entry = match self.entries.get(&key) {
            Some(entry) => *entry,
            None => return false,
        };
        if entry.oid != file.oid || entry.mode != file.mode || !self.is_reachable(&file.path) {
            return false;
        }
        match std::fs::symlink_metadata(paths::join(self.root, file.path.as_str())) {
            Ok(meta) => meta.is_file() && self.is_known(&entry, &meta),
            Err(_) => false,
        }
    }

    /// Тот ли это файл, который git уже сверил с `index`.
    fn is_known(&self, entry: &Staged, meta: &Metadata) -> bool {
        let stat = &entry.stat;
        // Файл, записанный в ту же секунду, что и `index`, мог измениться после сверки.
        if meta.mtime() >= self.index_time || self.mode_of(meta, entry) != Some(entry.mode) {
            return false;
        }
        if stat.mtime.0 != meta.mtime() as u32 || stat.size != meta.size() as u32 {
            return false;
        }
        if self.trust.is_minimal {
            return true;
        }
        let is_same_ctime =
            !self.trust.ctime || stat.ctime == (meta.ctime() as u32, meta.ctime_nsec() as u32);
        is_same_ctime
            && stat.mtime.1 == meta.mtime_nsec() as u32
            && stat.ino == meta.ino() as u32
            && stat.uid == meta.uid()
            && stat.gid == meta.gid()
    }

    /// Режим, который git записал бы для файла на диске.
    fn mode_of(&self, meta: &Metadata, entry: &Staged) -> Option<u32> {
        if meta.file_type().is_symlink() {
            return Some(MODE_LINK);
        }
        if !meta.is_file() {
            return None;
        }
        if !self.trust.links && entry.mode == MODE_LINK {
            return Some(MODE_LINK);
        }
        if !self.trust.mode {
            return Some(if entry.mode == MODE_PROGRAM {
                MODE_PROGRAM
            } else {
                MODE_FILE
            });
        }
        Some(if meta.mode() & 0o100 != 0 {
            MODE_PROGRAM
        } else {
            MODE_FILE
        })
    }

    fn is_reachable(&mut self, path: &str) -> bool {
        let folder = match path.rfind('/') {
            Some(at) => &path[..at],
            None => return true,
        };
        if let Some(known) = self.folders.get(folder) {
            return *known;
        }
        let full = paths::join(self.root, folder);
        let is_folder = match std::fs::symlink_metadata(full.as_str()) {
            Ok(meta) => meta.is_dir(),
            Err(_) => false,
        };
        let is_reachable = is_folder && self.is_reachable(folder);
        self.folders.insert(folder.to_string(), is_reachable);
        is_reachable
    }

    /// Правки внутри подмодуля не проверяются, только его коммит.
    fn is_submodule_changed(
        &self,
        path: &str,
        meta: &Metadata,
        entry: &Staged,
        file: &TreeFile,
    ) -> bool {
        if !meta.is_dir() {
            return true;
        }
        let mut current = entry.oid;
        if std::fs::symlink_metadata(format!("{path}/.git")).is_ok() {
            if let Ok(mut repo) = Repo::open(path) {
                if let Some((_, oid)) = repo.refs.resolve("HEAD") {
                    current = oid;
                }
            }
        }
        file.mode != MODE_SUBMODULE || current != file.oid
    }

    fn is_content_changed(
        &mut self,
        repo: &mut Repo,
        path: &str,
        meta: &Metadata,
        entry: &Staged,
        file: &TreeFile,
    ) -> bool {
        if meta.file_type().is_symlink() {
            return match std::fs::read_link(path) {
                Ok(target) => object_id("blob", target.as_os_str().as_encoded_bytes()) != file.oid,
                Err(_) => true,
            };
        }
        let data = match std::fs::read(path) {
            Ok(data) => data,
            Err(_) => return true,
        };
        if file.mode == MODE_LINK {
            return object_id("blob", &data) != file.oid;
        }
        let values = self.attrs.values(repo, file.path.as_bytes());
        let conversion = match convert::conversion(&values, self.eol) {
            Ok(conversion) => conversion,
            Err(_) => return true,
        };
        if has_clean_filter(repo, &conversion) {
            // Что вернул бы фильтр, известно только для LFS. Остальные, считается, вернули
            // то, что получили; если это не так, файл будет назван правленым.
            match read_blob(repo, &file.oid) {
                Some(blob) if lfs::is_pointer_to(&blob, &data) => return false,
                Some(_) => {}
                None => return true,
            }
        }
        let data = conversion.decoded(data);
        let was_crlf = conversion.is_auto()
            && convert::has_crlf(&data)
            && match read_blob(repo, &entry.oid) {
                Some(blob) => convert::has_crlf(&blob),
                None => false,
            };
        object_id("blob", &conversion.to_object(data, was_crlf)) != file.oid
    }
}

fn read_blob(repo: &mut Repo, oid: &Oid) -> Option<Vec<u8>> {
    match repo.odb.read(oid) {
        Ok(object) if object.kind == Kind::Blob => Some(object.data.to_vec()),
        _ => None,
    }
}

fn has_clean_filter(repo: &Repo, conversion: &Conversion) -> bool {
    let name = match &conversion.filter {
        Some(name) => name,
        None => return false,
    };
    for key in ["process", "clean"] {
        match repo.config.get(format!("filter.{name}.{key}").as_str()) {
            Some(command) if !command.is_empty() => return true,
            _ => {}
        }
    }
    false
}
