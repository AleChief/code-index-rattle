//! `bsl_sql` — произвольный SELECT по таблицам индекса 1С.
//!
//! Запрос выполняет `ci_sql`; здесь таблицы поверх `Index` и `BslData` (`tables`),
//! проверка аргументов, подсказки (`hints`) и предел размера ответа (`cap`).

mod cap;
mod former;
pub mod hints;
mod spec;
pub mod tables;

use ci_bsl_tools::BslRepo;
use ci_bsl_tools::search_terms::by_rank;
use ci_json::Json;
use ci_sql::error::{Res, SqlError};
use ci_sql::value::{Value, text_value};
use ci_sql::{Answer, Query, STACK_SIZE};
use ci_tools::page::{PageInfo, requested_offset};
use ci_tools::{Limits, Reply, ToolSpec};
use hints::{array_of_texts, object, text};
use std::time::{Duration, Instant};
use tables::{Data, Held};

pub const NAME: &str = "bsl_sql";

/// Срок запроса вместе с поиском по словам, если строк не нашлось.
const TIMEOUT: Duration = Duration::from_secs(8);
const DEFAULT_LIMIT: usize = 500;
const MAX_LIMIT: usize = 5000;
/// 2^63 и 2^64.
const I64_END: f64 = 9223372036854775808.0;
const U64_END: f64 = 18446744073709551616.0;

pub fn specs() -> Vec<ToolSpec> {
    vec![ToolSpec {
        name: NAME,
        description: spec::DESCRIPTION.to_string(),
        input_schema: Json::parse(spec::SCHEMA).unwrap_or(Json::Null),
    }]
}

pub fn call(repo: &BslRepo, args: &Json, limits: &Limits) -> Reply {
    call_within(repo, args, limits, TIMEOUT)
}

/// То же со своим сроком запроса.
pub fn call_within(repo: &BslRepo, args: &Json, limits: &Limits, timeout: Duration) -> Reply {
    let answer = match Request::read(args) {
        Ok(mut request) => {
            if request.normalize {
                request.rename_former(repo);
            }
            execute(repo, &request, timeout)
        }
        Err(message) => Err(object(vec![("error", Json::String(message))])),
    };
    let budget = if limits.cuts_lists_of(NAME) {
        limits.response_bytes
    } else {
        0
    };
    let mut reply = match answer {
        Ok(result) => cap::wrap(result, budget),
        Err(error) => object(vec![("result", error)]),
    };
    reply.sort_keys();
    Reply {
        text: reply.to_text(),
        is_error: false,
    }
}

struct Request {
    sql: String,
    normalize: bool,
    /// Замены в литералах и параметрах: было, стало.
    normalized: Vec<(String, String)>,
    /// Точные имена внешних обработок, если имя из запроса носят несколько.
    namesakes: Vec<String>,
    offset: usize,
    limit: usize,
    params: Vec<Json>,
}

impl Request {
    /// Прежние имена внешних отчётов и обработок — на нынешние.
    fn rename_former(&mut self, repo: &BslRepo) {
        let params = std::mem::take(&mut self.params);
        let mut renamed = former::rename(repo.data, self.sql.as_str(), params);
        self.sql = renamed.sql;
        self.params = renamed.params;
        self.normalized.append(&mut renamed.replaced);
        self.namesakes = renamed.namesakes;
    }

    fn read(args: &Json) -> Result<Request, String> {
        let sql = match args.get("sql").and_then(|sql| sql.as_str()) {
            Some(sql) => sql.trim(),
            None => return Err("missing required parameter 'sql' (string)".to_string()),
        };
        let asked = args
            .get("normalize_object_literals")
            .and_then(|flag| flag.as_bool());
        let normalize = asked.unwrap_or(true);
        let (sql, normalized) = if normalize {
            ci_bsl_graph::meta_forms::normalize_sql_object_refs(sql)
        } else {
            (sql.to_string(), Vec::new())
        };
        if !hints::starts_with_select_or_with(sql.as_str()) {
            let message = "only read-only SELECT/WITH queries are allowed (after leading comments)";
            return Err(message.to_string());
        }
        let limit = match args.get("limit") {
            Some(Json::Int(limit)) if *limit >= 0 => usize::try_from(*limit).unwrap_or(MAX_LIMIT),
            // Целое от 2^63 до 2^64 разбор JSON отдаёт дробным, а оригинал читает целым.
            Some(Json::Float(limit)) if (I64_END..=U64_END).contains(limit) => MAX_LIMIT,
            _ => DEFAULT_LIMIT,
        };
        let params = read_params(args.get("params"))?;
        Ok(Request {
            sql,
            normalize,
            normalized,
            namesakes: Vec::new(),
            offset: requested_offset(args),
            limit: ci_proved::bound_size(limit, 1, MAX_LIMIT),
            params,
        })
    }
}

