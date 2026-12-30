//! `health` и `get_stats`: что с сервером, демоном и папками на самом деле.

use crate::ORIGINAL_VERSION;
use crate::fields::{field, remove, set, set_field, texts};
use crate::repos::{Repo, Snapshot, Step};
use crate::settings::Peer;
use crate::tools::{Entry, Tools};
use ci_base::index::Index;
use ci_base::paths::{INDEX_FILE, data_file};
use ci_daemon::client::{runtime_info, unavailable_hint};
use ci_daemon::extra::Extra;
use ci_daemon::ipc::{Health, PathInfo, PathStatus};
use ci_index::file_list;
use ci_json::Json;
use ci_tools::Source;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Instant;

/// Дословно из оригинала: клиенты узнают отказ по этому тексту.
const ALIASES_NOTE: &str = "Список алиасов зависит от того, как запущен serve. Без serve.toml: \
    измените --path alias=dir или [[paths]] в файле из --config и перезапустите serve, адреса \
    /reload у него в этом режиме нет. С serve.toml (федеративный HTTP-режим): для нового \
    локального алиаса добавьте [[paths]] и в daemon.toml (путь), и в serve.toml (алиас и IP), \
    serve перечитает их сам; если изменения не видны, вызовите POST /reload на HTTP-порту serve. \
    POST /reload на порту демона перечитывает его конфигурацию и не обновляет список алиасов \
    serve.";
const OWN_NOTE: &str = "Без демона сервер сам обновляет индексы папок, о которых его спрашивают.";

/// Отказ инструмента 1С на репозитории другого языка. `None` — язык подходит или неизвестен.
pub fn other_language(repo: &Repo, tool: &str) -> Option<Json> {
    let language = repo.live().language?;
    if language == "bsl" {
        return None;
    }
    let alias = repo.alias.as_str();
    let message = format!(
        "{tool} работает только с репозиториями на языке bsl, а язык репозитория '{alias}' — \
         {language}"
    );
    Some(Json::Object(vec![field("error", Json::String(message))]))
}

pub fn unknown_repo(alias: &str, aliases: &[String]) -> Json {
    let message = format!("Неизвестный repo '{alias}'. Доступные: {aliases:?}. {ALIASES_NOTE}");
    Json::Object(vec![
        field("status", Json::text("unknown_repo")),
        field("message", Json::String(message)),
    ])
}

/// Состояние папки: у демона, а если ведёт её не он — у самого сервера.
fn status_of(repo: &Repo, daemon: &Option<Health>) -> PathInfo {
    if let Some(daemon) = daemon {
        for path in &daemon.paths {
            if path.path == repo.root {
                return PathInfo {
                    last_ready_at: None,
                    ..path.clone()
                };
            }
        }
    }
    repo.own_status()
}

/// Пуст ли индекс. Большой индекс ради этого не читается: хватает списка его файлов.
fn is_empty(repo: &Repo) -> Option<bool> {
    if let Some(snapshot) = repo.last() {
        return Some(snapshot.index.files.is_empty());
    }
    let file = format!("{}.files", data_file(repo.root.as_str(), INDEX_FILE));
    let size = std::fs::metadata(file).ok()?.len();
    Some(size == file_list::encode(&[]).len() as u64)
}

fn data_version() -> Json {
    let version = Json::Int(ci_tools::DATA_VERSION);
    Json::Object(vec![
        field("built", version.clone()),
        field("current", version),
        field("stale", Json::Bool(false)),
    ])
}

pub fn health(tools: &Tools, brief: bool) -> Json {
    let daemon = tools.watch().client().health().ok();
    let mut out = if brief {
        summary(tools, &daemon)
    } else {
        details(tools, &daemon)
    };
    out.sort_keys();
    out
}

/// Блок `mcp` ответа; `names` — алиасы для полного ответа.
fn server(tools: &Tools, names: Option<Json>) -> Json {
    let mut fields = vec![
        field("status", Json::text("ok")),
        field("version", Json::text(ORIGINAL_VERSION)),
    ];
    if let Some(names) = names {
        fields.push(field("repos", names));
    }
    if let Some(warning) = &tools.settings.warning {
        fields.push(field("config_warning", Json::text(warning.as_str())));
    }
    Json::Object(fields)
}

fn summary(tools: &Tools, daemon: &Option<Health>) -> Json {
    let mut counts: Vec<(String, Json)> = Vec::new();
    let mut empty = 0;
    let repos = tools.repos();
    for entry in repos.iter() {
        let status = match entry {
            Entry::Here(repo) => {
                let status = status_of(repo, daemon).status;
                if status == PathStatus::Ready && is_empty(repo) == Some(true) {
                    empty += 1;
                }
                status.as_str()
            }
            Entry::There(_) => "remote",
        };
        let mut before = 0;
        for (name, count) in &counts {
            if name.as_str() == status {
                before = count.as_i64().unwrap_or(0);
            }
        }
        set_field(&mut counts, status, Json::Int(before + 1));
    }
    let state = if daemon.is_some() {
        "online"
    } else {
        "offline"
    };
    Json::Object(vec![
        field("mcp", server(tools, None)),
        field(
            "daemon",
            Json::Object(vec![field("status", Json::text(state))]),
        ),
        field(
            "repos_summary",
            Json::Object(vec![
                field("total", Json::Int(repos.len() as i64)),
                field("by_status", Json::Object(counts)),
                field("empty", Json::Int(empty)),
            ]),
        ),
    ])
}

