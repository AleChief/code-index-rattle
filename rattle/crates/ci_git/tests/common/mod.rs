//! Репозитории для тестов: выгрузка `fixtures/repos.tar` и временные папки.
#![allow(dead_code)]

pub mod writer;

use ci_base::index::Index;
use ci_git::GitRepo;
use ci_git::oid::Oid;
use ci_json::Json;
use ci_tools::bindings::NoBindings;
use ci_tools::{Limits, Reply};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

static NUMBER: AtomicUsize = AtomicUsize::new(0);

/// Папка, которая удаляется вместе со значением. Лежит вне рабочего дерева порта: иначе
/// папка без git нашла бы его `.git`.
pub struct Folder {
    pub path: PathBuf,
}

impl Folder {
    pub fn new(name: &str) -> Folder {
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        let own = format!("ci_git-{}-{number}-{name}", std::process::id());
        let path = std::env::temp_dir().join(own);
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        // Временные папки бывают ссылками, а в ответах стоит настоящий путь.
        let path = fs::canonicalize(path).unwrap();
        Folder { path }
    }

    pub fn at(&self, name: &str) -> String {
        let path = self.path.join(name);
        path.to_str().unwrap().to_string()
    }

    pub fn write(&self, name: &str, data: &[u8]) {
        let path = self.path.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub fn fixture(name: &str) -> Vec<u8> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    fs::read(folder.join(name)).unwrap()
}

fn field(header: &[u8], from: usize, len: usize) -> String {
    let raw = &header[from..from + len];
    let end = raw.iter().position(|b| *b == 0).unwrap_or(len);
    String::from_utf8(raw[..end].to_vec()).unwrap()
}

/// Распаковывает выгрузку: только обычные файлы и папки.
pub fn unpack(archive: &[u8], folder: &Folder) {
    let mut at = 0;
    while at + 512 <= archive.len() && archive[at] != 0 {
        let header = &archive[at..at + 512];
        let mut name = field(header, 0, 100);
        let prefix = field(header, 345, 155);
        if !prefix.is_empty() {
            name = format!("{prefix}/{name}");
        }
        let size = field(header, 124, 12);
        let size = usize::from_str_radix(size.trim(), 8).unwrap();
        at += 512;
        if header[156] == b'5' {
            fs::create_dir_all(folder.path.join(&name)).unwrap();
        } else {
            folder.write(&name, &archive[at..at + size]);
        }
        at += size.div_ceil(512) * 512;
    }
}

pub fn golden_repos(name: &str) -> Folder {
    let folder = Folder::new(name);
    unpack(&fixture("repos.tar"), &folder);
    folder
}

pub fn index_of(root: &str) -> Index {
    Index::build(root.to_string(), Vec::new())
}

/// Ответ инструмента для папки без индекса и привязок.
pub fn reply(root: &str, git_path: Option<&str>, tool: &str, args: &Json) -> Reply {
    let index = index_of(root);
    let repo = GitRepo {
        alias: "demo",
        index: &index,
        git_path,
        language: "",
        bindings: &NoBindings,
        modules: &[],
    };
    ci_git::call(&repo, tool, args, &Limits::standard()).unwrap()
}

pub fn json(text: &str) -> Json {
    Json::parse(text).unwrap_or_else(|_| panic!("не JSON: {text}"))
}

pub fn ask(root: &str, tool: &str, args: &str) -> Json {
    let reply = reply(root, None, tool, &json(args));
    assert!(!reply.is_error, "{tool} {args}: {}", reply.text);
    json(&reply.text)
}

/// Значение по пути вида `files.0.path`; чего нет — `null`.
pub fn at<'a>(value: &'a Json, path: &str) -> &'a Json {
    let mut found = value;
    for step in path.split('.') {
        found = match (found, step.parse::<usize>()) {
            (Json::Array(items), Ok(number)) => items.get(number).unwrap_or(&Json::Null),
            _ => found.get(step).unwrap_or(&Json::Null),
        };
    }
    found
}

pub fn str_at<'a>(value: &'a Json, path: &str) -> &'a str {
    at(value, path).as_str().unwrap_or("")
}

/// Ответ со сроком и время, которое на него ушло.
pub fn ask_until(root: &str, tool: &str, args: &str, limit: Duration) -> (Json, Duration) {
    let index = index_of(root);
    let repo = GitRepo {
        alias: "demo",
        index: &index,
        git_path: None,
        language: "",
        bindings: &NoBindings,
        modules: &[],
    };
    let started = Instant::now();
    let until = started.checked_add(limit);
    let reply = ci_git::call_until(&repo, tool, &json(args), &Limits::standard(), until);
    (json(&reply.unwrap().text), started.elapsed())
}

/// Коммит с одним файлом поверх `parents`.
pub fn commit_file(folder: &Folder, git: &str, name: &str, data: &[u8], parents: &[Oid]) -> Oid {
    let blob = writer::loose(folder, git, "blob", data);
    let tree = writer::tree_data(&[("100644", name, blob)]);
    let tree = writer::loose(folder, git, "tree", &tree);
    let time = 1_577_862_000 + parents.len() as u64;
    let commit = writer::commit_data(&tree, parents, time, "коммит");
    writer::loose(folder, git, "commit", &commit)
}
