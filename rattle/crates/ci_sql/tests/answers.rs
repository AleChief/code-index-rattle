//! Ответы настоящего SQLite: снимок сделан `rattle/compare/ci_sql/fixture.py`.

mod common;

use ci_json::Json;
use common::{describe, in_thread, run};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/answers.jsonl");

/// Дробные сравниваются с точностью до последнего знака: оригинал читает свой же
/// ответ через `serde_json`, и тот ошибается на единицу (DIFFERENCES.md).
fn same(got: &Json, wanted: &Json) -> bool {
    match (got, wanted) {
        (Json::Float(a), Json::Float(b)) => (a - b).abs() <= a.abs() * 5e-16,
        (Json::Array(a), Json::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
        }
        (got, wanted) => got.to_text() == wanted.to_text(),
    }
}

fn check(line: &str) -> Option<String> {
    let case = Json::parse(line).expect("строка снимка");
    let sql = case.get("sql").and_then(|sql| sql.as_str()).expect("sql");
    let got = match run(sql) {
        Ok(found) => {
            let columns = found.columns.into_iter().map(Json::String).collect();
            let rows = found.rows.into_iter().map(Json::Array).collect();
            Json::Array(vec![Json::Array(columns), Json::Array(rows)])
        }
        Err(error) => Json::String(describe(sql, &error)),
    };
    let wanted = match case.get("error") {
        Some(error) => error.clone(),
        None => Json::Array(vec![
            case.get("columns").expect("columns").clone(),
            case.get("rows").expect("rows").clone(),
        ]),
    };
    if same(&got, &wanted) {
        return None;
    }
    Some(format!(
        "{sql}\n   порт:     {}\n   оригинал: {}",
        got.to_text(),
        wanted.to_text()
    ))
}

fn all() {
    let text = std::fs::read_to_string(FIXTURE).expect("снимок ответов");
    let mut count = 0;
    let mut wrong = Vec::new();
    for line in text.lines() {
        count += 1;
        wrong.extend(check(line));
    }
    assert!(count > 1000, "в снимке всего {count} запросов");
    assert!(
        wrong.is_empty(),
        "не совпало {} из {count}:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

#[test]
fn answers_of_sqlite_are_repeated() {
    in_thread(all);
}
