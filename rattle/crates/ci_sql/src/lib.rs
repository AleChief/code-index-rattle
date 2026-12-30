//! SELECT по таблицам индекса в памяти — замена SQLite для инструмента `bsl_sql`.

pub mod aggregate;
pub mod ast;
pub mod build_expr;
pub mod builder;
pub mod date;
pub mod error;
pub mod eval;
pub mod exec;
pub mod from;
pub mod func;
pub mod json;
pub mod json_fn;
pub mod lexer;
pub mod memo;
pub mod names;
pub mod number;
pub mod parse_expr;
pub mod parser;
pub mod pattern;
pub mod plan;
pub mod planner;
pub mod printf;
pub mod scalar;
pub mod schema;
mod schema_sql;
pub mod set;
pub mod sort;
pub mod tables;
pub mod value;
pub mod window;

use error::{Res, SqlError};
use exec::{Rt, Vals};
use plan::TableUse;
use std::time::Instant;
use tables::{Budget, Table};
use value::Value;

/// Стек потока, в котором выполняют запрос: вложенность ограничена, но кадры велики.
pub const STACK_SIZE: usize = 256 << 20;

pub struct Query<'s, 'a> {
    pub sql: &'s str,
    /// Значения `?1`, `?2`…
    pub params: Vec<Value<'a>>,
    /// Предел строк ответа.
    pub limit: usize,
    pub deadline: Option<Instant>,
}

pub struct Answer<'a> {
    pub columns: Vec<String>,
    pub rows: Vec<Vals<'a>>,
    /// Строк было больше предела.
    pub truncated: bool,
}

/// Выполнить SELECT. `load` строит таблицу, на которую сослался запрос.
/// Вызывать из потока со стеком `STACK_SIZE`.
pub fn run<'a, F>(query: Query<'_, 'a>, load: F) -> Res<Answer<'a>>
where
    F: Fn(&TableUse, &mut Budget) -> Res<Table<'a>>,
{
    let parsed = parser::parse(query.sql)?;
    let given = query.params.len();
    let mut params = query.params;
    params.resize(parsed.params, Value::Null);
    let mut builder = builder::Builder::new(params, query.deadline);
    builder.program.top = builder.select(&parsed.select)?;
    let mut program = builder.program;
    if given != parsed.params {
        // rusqlite перестаёт считать на первом лишнем параметре.
        let got = given.min(parsed.params + 1);
        return Err(SqlError::Run(format!(
            "Wrong number of parameters passed to query. Got {got}, needed {}",
            parsed.params
        )));
    }
    let mut tables = Vec::with_capacity(program.tables.len());
    let mut budget = Budget::new(query.deadline);
    for table in &program.tables {
        budget.check_time()?;
        tables.push(load(table, &mut budget)?);
    }
    program.drop_idle(query.deadline)?;
    program.mark_plain();
    program.mark_reads(query.deadline)?;
    planner::plan(&mut program, &tables, query.deadline)?;
    let mut rt = Rt::new(&program, &tables, query.deadline);
    let mut rows = rt.collect(program.top, query.limit.saturating_add(1))?;
    let truncated = rows.len() > query.limit;
    rows.truncate(query.limit);
    let columns = program.selects[program.top].names.clone();
    Ok(Answer {
        columns,
        rows,
        truncated,
    })
}
