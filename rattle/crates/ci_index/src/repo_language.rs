//! Преобладающий язык папки. Соответствует `daemon_core/language_detect.rs`.

use crate::kinds;
use std::path::{Path, PathBuf};

/// Больше файлов известных расширений для прикидки не смотрим.
const SAMPLE: usize = 4000;

/// При равенстве побеждает первый по этому списку. В оригинале — случайный:
/// там перебирается `HashMap`.
const VOTERS: [&str; 13] = [
    "python",
    "rust",
    "go",
    "java",
    "javascript",
    "typescript",
    "bsl",
    "php",
    "c",
    "cpp",
    "csharp",
    "ruby",
    "swift",
];

/// Сначала сигнальные файлы в корне, затем подсчёт расширений.
pub fn detect_language(root: &str) -> Option<&'static str> {
    let has = |name: &str| Path::new(root).join(name).is_file();
    if has("Configuration.xml") {
        return Some("bsl");
    }
    if has("Cargo.toml") {
        return Some("rust");
    }
    if has("pyproject.toml") || has("setup.py") {
        return Some("python");
    }
    if has("go.mod") {
        return Some("go");
    }
    if has("pom.xml") || has("build.gradle") || has("build.gradle.kts") {
        return Some("java");
    }
    if has("package.json") {
        return Some(if has("tsconfig.json") {
            "typescript"
        } else {
            "javascript"
        });
    }
    by_majority(root)
}

/// Обход в ширину; каталоги с точки и служебные не голосуют. `.h` тоже: он
/// общий для C и C++.
fn by_majority(root: &str) -> Option<&'static str> {
    let mut counts = [0usize; 13];
    let mut counted = 0;
    let mut queue: Vec<PathBuf> = vec![PathBuf::from(root)];
    let mut next = 0;
    while next < queue.len() && counted < SAMPLE {
        let (dirs, names) = list(&queue[next]);
        next += 1;
        for dir in dirs {
            queue.push(dir);
        }
        for name in &names {
            if counted >= SAMPLE {
                break;
            }
            if let Some(at) = vote(name.as_str()) {
                counts[at] += 1;
                counted += 1;
            }
        }
    }
    let mut best = 0;
    let mut at = 1;
    while at < VOTERS.len() {
        if counts[at] > counts[best] {
            best = at;
        }
        at += 1;
    }
    if counts[best] == 0 {
        None
    } else {
        Some(VOTERS[best])
    }
}

fn vote(name: &str) -> Option<usize> {
    let language = match kinds::categorize(name, &[]) {
        kinds::Kind::Code(language) => language,
        _ => return None,
    };
    if kinds::extension(name) == "h" {
        return None;
    }
    let mut at = 0;
    while at < VOTERS.len() {
        if VOTERS[at] == language {
            return Some(at);
        }
        at += 1;
    }
    None
}

/// Подкаталоги и имена файлов одного каталога, по алфавиту. Нечитаемый каталог пуст.
fn list(dir: &Path) -> (Vec<PathBuf>, Vec<String>) {
    let mut dirs = Vec::new();
    let mut names = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(_) => continue,
            };
            let raw = entry.file_name();
            let name = raw.to_string_lossy().into_owned();
            let is_dir = match entry.file_type() {
                Ok(kind) => kind.is_dir(),
                Err(_) => false,
            };
            if !is_dir {
                names.push(name);
            } else if raw.to_str().is_some()
                && !name.starts_with('.')
                && !kinds::is_excluded_dir(name.as_str(), &[])
            {
                dirs.push(entry.path());
            }
        }
    }
    dirs.sort();
    names.sort();
    (dirs, names)
}