fn details(tools: &Tools, daemon: &Option<Health>) -> Json {
    let mut rows = Vec::new();
    let mut names = Vec::new();
    for entry in tools.repos().iter() {
        names.push(entry.alias().to_string());
        let repo = match entry {
            Entry::Here(repo) => repo,
            Entry::There(peer) => {
                // Другую машину сводка не опрашивает.
                rows.push(Json::Object(vec![
                    field("repo", Json::text(peer.alias.as_str())),
                    field("ip", Json::text(peer.ip.as_str())),
                    field("kind", Json::text("remote")),
                ]));
                continue;
            }
        };
        let mut row = vec![
            field("repo", Json::text(repo.alias.as_str())),
            field("root_path", Json::text(repo.root.as_str())),
            field("path_status", status_of(repo, daemon).to_json()),
        ];
        if let Some(is_empty) = is_empty(repo) {
            row.push(field("data_version", data_version()));
            row.push(field("empty", Json::Bool(is_empty)));
        }
        rows.push(Json::Object(row));
    }
    let daemon = match runtime_info() {
        Some(_) if daemon.is_some() => Json::Object(vec![field("status", Json::text("online"))]),
        _ => Json::Object(vec![
            field("status", Json::text("offline")),
            field(
                "message",
                Json::String(format!("{OWN_NOTE} {}", unavailable_hint())),
            ),
        ]),
    };
    Json::Object(vec![
        field("mcp", server(tools, Some(texts(names.as_slice())))),
        field("daemon", daemon),
        field("repos", Json::Array(rows)),
        field("config_reload", tools.reloaded()),
        field("aliases_note", Json::text(ALIASES_NOTE)),
    ])
}

/// Ответ `ci_tools` на `get_stats` о снимке.
fn counted(repo: &Repo, snapshot: &Snapshot) -> Json {
    let live = repo.live();
    let bound = snapshot
        .extra
        .bindings(repo.alias.as_str(), &snapshot.index);
    let source = Source {
        alias: repo.alias.as_str(),
        index: &snapshot.index,
        bindings: bound.get(),
        language: live.language.as_deref(),
    };
    let arguments = Json::Object(vec![field("repo", Json::text(repo.alias.as_str()))]);
    let limits = ci_tools::Limits::standard();
    let reply = ci_tools::call_sources(&[source], "get_stats", &arguments, &limits);
    match Json::parse(reply.text.as_str()) {
        Ok(value) => value,
        Err(_) => Json::Object(Vec::new()),
    }
}

/// Статистика одного репозитория. Отвечает и по папке, которая ещё не готова, если индекс
/// у неё есть.
pub fn stats(tools: &Tools, repo: &Repo) -> Json {
    let asked = tools.ask(repo, Step::Text, Instant::now());
    let snapshot = match &asked {
        Ok(snapshot) => Some(snapshot.clone()),
        Err(_) => repo.last(),
    };
    let mut out = match &snapshot {
        Some(snapshot) => counted(repo, snapshot),
        None => {
            // Списки исключений от индекса не зависят.
            let mut empty = Index::default();
            empty.root = repo.root.clone();
            let mut out = counted(
                repo,
                &Snapshot {
                    index: Arc::new(empty),
                    extra: Arc::new(Extra::empty()),
                },
            );
            for name in ["db", "data_version", "empty"] {
                remove(&mut out, name);
            }
            let reason = match &asked {
                Err(answer) => answer.get("message").and_then(Json::as_str).unwrap_or(""),
                Ok(_) => "",
            };
            let message = format!("get_stats: {reason}");
            set(&mut out, "error", Json::String(message));
            out
        }
    };
    let daemon = match tools
        .watch()
        .status(repo.root.as_str(), std::time::Duration::ZERO)
    {
        Ok(info) => info.to_json(),
        Err(_) => Json::Null,
    };
    set(&mut out, "daemon", daemon);
    out.sort_keys();
    out
}

/// Свои репозитории по порядку; для другой машины, которая спросила обо всех.
pub fn own_stats(tools: &Tools) -> Json {
    let mut rows = Vec::new();
    for entry in tools.repos().iter() {
        if let Entry::Here(repo) = entry {
            rows.push(stats(tools, repo));
        }
    }
    let mut out = Json::Object(vec![field("repos", Json::Array(rows))]);
    out.sort_keys();
    out
}

pub fn all_stats(tools: &Arc<Tools>) -> Json {
    let repos = tools.repos();
    // Другие машины отвечают, пока считаются свои.
    let mut asked: Vec<(Arc<Peer>, Option<JoinHandle<Json>>)> = Vec::new();
    for entry in repos.iter() {
        if let Entry::There(peer) = entry {
            let (own, own_peer) = (tools.clone(), peer.clone());
            let thread = std::thread::Builder::new()
                .name("stats".to_string())
                .spawn(move || own.peers().stats(&own_peer))
                .ok();
            asked.push((peer.clone(), thread));
        }
    }
    let mut asked = asked.into_iter();
    let mut rows = Vec::new();
    for entry in repos.iter() {
        if let Entry::Here(repo) = entry {
            rows.push(stats(tools, repo));
            continue;
        }
        // Порядок тот же, в котором машины спрашивались.
        if let Some((peer, thread)) = asked.next() {
            rows.push(match thread.map(JoinHandle::join) {
                Some(Ok(row)) => row,
                _ => tools.peers().stats(&peer),
            });
        }
    }
    let limits = ci_tools::Limits::standard();
    let arguments = Json::Object(Vec::new());
    let reply = ci_tools::call_sources(&[], "get_stats", &arguments, &limits);
    let mut out = match Json::parse(reply.text.as_str()) {
        Ok(value) => value,
        Err(_) => Json::Object(Vec::new()),
    };
    set(&mut out, "repos", Json::Array(rows));
    out.sort_keys();
    out
}
