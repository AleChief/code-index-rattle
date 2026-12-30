//! Порт под тем же слоем, что ci_mcp (его модули подключены по пути), поверх индекса из вывода оригинала.
#[path = "../../../crates/ci_mcp/src/diagnostics.rs"]
mod diagnostics;
#[path = "../../../crates/ci_mcp/src/fields.rs"]
#[allow(dead_code)]
mod fields;
#[path = "../../../crates/ci_mcp/src/schema.rs"]
#[allow(dead_code)]
mod schema;
#[path = "../../../crates/ci_mcp/src/selector.rs"]
mod selector;
use ci_base::index::{Category, FileEntry, Index};
use ci_base::types::*;
use ci_json::Json;
use ci_tools::Repo;
use fields::{field, set, texts};
use selector::Selection;
use std::io::{BufRead, Write};

fn s(v: &Json, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}
fn o(v: &Json, k: &str) -> Option<String> {
    v.get(k).and_then(|x| x.as_str()).map(|x| x.to_string())
}
fn n(v: &Json, k: &str) -> i64 {
    v.get(k).and_then(|x| x.as_i64()).unwrap_or(0)
}
fn u(v: &Json, k: &str) -> usize {
    n(v, k) as usize
}
fn b(v: &Json, k: &str) -> bool {
    matches!(v.get(k), Some(Json::Bool(true)) | Some(Json::Int(1)))
}
fn a<'x>(v: &'x Json, k: &str) -> &'x [Json] {
    match v.get(k) {
        Some(Json::Array(x)) => x,
        _ => &[],
    }
}

pub fn load(path: &str) -> Repo {
    let doc = Json::parse(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut files = Vec::new();
    for f in a(&doc, "files") {
        let mut p = ParseResult {
            lines_total: u(f, "lines_total"),
            ..Default::default()
        };
        for x in a(f, "functions") {
            p.functions.push(ParsedFunction {
                name: s(x, "name"),
                qualified_name: o(x, "qualified_name"),
                line_start: u(x, "line_start"),
                line_end: u(x, "line_end"),
                args: o(x, "args"),
                return_type: o(x, "return_type"),
                docstring: o(x, "docstring"),
                body: s(x, "body"),
                is_async: b(x, "is_async"),
                node_hash: s(x, "node_hash"),
                override_type: o(x, "override_type"),
                override_target: o(x, "override_target"),
            });
        }
        for x in a(f, "classes") {
            p.classes.push(ParsedClass {
                name: s(x, "name"),
                line_start: u(x, "line_start"),
                line_end: u(x, "line_end"),
                bases: o(x, "bases"),
                docstring: o(x, "docstring"),
                body: s(x, "body"),
                node_hash: s(x, "node_hash"),
            });
        }
        for x in a(f, "imports") {
            p.imports.push(ParsedImport {
                module: o(x, "module"),
                name: o(x, "name"),
                alias: o(x, "alias"),
                line: u(x, "line"),
                kind: s(x, "kind"),
            });
        }
        for x in a(f, "calls") {
            p.calls.push(ParsedCall {
                caller: s(x, "caller"),
                callee: s(x, "callee"),
                line: u(x, "line"),
            });
        }
        for x in a(f, "variables") {
            p.variables.push(ParsedVariable {
                name: s(x, "name"),
                value: o(x, "value"),
                line: u(x, "line"),
            });
        }
        if let Some(x) = a(f, "issues").first() {
            let missing = Json::parse(&s(x, "missing_json")).unwrap();
            p.incomplete = Some(ParseIncomplete {
                reason: s(x, "reason"),
                line: x.get("line").and_then(|x| x.as_i64()).map(|x| x as usize),
                missing: missing
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|x| x.as_str().unwrap().to_string())
                    .collect(),
            });
        }
        files.push(FileEntry {
            path: s(f, "path"),
            language: s(f, "language"),
            category: if s(f, "category") == "code" {
                Category::Code
            } else {
                Category::Text
            },
            also_text: b(f, "also_text"),
            content_hash: s(f, "content_hash"),
            size: n(f, "size"),
            mtime: n(f, "mtime"),
            indexed_at: s(f, "indexed_at"),
            lines_total: u(f, "lines_total"),
            oversize: b(f, "oversize"),
            content: s(f, "content"),
            parsed: p,
        });
    }
    Repo {
        alias: s(&doc, "alias"),
        index: std::sync::Arc::new(Index::build(s(&doc, "root"), files)),
    }
}

struct Err {
    message: String,
    data: Option<Json>,
}
fn bad(m: String) -> Err {
    Err {
        message: m,
        data: None,
    }
}

fn blank(v: Option<&Json>) -> bool {
    match v {
        None | Some(Json::Null) => true,
        Some(Json::String(t)) => t.trim().is_empty(),
        _ => false,
    }
}