fn read_params(params: Option<&Json>) -> Result<Vec<Json>, String> {
    let list = match params {
        None | Some(Json::Null) => return Ok(Vec::new()),
        Some(Json::Array(list)) => list,
        Some(_) => return Err("'params' must be an array of scalars".to_string()),
    };
    let mut at = 0;
    for value in list {
        if matches!(value, Json::Array(_) | Json::Object(_)) {
            return Err(format!(
                "params[{at}]: only scalars allowed (null/bool/number/string)"
            ));
        }
        at += 1;
    }
    Ok(list.clone())
}

fn param<'a>(value: &Json) -> Value<'a> {
    match value {
        Json::Bool(on) => Value::Int(*on as i64),
        Json::Int(i) => Value::Int(*i),
        Json::Float(r) => Value::Real(*r),
        Json::String(s) => text_value(s.clone()),
        _ => Value::Null,
    }
}

/// Запрос выполняется в своём потоке: вложенным выражениям нужен большой стек.
fn execute(repo: &BslRepo, request: &Request, timeout: Duration) -> Result<Json, Json> {
    std::thread::scope(|scope| {
        let builder = std::thread::Builder::new().stack_size(STACK_SIZE);
        let thread = builder.spawn_scoped(scope, || answer(repo, request, timeout));
        let failed = match thread {
            Ok(thread) => match thread.join() {
                Ok(answer) => return answer,
                Err(_) => "SQL execution error: поток запроса прерван".to_string(),
            },
            Err(error) => format!("SQL execution error: {error}"),
        };
        Err(object(vec![
            ("error", Json::String(failed)),
            ("interrupted", Json::Bool(false)),
        ]))
    })
}

/// Выполнить один запрос по таблицам репозитория.
pub fn select<'a>(
    data: &Data<'a>,
    sql: &str,
    params: Vec<Value<'a>>,
    limit: usize,
    deadline: Option<Instant>,
) -> Res<Answer<'a>> {
    let query = Query {
        sql,
        params,
        limit,
        deadline,
    };
    ci_sql::run(query, |table, budget| tables::load(data, table, budget))
}

fn cell(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Int(i) => Json::Int(*i),
        Value::Real(r) if r.is_finite() => Json::Float(*r),
        Value::Real(_) => Json::Null,
        Value::Blob(bytes) => object(vec![("_blob_bytes", Json::Int(bytes.len() as i64))]),
        value => Json::String(value.to_owned_text()),
    }
}

