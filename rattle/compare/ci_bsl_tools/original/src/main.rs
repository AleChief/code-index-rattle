//! Эталон для сверки: инструменты и привязки оригинала над готовым `index.db`.
//! Как собрать — в `compare.py`.
//!
//! `original specs` — описания; `original dump КОРЕНЬ` — таблицы строками JSON;
//! `original run КОРЕНЬ < вызовы.jsonl` — ответы.
use bsl_extension::BslLanguageProcessor;
use code_index_core::extension::{IndexTool, LanguageProcessor, ToolContext};
use code_index_core::storage::{Storage, StoragePool};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::Arc;

fn text(v: &Value, i: usize) -> String { v[i].as_str().unwrap_or("").to_string() }

fn records(storage: &Storage, list: Vec<code_index_core::storage::models::CallRecord>) -> Value {
    Value::Array(list.into_iter().map(|c| json!({
        "path": storage.get_path_by_file_id(c.file_id).ok().flatten(),
        "caller": c.caller, "callee": c.callee, "line": c.line})).collect())
}

fn binding(p: &BslLanguageProcessor, s: &Storage, kind: &str, a: &Value) -> Value {
    match kind {
        "declarative_callers" => {
            let mut v = p.declarative_callers(s, &text(a, 0));
            p.add_event_xml(s, &mut v);
            json!(v)
        }
        "function_overrides" => json!(p.function_overrides(s, &text(a, 0), &text(a, 1))),
        "indexed_entry_points" => json!(p.indexed_entry_points(s, &text(a, 0), &text(a, 1))),
        "indirect_call_hint" => json!(p.indirect_call_hint(s, &text(a, 0))),
        "qualified_callers" => records(s, p.qualified_callers(s, &text(a, 0))),
        "callers_of_definition" => records(s, p.callers_of_definition(s, &text(a, 0), &text(a, 1))),
        "bindings_of_definition" => json!(p.bindings_of_definition(s, &text(a, 0), &text(a, 1))),
        "resolved_callers" => {
            let end = text(a, 1);
            let accept = move |path: &str| end.is_empty() || path.contains(end.as_str());
            match p.resolved_callers(s, &text(a, 0), &accept) {
                Ok(found) => records(s, found),
                Err(error) => json!(error.to_string()),
            }
        }
        "bound_callees" => {
            let mut rows: Vec<_> = p.bound_callees(s, &text(a, 0), &text(a, 1)).into_iter().collect();
            rows.sort();
            json!(rows)
        }
        _ => Value::Null,
    }
}

fn cell(value: rusqlite::types::ValueRef) -> Value {
    use rusqlite::types::ValueRef;
    match value {
        ValueRef::Integer(number) => json!(number),
        ValueRef::Real(number) => json!(number),
        ValueRef::Text(text) => json!(String::from_utf8_lossy(text)),
        _ => Value::Null,
    }
}

/// Таблицы по порядку вставки, тексты файлов распакованы.
fn dump(storage: &Storage) {
    let conn = storage.conn();
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    let mut names: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE '%fts%' AND name NOT LIKE 'sqlite_%' ORDER BY name")
        .unwrap().query_map([], |r| r.get(0)).unwrap().map(|n| n.unwrap()).collect();
    names.sort_by_key(|name| name != "files");
    for name in names {
        let mut stmt = conn.prepare(&format!("SELECT * FROM {name} ORDER BY rowid")).or_else(|_| conn.prepare(&format!("SELECT * FROM {name}"))).unwrap();
        let columns: Vec<String> = stmt.column_names().into_iter().map(String::from).collect();
        writeln!(out, "{}", json!({"table": name, "columns": columns})).unwrap();
        let mut rows = stmt.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            let mut cells: Vec<Value> = Vec::new();
            for (at, column) in columns.iter().enumerate() {
                cells.push(match column.as_str() {
                    // Тела классов инструментам не нужны.
                    "body" if name != "functions" => Value::Null,
                    "content_blob" => {
                        let id: i64 = row.get(0).unwrap();
                        json!(match name.as_str() {
                            "file_contents" => storage.read_file_content(id).unwrap().and_then(|c| c.0),
                            _ => storage.read_text_content(id).unwrap(),
                        })
                    }
                    _ => cell(row.get_ref(at).unwrap()),
                });
            }
            writeln!(out, "{}", Value::Array(cells)).unwrap();
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let p = BslLanguageProcessor::default();
    let tools: Vec<Arc<dyn IndexTool>> = p.additional_tools();
    if args[1] == "specs" {
        let out: Vec<Value> = tools.iter().map(|t| json!({"name": t.name(), "description": t.description(), "input_schema": t.input_schema()})).collect();
        println!("{}", json!(out));
        return;
    }
    let root = PathBuf::from(&args[2]);
    let db = root.join(".code-index/index.db");
    if args[1] == "dump" {
        return dump(&Storage::open_file_readonly(&db).unwrap());
    }
    let pool: Arc<StoragePool> = StoragePool::single(Storage::open_file_readonly(&db).unwrap());
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    for line in std::io::stdin().lock().lines() {
        let q: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let kind = q["kind"].as_str().unwrap().to_string();
        let a = q["args"].clone();
        let started = std::time::Instant::now();
        let out = if let Some(k) = kind.strip_prefix("fn:") {
            let s = rt.block_on(pool.get()).unwrap();
            binding(&p, &s, k, &a)
        } else {
            let tool = tools.iter().find(|t| t.name() == kind).unwrap();
            rt.block_on(tool.execute(a, ToolContext { repo: "default", root_path: Some(&root), language: Some("bsl"), storage: &pool }))
        };
        println!("{}", serde_json::to_string(&json!({"ms": started.elapsed().as_millis() as u64, "out": out})).unwrap());
    }
}
