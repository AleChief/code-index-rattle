//! Вызовы инструментов и привязок из собственных тестов оригинала: каждый записан
//! вместе с базой и ответом. Как получены — в `DIFFERENCES.md`.

mod support;

use ci_json::Json;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use support::Loader;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/");

fn lines(name: &str) -> Vec<Json> {
    let text = std::fs::read_to_string(format!("{FIXTURES}{name}")).unwrap();
    text.lines()
        .map(|line| Json::parse(line).unwrap())
        .collect()
}

fn load(database: &Json) -> Loader {
    let mut loader = Loader::default();
    let tables = database.get("tables").unwrap().as_object().unwrap();
    // Файлы раньше функций и вызовов: те ссылаются на них.
    for first in [true, false] {
        for (name, table) in tables {
            if (name == "files") != first {
                continue;
            }
            let mut columns = Vec::new();
            for column in table.get("columns").unwrap().as_array().unwrap() {
                columns.push(column.as_str().unwrap().to_string());
            }
            for row in table.get("rows").unwrap().as_array().unwrap() {
                match table.get("repeat").and_then(|count| count.as_i64()) {
                    Some(count) => {
                        for n in 0..count {
                            let text = row.to_text().replace("{n}", &n.to_string());
                            let row = Json::parse(&text).unwrap();
                            loader.add(name, &columns, row.as_array().unwrap());
                        }
                    }
                    None => loader.add(name, &columns, row.as_array().unwrap()),
                }
            }
        }
    }
    loader
}

/// Файлы базы на диске: их читает `include_xml`.
fn restore_files(database: &Json) -> Option<PathBuf> {
    let disk = database.get("disk")?.as_object()?;
    let name = database.get("db").unwrap().as_str().unwrap();
    let root = std::env::temp_dir().join(format!("ci_bsl_tools-{}-{name}", std::process::id()));
    for (path, file) in disk {
        let full = root.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(&full, file.get("text").unwrap().as_str().unwrap()).unwrap();
        let seconds = file.get("mtime").unwrap().as_i64().unwrap() as u64;
        let modified = std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
        std::fs::File::options()
            .write(true)
            .open(&full)
            .unwrap()
            .set_modified(modified)
            .unwrap();
    }
    Some(root)
}

/// Привязки, чей ответ — строки вызовов.
const CALLS: [&str; 3] = [
    "fn:callers_of_definition",
    "fn:qualified_callers",
    "fn:resolved_callers",
];

/// Вместо номеров вызова и файла — путь: номера у порта свои.
fn name_files(database: &Json, calls: &mut Json) {
    let files = database.get("tables").unwrap().get("files").unwrap();
    let columns = files.get("columns").unwrap().as_array().unwrap();
    let place = |name: &str| {
        columns
            .iter()
            .position(|column| column.as_str() == Some(name))
            .unwrap()
    };
    let (id, path) = (place("id"), place("path"));
    let mut paths = HashMap::new();
    for row in files.get("rows").unwrap().as_array().unwrap() {
        let row = row.as_array().unwrap();
        paths.insert(row[id].as_i64(), row[path].clone());
    }
    if let Json::Array(calls) = calls {
        for call in calls {
            let path = paths[&call.get("file_id").unwrap().as_i64()].clone();
            if let Json::Object(fields) = call {
                fields.retain(|field| field.0 != "id" && field.0 != "file_id");
                fields.push(("path".to_string(), path));
            }
        }
    }
}

/// Первое место, где ответы расходятся.
fn first_difference(ours: &str, theirs: &str) -> String {
    let at = ours
        .bytes()
        .zip(theirs.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    let cut = |text: &str| {
        let mut from = at.saturating_sub(120).min(text.len());
        while !text.is_char_boundary(from) {
            from -= 1;
        }
        text[from..].chars().take(300).collect::<String>()
    };
    format!("порт:     …{}\n  оригинал: …{}", cut(ours), cut(theirs))
}

#[test]
fn answers_match_the_original() {
    let only = std::env::var("CASE_KIND").unwrap_or_default();
    let mut databases = HashMap::new();
    for database in lines("databases.jsonl") {
        databases.insert(
            database.get("db").unwrap().as_str().unwrap().to_string(),
            database,
        );
    }
    let mut totals: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut failures = Vec::new();
    for case in lines("cases.jsonl") {
        let kind = case.get("kind").unwrap().as_str().unwrap();
        if !kind.contains(&only) {
            continue;
        }
        let database = &databases[case.get("db").unwrap().as_str().unwrap()];
        let loader = load(database);
        let root = match case.get("root").unwrap().is_null() {
            true => None,
            false => restore_files(database),
        };
        let shown = root
            .as_ref()
            .map(|root| root.to_string_lossy().into_owned());
        let tables = loader.finish(shown.as_deref().unwrap_or(""));
        let repo = tables.repo();
        let args = case.get("args").unwrap();
        let mut ours = support::answer(&repo, kind, &support::adopted(kind, args));
        let mut theirs = case.get("response").unwrap().clone();
        if CALLS.contains(&kind) {
            name_files(database, &mut theirs);
        }
        ours.sort_keys();
        theirs.sort_keys();
        let (ours, theirs) = (ours.to_text(), theirs.to_text());
        let total = totals.entry(kind.to_string()).or_default();
        total.0 += 1;
        if ours != theirs {
            total.1 += 1;
            let test = case.get("test").unwrap().as_str().unwrap();
            let number = case.get("number").unwrap().as_i64().unwrap();
            let difference = first_difference(&ours, &theirs);
            failures.push(format!(
                "{kind} {test} #{number} {}\n  {difference}",
                args.to_text()
            ));
        }
        if let Some(root) = root {
            std::fs::remove_dir_all(root).unwrap();
        }
    }
    for (kind, (cases, wrong)) in &totals {
        println!("{kind}: сравнений {cases}, расхождений {wrong}");
    }
    assert!(
        failures.is_empty(),
        "расхождений: {}\n{}",
        failures.len(),
        failures.join("\n")
    );
}