fn answer(repo: &BslRepo, request: &Request, timeout: Duration) -> Result<Json, Json> {
    let sql = request.sql.as_str();
    let start = Instant::now();
    let deadline = start.checked_add(timeout);
    let held = Held::new(repo.index);
    let data = Data {
        index: repo.index,
        held: &held,
        bsl: repo.data,
    };
    let mut params = Vec::with_capacity(request.params.len());
    for value in &request.params {
        params.push(param(value));
    }
    let wanted = request.offset.saturating_add(request.limit);
    let found = match select(&data, sql, params, wanted, deadline) {
        Ok(found) => found,
        Err(error) => return Err(failure(sql, error, timeout, start.elapsed() >= timeout)),
    };
    let mut rows = Vec::with_capacity(found.rows.len());
    // Прежние страницы.
    let window = ci_tools::page::span(found.rows.len(), request.offset, request.limit);
    for row in &found.rows[window.from..window.to] {
        let mut cells = Vec::with_capacity(row.len());
        for value in row.iter() {
            cells.push(cell(value));
        }
        rows.push(Json::Array(cells));
    }
    let count = rows.len();
    let mut fields = vec![
        ("columns", array_of_texts(&found.columns)),
        ("rows", Json::Array(rows)),
        ("row_count", Json::Int(count as i64)),
        ("truncated", Json::Bool(found.truncated)),
        ("limit", Json::Int(request.limit as i64)),
    ];
    let mut page = Vec::new();
    PageInfo::open(request.offset, count, found.truncated).put(&mut page);
    for (_, mut block) in page {
        // Без сортировки порядок строк ничем не закреплён.
        if let (true, Json::Object(fields)) = (is_unordered(sql, found.truncated), &mut block) {
            fields.push(("note".to_string(), text(hints::UNORDERED_NOTE)));
        }
        fields.push(("page", block));
    }
    if !request.normalized.is_empty() {
        let mut list = Vec::new();
        for (from, to) in &request.normalized {
            list.push(object(vec![
                ("from", text(from.as_str())),
                ("to", text(to.as_str())),
            ]));
        }
        fields.push(("normalized_literals", Json::Array(list)));
    }
    if !request.namesakes.is_empty() {
        fields.push(("did_you_mean", array_of_texts(&request.namesakes)));
    }
    match hints::sql_limit_value(sql) {
        Some(limit) if limit == count as u64 && !found.truncated => {
            fields.push(("hint", Json::String(hints::limit_hint(limit))));
        }
        _ if !request.namesakes.is_empty() => {
            fields.push(("hint", text(hints::NAMESAKES_HINT)));
        }
        _ if count > 0 => {}
        _ => match terms_fallback(repo, request) {
            Some(terms) => {
                fields.push(("terms_fallback", terms));
                if start.elapsed() >= timeout {
                    fields.push(("terms_fallback_timed_out", Json::Bool(true)));
                }
            }
            None => fields.push(("hint", text(hints::empty_result_hint(sql)))),
        },
    }
    Ok(object(fields))
}

fn is_unordered(sql: &str, truncated: bool) -> bool {
    truncated && !sql.to_lowercase().contains("order by")
}

/// Запрос искал процедуру и не нашёл: сразу искать её по словам из литералов.
fn terms_fallback(repo: &BslRepo, request: &Request) -> Option<Json> {
    if !hints::searched_proc_tables(request.sql.as_str()) {
        return None;
    }
    let query = hints::terms_query(request.sql.as_str(), &request.params)?;
    let results = by_rank(repo, query.as_str(), 10);
    if results.is_empty() {
        return None;
    }
    Some(object(vec![
        ("fts_query", Json::String(query)),
        ("results", Json::Array(results)),
    ]))
}

/// Срок в тексте ошибки: целые секунды — `8s`, доли — в миллисекундах.
fn timeout_text(timeout: Duration) -> String {
    if timeout.subsec_nanos() == 0 {
        format!("{}s", timeout.as_secs())
    } else {
        format!("{}ms", timeout.as_millis())
    }
}

fn failure(sql: &str, error: SqlError, timeout: Duration, late: bool) -> Json {
    let (message, interrupted) = match error {
        SqlError::Prepare { message, at } => {
            // Так ошибку с известным местом печатает rusqlite.
            let message = if at == ci_sql::error::NO_OFFSET {
                message
            } else {
                format!("{message} in {sql} at offset {at}")
            };
            return hints::explain_prepare_error(sql, message.as_str());
        }
        SqlError::Write => {
            let message = "statement is not read-only — only SELECT/WITH queries are allowed";
            return object(vec![("error", text(message))]);
        }
        SqlError::Run(message) => (message, false),
        SqlError::Timeout => (String::new(), true),
    };
    let message = if interrupted || late {
        format!(
            "query timed out after {} and was interrupted",
            timeout_text(timeout)
        )
    } else {
        format!("SQL execution error: {message}")
    };
    object(vec![
        ("error", Json::String(message)),
        ("interrupted", Json::Bool(interrupted)),
    ])
}
