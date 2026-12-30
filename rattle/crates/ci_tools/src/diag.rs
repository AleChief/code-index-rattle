//! Состояние сервера и репозиториев: `health` и `get_stats`.

use crate::json::{count, object, texts};
use crate::view;
use ci_base::index::Index;
use ci_json::Json;

/// Версия оригинала, поведение которого повторяет порт.
pub const VERSION: &str = "1.29.1";
/// Версия данных индекса у оригинала.
pub const DATA_VERSION: i64 = 28;

const ALIASES_NOTE: &str = "Список алиасов зависит от того, как запущен serve. Без serve.toml: измените --path alias=dir или [[paths]] в файле из --config и перезапустите serve, адреса /reload у него в этом режиме нет. С serve.toml (федеративный HTTP-режим): для нового локального алиаса добавьте [[paths]] и в daemon.toml (путь), и в serve.toml (алиас и IP), serve перечитает их сам; если изменения не видны, вызовите POST /reload на HTTP-порту serve. POST /reload на порту демона перечитывает его конфигурацию и не обновляет список алиасов serve.";

const EXCLUDE_NOTE: &str = "Список собран из встроенного набора и .code-index/config.json на диске сейчас; работающий воркер демона применил конфигурацию, прочитанную при его старте, поэтому после правки config.json вызовите 'code-index daemon reload'.";

/// Каталоги, которые не индексируются никогда.
const EXCLUDE_DIRS: [&str; 19] = [
    "node_modules",
    ".venv",
    "__pycache__",
    ".git",
    ".code-index",
    "target",
    ".mypy_cache",
    ".pytest_cache",
    ".tox",
    "dist",
    "build",
    "obj",
    "out",
    "publish",
    ".vs",
    ".worktrees",
    "venv",
    "env",
    ".env",
];

/// Репозиторий и его алиас.
pub struct Named<'a> {
    pub alias: &'a str,
    pub index: &'a Index,
}

/// Текст отказа для незнакомого алиаса.
pub fn unknown_repo_message(alias: &str, known: &[String]) -> String {
    format!("Неизвестный repo '{alias}'. Доступные: {known:?}. {ALIASES_NOTE}")
}

/// Ответ на незнакомый алиас. Порядок полей — как у структуры оригинала.
pub fn unknown_repo(alias: &str, known: &[String]) -> Json {
    object(vec![
        ("status", Json::text("unknown_repo")),
        ("message", Json::String(unknown_repo_message(alias, known))),
    ])
}

fn data_version() -> Json {
    object(vec![
        ("built", Json::Int(DATA_VERSION)),
        ("current", Json::Int(DATA_VERSION)),
        ("stale", Json::Bool(false)),
    ])
}

fn ready(root: &str) -> Json {
    object(vec![
        ("path", Json::text(root)),
        ("status", Json::text("ready")),
    ])
}

/// Репозитории по алфавиту алиасов.
fn in_order<'a>(repos: &'a [Named<'a>]) -> Vec<&'a Named<'a>> {
    let mut out = Vec::new();
    for repo in repos {
        out.push(repo);
    }
    out.sort_by(|a, b| a.alias.cmp(b.alias));
    out
}

pub fn health(repos: &[Named<'_>], brief: bool) -> Json {
    let daemon = object(vec![("status", Json::text("online"))]);
    let repos = in_order(repos);
    if brief {
        let mut empty = 0;
        for repo in &repos {
            if repo.index.files.is_empty() {
                empty += 1;
            }
        }
        let mut statuses = Vec::new();
        if !repos.is_empty() {
            statuses.push(("ready", count(repos.len())));
        }
        return object(vec![
            (
                "mcp",
                object(vec![
                    ("status", Json::text("ok")),
                    ("version", Json::text(VERSION)),
                ]),
            ),
            ("daemon", daemon),
            (
                "repos_summary",
                object(vec![
                    ("total", count(repos.len())),
                    ("by_status", object(statuses)),
                    ("empty", count(empty)),
                ]),
            ),
        ]);
    }
    let mut names = Vec::new();
    let mut list = Vec::new();
    for repo in &repos {
        let root = repo.index.root.as_str();
        names.push(repo.alias.to_string());
        list.push(object(vec![
            ("repo", Json::text(repo.alias)),
            ("root_path", Json::text(root)),
            ("path_status", ready(root)),
            ("data_version", data_version()),
            ("empty", Json::Bool(repo.index.files.is_empty())),
        ]));
    }
    object(vec![
        (
            "mcp",
            object(vec![
                ("status", Json::text("ok")),
                ("version", Json::text(VERSION)),
                ("repos", texts(&names)),
            ]),
        ),
        ("daemon", daemon),
        ("config_reload", Json::Null),
        ("aliases_note", Json::text(ALIASES_NOTE)),
        ("repos", Json::Array(list)),
    ])
}

/// Число строк в каждой таблице оригинала.
fn totals(index: &Index) -> Json {
    let mut functions = 0;
    let mut classes = 0;
    let mut imports = 0;
    let mut calls = 0;
    let mut variables = 0;
    let mut texts = 0;
    let mut lossy = 0;
    for entry in &index.files {
        functions += entry.functions;
        classes += entry.classes;
        imports += entry.imports;
        calls += entry.calls;
        variables += entry.variables;
        if entry.is_text() {
            texts += 1;
        }
        if entry.marks.is_lossy {
            lossy += 1;
        }
    }
    let mut out = vec![
        ("total_files", count(index.files.len())),
        ("total_functions", count(functions)),
        ("total_classes", count(classes)),
        ("total_imports", count(imports)),
        ("total_calls", count(calls)),
        ("total_variables", count(variables)),
        ("total_text_files", count(texts)),
    ];
    if lossy > 0 {
        out.push(("files_not_utf8", count(lossy)));
    }
    object(out)
}

fn exclude_dirs(own: &[String]) -> Json {
    let mut out = Vec::new();
    for dir in EXCLUDE_DIRS {
        out.push(dir.to_string());
    }
    for dir in own {
        if !out.contains(dir) {
            out.push(dir.clone());
        }
    }
    texts(&out)
}

fn stats_of(repo: &Named<'_>) -> Json {
    let root = repo.index.root.as_str();
    object(vec![
        ("repo", Json::text(repo.alias)),
        ("path", Json::text(root)),
        ("daemon", ready(root)),
        ("db", totals(repo.index)),
        ("data_version", data_version()),
        ("empty", Json::Bool(repo.index.files.is_empty())),
        ("exclude_dirs", exclude_dirs(&view::own_exclude_dirs(root))),
        ("exclude_dirs_note", Json::text(EXCLUDE_NOTE)),
    ])
}

/// Статистика одного репозитория или всех, если алиас не задан.
pub fn get_stats(repos: &[Named<'_>], alias: Option<&str>) -> Json {
    if let Some(alias) = alias {
        for repo in repos {
            if repo.alias == alias {
                return stats_of(repo);
            }
        }
        let mut known = Vec::new();
        for repo in in_order(repos) {
            known.push(repo.alias.to_string());
        }
        return unknown_repo(alias, &known);
    }
    let mut list = Vec::new();
    for repo in in_order(repos) {
        list.push(stats_of(repo));
    }
    object(vec![
        ("repos", Json::Array(list)),
        ("exclude_dirs", exclude_dirs(&[])),
    ])
}
