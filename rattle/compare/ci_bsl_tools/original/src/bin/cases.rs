//! Переснять ответы в `ci_bsl_tools/tests/fixtures`: базы и вызовы берутся оттуда, базы
//! пишутся в SQLite схемой оригинала, отвечает оригинал.
//!
//! `cases ПАПКА_FIXTURES` переписывает `cases.jsonl`. Функция `form_bindings_of_module` у
//! оригинала закрыта: в его копии перед сборкой нужно `pub(crate) fn` → `pub fn`.
use bsl_extension::{BslLanguageProcessor, declarative_bindings as declared, form_bindings};
use code_index_core::extension::{IndexTool, LanguageProcessor, ToolContext};
use code_index_core::storage::{Storage, StoragePool};
use rusqlite::types::Value as Cell;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

fn lines(path: &Path) -> Vec<Value> {
    let text = std::fs::read_to_string(path).unwrap();
    text.lines().map(|line| serde_json::from_str(line).unwrap()).collect()
}

fn cell(value: &Value) -> Cell {
    match value {
        Value::Null => Cell::Null,
        Value::Bool(on) => Cell::Integer(*on as i64),
        Value::Number(number) => match number.as_i64() {
            Some(int) => Cell::Integer(int),
            None => Cell::Real(number.as_f64().unwrap()),
        },
        Value::String(text) => Cell::Text(text.clone()),
        other => Cell::Text(other.to_string()),
    }
}

fn insert(storage: &Storage, name: &str, columns: &[String], row: &Value) {
    let row = row.as_array().unwrap();
    // Сжатые тексты пишет сам оригинал: вместе с ними он пополняет поиск.
    if name == "file_contents" || name == "text_contents" {
        let id = row[0].as_i64().unwrap();
        match row[1].as_str() {
            Some(text) if name == "file_contents" => {
                storage.upsert_file_content_blob(id, Some(&Storage::compress_content(text).unwrap())).unwrap()
            }
            Some(text) => {
                storage.insert_text_file_blob(id, &Storage::compress_content(text).unwrap(), text).unwrap()
            }
            None => storage.upsert_file_content_blob(id, None).unwrap(),
        }
        return;
    }
    let marks = vec!["?"; columns.len()].join(",");
    let sql = format!("INSERT INTO {name} ({}) VALUES ({marks})", columns.join(","));
    let cells: Vec<Cell> = row.iter().map(cell).collect();
    if let Err(error) = storage.conn().execute(&sql, rusqlite::params_from_iter(cells)) {
        panic!("{name}: {error}: {row:?}");
    }
}

fn build(database: &Value, root: &Path) {
    std::fs::create_dir_all(root.join(".code-index")).unwrap();
    let storage = Storage::open_file(&root.join(".code-index/index.db")).unwrap();
    storage.apply_schema_extensions(BslLanguageProcessor::default().schema_extensions()).unwrap();
    storage.conn().execute_batch("PRAGMA foreign_keys=OFF; BEGIN").unwrap();
    let tables = database["tables"].as_object().unwrap();
    for first in [true, false] {
        for (name, table) in tables {
            if (name == "files") != first {
                continue;
            }
            let columns: Vec<String> = table["columns"].as_array().unwrap().iter()
                .map(|column| column.as_str().unwrap().to_string()).collect();
            for row in table["rows"].as_array().unwrap() {
                let repeat = table["repeat"].as_i64();
                for n in 0..repeat.unwrap_or(1) {
                    let row = row.to_string().replace("{n}", &n.to_string());
                    let mut row: Value = serde_json::from_str(&row).unwrap();
                    // Номер у повторов свой, его даёт база.
                    if repeat.is_some() && columns[0] == "id" {
                        row[0] = Value::Null;
                    }
                    insert(&storage, name, &columns, &row);
                }
            }
        }
    }
    storage.conn().execute_batch("COMMIT").unwrap();
    storage.set_data_version(Storage::INDEX_DATA_VERSION).unwrap();
    for (path, file) in database["disk"].as_object().into_iter().flatten() {
        let full = root.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(&full, file["text"].as_str().unwrap()).unwrap();
        let time = UNIX_EPOCH + Duration::from_secs(file["mtime"].as_u64().unwrap());
        std::fs::File::options().write(true).open(&full).unwrap().set_modified(time).unwrap();
    }
}

fn binding(p: &BslLanguageProcessor, s: &Storage, kind: &str, a: &Value) -> Value {
    let text = |key: &str| a[key].as_str().unwrap_or("").to_string();
    let (name, path) = (text("name"), text("path"));
    match kind {
        "declarative_bindings" => json!(declared::declarative_bindings(s, &name)),
        "scheduled_job_bindings" => json!(declared::scheduled_job_bindings(s, &path, &name)),
        "form_bindings" => json!(form_bindings::form_bindings(s, &name)),
        "form_bindings_of_module" => json!(form_bindings::form_bindings_of_module(s, &name, &path)),
        "function_overrides" => json!(p.function_overrides(s, &name, &path)),
        "bindings_of_definition" => json!(p.bindings_of_definition(s, &name, &path)),
        "qualified_callers" => json!(p.qualified_callers(s, &name)),
        "callers_of_definition" => json!(p.callers_of_definition(s, &name, &path)),
        "resolved_callers" => {
            let accepted = a["accept"].as_array().unwrap();
            let accept = |found: &str| accepted.iter().any(|path| path == found);
            json!(p.resolved_callers(s, &name, &accept).unwrap())
        }
        "bound_callees" => json!(p.bound_callees(s, &path, &text("caller"))),
        _ => panic!("неизвестная привязка {kind}"),
    }
}

fn main() {
    let fixtures = PathBuf::from(std::env::args().nth(1).unwrap());
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let processor = BslLanguageProcessor::default();
    let tools: Vec<Arc<dyn IndexTool>> = processor.additional_tools();
    let work = std::env::temp_dir().join(format!("cases-{}", std::process::id()));
    let mut databases = HashMap::new();
    for database in lines(&fixtures.join("databases.jsonl")) {
        databases.insert(database["db"].as_str().unwrap().to_string(), database);
    }
    let mut built = HashSet::new();
    let mut out = String::new();
    for mut case in lines(&fixtures.join("cases.jsonl")) {
        let name = case["db"].as_str().unwrap().to_string();
        let root = work.join(&name);
        if built.insert(name.clone()) {
            build(&databases[&name], &root);
        }
        let database = root.join(".code-index/index.db");
        let pool: Arc<StoragePool> = StoragePool::single(Storage::open_file_readonly(&database).unwrap());
        let kind = case["kind"].as_str().unwrap().to_string();
        let args = case["args"].clone();
        let answer = match kind.strip_prefix("fn:") {
            Some(kind) => {
                let storage = runtime.block_on(pool.get()).unwrap();
                binding(&processor, &storage, kind, &args)
            }
            None => {
                let tool = tools.iter().find(|tool| tool.name() == kind).unwrap();
                let place = if case["root"].is_null() { None } else { Some(root.as_path()) };
                let context = ToolContext { repo: "default", root_path: place, language: Some("bsl"), storage: &pool };
                runtime.block_on(tool.execute(args, context))
            }
        };
        case["response"] = answer;
        out.push_str(&case.to_string());
        out.push('\n');
    }
    std::fs::write(fixtures.join("cases.jsonl"), out).unwrap();
    std::fs::remove_dir_all(&work).unwrap();
}
