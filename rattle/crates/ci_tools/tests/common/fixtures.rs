//! Индексы, выгруженные из базы оригинала (`compare/ci_tools/fixture.py`).
#![allow(dead_code)]

use ci_base::index::{Category, FileEntry, Index};
use ci_base::marks::Marks;
use ci_base::types::*;
use ci_json::Json;
use ci_tools::Repo;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

pub fn read(name: &str) -> String {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/");
    std::fs::read_to_string(format!("{folder}{name}")).unwrap()
}

fn maybe(row: &Json, key: &str) -> Option<String> {
    row.get(key).and_then(|v| v.as_str()).map(|v| v.to_string())
}

fn text(row: &Json, key: &str) -> String {
    maybe(row, key).unwrap_or_default()
}

fn int(row: &Json, key: &str) -> i64 {
    row.get(key).and_then(|v| v.as_i64()).unwrap_or(0)
}

fn size(row: &Json, key: &str) -> usize {
    int(row, key) as usize
}

/// В базе признаки хранятся числами, в выгрузке — логическими значениями.
fn flag(row: &Json, key: &str) -> bool {
    row.get(key) == Some(&Json::Bool(true)) || int(row, key) == 1
}

fn rows<'a>(row: &'a Json, key: &str) -> &'a [Json] {
    match row.get(key) {
        Some(Json::Array(items)) => items.as_slice(),
        _ => &[],
    }
}

fn parsed(file: &Json) -> ParseResult {
    let mut out = ParseResult {
        lines_total: size(file, "lines_total"),
        ..ParseResult::default()
    };
    for row in rows(file, "functions") {
        out.functions.push(ParsedFunction {
            name: text(row, "name"),
            qualified_name: maybe(row, "qualified_name"),
            line_start: size(row, "line_start"),
            line_end: size(row, "line_end"),
            args: maybe(row, "args"),
            return_type: maybe(row, "return_type"),
            docstring: maybe(row, "docstring"),
            body: text(row, "body"),
            is_async: flag(row, "is_async"),
            node_hash: text(row, "node_hash"),
            override_type: maybe(row, "override_type"),
            override_target: maybe(row, "override_target"),
        });
    }
    for row in rows(file, "classes") {
        out.classes.push(ParsedClass {
            name: text(row, "name"),
            line_start: size(row, "line_start"),
            line_end: size(row, "line_end"),
            bases: maybe(row, "bases"),
            docstring: maybe(row, "docstring"),
            body: text(row, "body"),
            node_hash: text(row, "node_hash"),
        });
    }
    for row in rows(file, "imports") {
        out.imports.push(ParsedImport {
            module: maybe(row, "module"),
            name: maybe(row, "name"),
            alias: maybe(row, "alias"),
            line: size(row, "line"),
            kind: text(row, "kind"),
        });
    }
    for row in rows(file, "calls") {
        out.calls.push(ParsedCall {
            caller: text(row, "caller"),
            callee: text(row, "callee"),
            line: size(row, "line"),
        });
    }
    for row in rows(file, "variables") {
        out.variables.push(ParsedVariable {
            name: text(row, "name"),
            value: maybe(row, "value"),
            line: size(row, "line"),
        });
    }
    if let Some(issue) = rows(file, "issues").first() {
        let mut missing = Vec::new();
        for name in Json::parse(text(issue, "missing_json").as_str())
            .unwrap()
            .as_array()
            .unwrap()
        {
            missing.push(name.as_str().unwrap().to_string());
        }
        out.incomplete = Some(ParseIncomplete {
            reason: text(issue, "reason"),
            line: issue
                .get("line")
                .and_then(|v| v.as_i64())
                .map(|v| v as usize),
            missing,
        });
    }
    out
}

/// Кладёт файлы индекса на диск с тем же размером и временем: ответы сверяют их с индексом.
fn write_files(root: &str, files: &[FileEntry]) {
    for file in files {
        let path = Path::new(root).join(file.path.as_str());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // У файлов больше предела содержимого в индексе нет.
        let mut bytes = file.content.clone().into_bytes();
        bytes.resize(file.size as usize, b' ');
        std::fs::write(&path, bytes).unwrap();
        let time = UNIX_EPOCH + Duration::from_secs(file.mtime as u64);
        let handle = std::fs::File::options().write(true).open(&path).unwrap();
        handle.set_modified(time).unwrap();
    }
}

/// Индекс репозитория; `root` — папка, в которую лягут его файлы.
pub fn repo(alias: &str, root: &str) -> Repo {
    let doc = Json::parse(read(format!("{alias}.index.json").as_str()).as_str()).unwrap();
    let mut files = Vec::new();
    for file in rows(&doc, "files") {
        files.push(FileEntry {
            path: text(file, "path"),
            language: text(file, "language"),
            category: if text(file, "category") == "code" {
                Category::Code
            } else {
                Category::Text
            },
            also_text: flag(file, "also_text"),
            content_hash: text(file, "content_hash"),
            size: int(file, "size"),
            mtime: int(file, "mtime"),
            indexed_at: text(file, "indexed_at"),
            lines_total: size(file, "lines_total"),
            oversize: flag(file, "oversize"),
            content: text(file, "content"),
            marks: Marks {
                derived_line: size(file, "derived_line"),
                derived_phrase: "",
                is_lossy: flag(file, "is_lossy"),
            },
            parsed: parsed(file),
        });
    }
    let root = format!("{root}/{alias}");
    write_files(root.as_str(), &files);
    Repo {
        alias: alias.to_string(),
        index: Arc::new(Index::build(root, files)),
    }
}

/// Временная папка теста; удаляется вместе со значением.
pub struct Folder {
    pub path: String,
}

impl Folder {
    pub fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("ci_tools-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Folder {
            path: path.to_str().unwrap().to_string(),
        }
    }

    pub fn repos(&self) -> Vec<Repo> {
        let root = self.path.as_str();
        vec![repo("mix", root), repo("onec", root), repo("mini", root)]
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.path.as_str());
    }
}
