//! Временная папка и генератор случайных чисел для тестов.
#![allow(dead_code)]

use ci_base::index::{FileEntry, Index};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, UNIX_EPOCH};

static NEXT: AtomicUsize = AtomicUsize::new(0);

pub struct Folder {
    pub root: PathBuf,
}

impl Folder {
    pub fn new() -> Folder {
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("ci_index-{}-{number}", std::process::id());
        let root = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Folder {
            root: std::fs::canonicalize(&root).unwrap(),
        }
    }

    pub fn path(&self, name: &str) -> String {
        self.root.join(name).to_str().unwrap().to_string()
    }

    pub fn text(&self) -> String {
        self.root.to_str().unwrap().to_string()
    }

    pub fn write(&self, name: &str, bytes: &[u8]) {
        let path = self.root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
    }

    /// Задаёт время изменения: старому файлу `refresh` верит без чтения.
    pub fn date(&self, name: &str, seconds: u64) {
        let file = std::fs::File::options()
            .write(true)
            .open(self.root.join(name))
            .unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(seconds))
            .unwrap();
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

pub fn paths(index: &Index) -> Vec<String> {
    let mut paths = Vec::new();
    for file in &index.files {
        paths.push(file.path.clone());
    }
    paths
}

/// Все файлы индекса целиком.
pub fn entries(index: &Index) -> Vec<FileEntry> {
    let mut out = Vec::new();
    for at in 0..index.files.len() {
        out.push(index.entry(at).unwrap());
    }
    out
}

pub fn entry(index: &Index, path: &str) -> FileEntry {
    match index.find(path) {
        Some(at) => index.entry(at).unwrap(),
        None => panic!("нет {path}: {:?}", paths(index)),
    }
}

/// xorshift64*: последовательность одна и та же при каждом запуске.
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 16
    }

    pub fn below(&mut self, limit: usize) -> usize {
        (self.next() % limit as u64) as usize
    }
}