/// Повторяет ci_mcp::tools::Tools::call.
fn call(repos: &[Repo], name: &str, arguments: Option<&Json>) -> Result<Json, Err> {
    let mut aliases: Vec<String> = repos.iter().map(|r| r.alias.clone()).collect();
    aliases.sort();
    let default = if aliases.len() == 1 {
        Some(aliases[0].clone())
    } else {
        None
    };
    let spec = ci_tools::specs().into_iter().find(|t| t.name == name);
    let mut found = diagnostics::Diagnostics::default();
    let mut needs = false;
    if let Some(t) = &spec {
        found = diagnostics::inspect(name, schema::allowed_params(t).as_ref(), arguments);
        needs = schema::needs_repo(&t.input_schema);
    }
    let mut args = arguments.cloned().unwrap_or(Json::Object(vec![]));
    if let Some(p) = schema::mass_mode_param(name) {
        if args.get(p).is_some_and(|v| !v.is_null()) {
            return Err(bad(format!(
                "массовый режим ('{p}') для tool '{name}' выключен — добавьте его в [mcp].mass_mode_tools (daemon.toml) либо передайте одиночный параметр"
            )));
        }
    }
    if !schema::is_multi_repo(name) && args.get("repos").is_some() {
        return Err(bad("repos не поддерживается этим инструментом".into()));
    }
    if name == "list_files"
        && !found.unknown.is_empty()
        && [
            "pattern",
            "glob",
            "path_glob",
            "path_prefix",
            "path",
            "language",
        ]
        .iter()
        .all(|k| blank(args.get(k)))
    {
        return Err(Err {
            message: format!(
                "Неизвестные параметры list_files: {}. Уточните фильтр. {}",
                found.unknown.join(", "),
                found.allowed_note()
            ),
            data: Some(Json::Object(vec![field(
                "unknown_params",
                texts(&found.unknown),
            )])),
        });
    }
    if schema::is_multi_repo(name) {
        let sel = selector::select(&args, &aliases).map_err(bad)?;
        if let Selection::Many(_) = sel {
            selector::check_limits(name, &args).map_err(bad)?;
            needs = false;
        }
        selector::apply(&mut args, sel);
    }
    if needs
        && match args.get("repo") {
            None | Some(Json::Null) => true,
            Some(Json::String(t)) => t.is_empty(),
            _ => false,
        }
    {
        match &default {
            Some(d) => set(&mut args, "repo", Json::text(d)),
            None => {
                return Err(bad(format!(
                    "не передан параметр 'repo'. Доступные: {}. Укажите один из них либо задайте [mcp].default_repo в daemon.toml",
                    schema::format_repo_list(&aliases)
                )));
            }
        }
    }
    if spec.is_none() {
        return Err(bad("tool not found".into()));
    }
    let r = ci_tools::call(repos, name, &args);
    let out = |text: String, st: Option<Json>, e: bool| {
        Json::Object(vec![
            field("text", Json::String(text)),
            field("structured", st.unwrap_or(Json::Null)),
            field("isError", Json::Bool(e)),
        ])
    };
    let many = args.get("repos").is_some();
    if r.is_error {
        if many {
            return Err(bad(r.text));
        }
        return Ok(match found.explain(&r.text) {
            Some((t, d)) => out(t, Some(d), true),
            None => out(r.text, None, true),
        });
    }
    let known = match args.get("repo") {
        Some(Json::String(x)) => aliases.contains(x),
        _ => true,
    };
    let plain = name == "health" || name == "get_stats" || !known;
    if plain && found.is_empty() {
        return Ok(out(r.text, None, false));
    }
    let mut payload = match Json::parse(&r.text) {
        Ok(p) => p,
        Err(_) => return Ok(out(r.text, None, false)),
    };
    found.annotate(&mut payload);
    payload.sort_keys();
    if many && !found.is_empty() {
        let asked = args
            .get("max_response_bytes")
            .and_then(|v| v.as_i64())
            .and_then(|v| usize::try_from(v).ok());
        ci_tools::fit_many(
            &mut payload,
            name,
            ci_tools::Limits::standard().for_request(asked),
        )
        .map_err(bad)?;
    }
    Ok(out(
        payload.to_text(),
        if plain { None } else { Some(payload) },
        false,
    ))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args[1] == "specs" {
        // Как tools/list: алиасы аргументами
        let al: Vec<String> = args[2..].to_vec();
        let d = if al.len() == 1 {
            Some(al[0].as_str())
        } else {
            None
        };
        let v = ci_tools::specs()
            .iter()
            .map(|t| schema::listed(t, &al, d, false))
            .collect();
        println!("{}", Json::Array(v).to_text());
        return;
    }
    let repos: Vec<Repo> = args[1..].iter().map(|p| load(p)).collect();
    let stdin = std::io::stdin();
    let out = std::io::stdout();
    let mut out = out.lock();
    for line in stdin.lock().lines() {
        let q = Json::parse(&line.unwrap()).unwrap();
        let t = std::time::Instant::now();
        let r = call(
            &repos,
            q.get("tool").unwrap().as_str().unwrap(),
            q.get("args"),
        );
        let ms = t.elapsed().as_millis() as i64;
        let v = match r {
            Ok(v) => Json::Object(vec![field("ok", v), field("ms", Json::Int(ms))]),
            Err(e) => Json::Object(vec![field(
                "error",
                Json::Object(vec![
                    field("message", Json::String(e.message)),
                    field("data", e.data.unwrap_or(Json::Null)),
                ]),
            )]),
        };
        writeln!(out, "{}", v.to_text()).unwrap();
        out.flush().unwrap();
    }
}
