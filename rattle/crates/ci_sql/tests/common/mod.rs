//! Запуск запросов без индекса и на маленьких таблицах.
#![allow(dead_code)]

use ci_json::Json;
use ci_sql::error::{NO_OFFSET, SqlError};
use ci_sql::plan::TableUse;
use ci_sql::tables::{self, Column, Table};
use ci_sql::value::Value;
use ci_sql::{Query, STACK_SIZE};
use std::time::{Duration, Instant};

/// Ответ, который не зависит от времени жизни таблиц.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Json>>,
    pub truncated: bool,
}

pub fn cell(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Int(i) => Json::Int(*i),
        Value::Real(r) if r.is_finite() => Json::Float(*r),
        Value::Real(_) => Json::Null,
        Value::Blob(b) => {
            Json::Object(vec![("_blob_bytes".to_string(), Json::Int(b.len() as i64))])
        }
        value => Json::String(value.to_owned_text()),
    }
}

/// `files(id, path, language, lines_total)` и `functions(id, file_id, name)`; остальные пустые.
fn load<'a>(used: &TableUse) -> Table<'a> {
    let text = |s: String| Value::Str(std::rc::Rc::new(s));
    let name = tables::name(used.table);
    let mut columns = vec![Column::Absent; used.used.len()];
    let rows: usize = match name {
        "files" => 40,
        "functions" => 300,
        _ => 0,
    };
    for col in 0..columns.len() {
        let make = |row: i64| match (name, col) {
            ("files", 1) => text(format!("src/{}.bsl", row % 17)),
            ("files", 3) => text(["bsl", "xml", "BSL"][row as usize % 3].to_string()),
            ("files", 4) => Value::Int(row * 7 % 23),
            ("functions", 1) => Value::Int(row * 5 % 41),
            ("functions", 2) => text(format!("f{}", row % 60)),
            _ => Value::Null,
        };
        columns[col] = if col == 0 {
            Column::Number
        } else {
            Column::Values((0..rows as i64).map(make).collect())
        };
    }
    Table { rows, columns }
}

pub fn run_with(
    sql: &str,
    params: Vec<Value<'static>>,
    limit: usize,
    time: Duration,
) -> Result<Found, SqlError> {
    let deadline = Instant::now().checked_add(time);
    let query = Query {
        sql,
        params,
        limit,
        deadline,
    };
    let answer = ci_sql::run(query, |used, _| Ok(load(used)))?;
    let rows = answer
        .rows
        .iter()
        .map(|row| row.iter().map(cell).collect())
        .collect();
    Ok(Found {
        columns: answer.columns,
        rows,
        truncated: answer.truncated,
    })
}

pub fn run(sql: &str) -> Result<Found, SqlError> {
    run_with(sql, Vec::new(), 500, Duration::from_secs(60))
}

/// Как ошибку показывает `bsl_sql`.
pub fn describe(sql: &str, error: &SqlError) -> String {
    match error {
        SqlError::Prepare { message, at } if *at == NO_OFFSET => {
            format!("SQL prepare error: {message}")
        }
        SqlError::Prepare { message, at } => {
            format!("SQL prepare error: {message} in {sql} at offset {at}")
        }
        SqlError::Run(message) => format!("SQL execution error: {message}"),
        SqlError::Write => "write".to_string(),
        SqlError::Timeout => "timeout".to_string(),
    }
}

/// Выполнить в потоке со стеком, который нужен исполнителю.
pub fn in_thread(work: fn()) {
    let thread = std::thread::Builder::new()
        .stack_size(STACK_SIZE)
        .spawn(work);
    thread.expect("поток").join().expect("проверка в потоке");
}
