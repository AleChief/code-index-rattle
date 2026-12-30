//! Выборочное рабочее дерево (`git sparse-checkout`): какие файлы git кладёт на диск.
//!
//! Правила — как в `.gitignore`: действует последнее подошедшее. Файл, к которому не
//! подошло ни одно, решается так же, как его папка.

use ci_git::repo::Repo;
use ci_git::wildmatch::{PATHNAME, wildmatch};
use std::collections::BTreeMap;

struct Rule {
    pattern: Vec<u8>,
    is_negative: bool,
    folder_only: bool,
    /// Образец без косой черты сравнивается только с именем.
    name_only: bool,
}

pub struct Sparse {
    rules: Vec<Rule>,
    folders: BTreeMap<Vec<u8>, bool>,
}

/// Файл правил исходного рабочего дерева.
pub fn file(repo: &Repo) -> String {
    format!("{}/info/sparse-checkout", repo.git_dir)
}

/// `None` — на диске лежат все файлы.
pub fn of(repo: &Repo) -> Option<Sparse> {
    if repo.config.flag("core.sparsecheckout") != Some(true) {
        return None;
    }
    let raw = std::fs::read(file(repo)).ok()?;
    let mut rules = Vec::new();
    for line in raw.split(|byte: &u8| *byte == b'\n') {
        if let Some(rule) = rule(line) {
            rules.push(rule);
        }
    }
    Some(Sparse {
        rules,
        folders: BTreeMap::new(),
    })
}

fn rule(line: &[u8]) -> Option<Rule> {
    let mut line = line.strip_suffix(b"\r").unwrap_or(line);
    if line.is_empty() || line[0] == b'#' {
        return None;
    }
    // Пробелы в конце строки не значат ничего, если не экранированы.
    while line.ends_with(b" ") && !line.ends_with(b"\\ ") {
        line = &line[..line.len() - 1];
    }
    let is_negative = line.first() == Some(&b'!');
    if is_negative {
        line = &line[1..];
    }
    let folder_only = line.ends_with(b"/");
    if folder_only {
        line = &line[..line.len() - 1];
    }
    let name_only = !line.contains(&b'/');
    let pattern = line.strip_prefix(b"/").unwrap_or(line).to_vec();
    Some(Rule {
        pattern,
        is_negative,
        folder_only,
        name_only,
    })
}

impl Sparse {
    /// `None` — ни одно правило не подошло.
    fn verdict(&self, path: &[u8], is_folder: bool) -> Option<bool> {
        let name = match path.iter().rposition(|byte: &u8| *byte == b'/') {
            Some(at) => &path[at + 1..],
            None => path,
        };
        for rule in self.rules.iter().rev() {
            if rule.folder_only && !is_folder {
                continue;
            }
            let is_match = if rule.name_only {
                wildmatch(&rule.pattern, name, 0)
            } else {
                wildmatch(&rule.pattern, path, PATHNAME)
            };
            if is_match {
                return Some(!rule.is_negative);
            }
        }
        None
    }

    fn folder(&mut self, path: &[u8]) -> bool {
        if let Some(known) = self.folders.get(path) {
            return *known;
        }
        let verdict = match self.verdict(path, true) {
            Some(verdict) => verdict,
            None => self.parent(path),
        };
        self.folders.insert(path.to_vec(), verdict);
        verdict
    }

    fn parent(&mut self, path: &[u8]) -> bool {
        match path.iter().rposition(|byte: &u8| *byte == b'/') {
            Some(at) => self.folder(&path[..at]),
            None => false,
        }
    }

    /// Лежит ли файл на диске.
    pub fn includes(&mut self, path: &[u8]) -> bool {
        match self.verdict(path, false) {
            Some(verdict) => verdict,
            None => self.parent(path),
        }
    }
}
