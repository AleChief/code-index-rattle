//! Подсказки к пустому ответу и к ошибкам в именах; разбор текста запроса для них.

use ci_bsl_graph::terms::split_identifier;
use ci_json::Json;
use ci_sql::schema::{Pragma, hint_tables};

pub fn text(value: &str) -> Json {
    Json::text(value)
}

pub fn object(fields: Vec<(&str, Json)>) -> Json {
    let mut out = Vec::with_capacity(fields.len());
    for (key, value) in fields {
        out.push((key.to_string(), value));
    }
    Json::Object(out)
}

pub fn array_of_texts<T: AsRef<str>>(values: &[T]) -> Json {
    let mut out = Vec::with_capacity(values.len());
    for value in values {
        out.push(text(value.as_ref()));
    }
    Json::Array(out)
}

/// Начинается ли запрос с `SELECT` или `WITH` после пробелов и комментариев.
pub fn starts_with_select_or_with(sql: &str) -> bool {
    let head: String = skip_comments(sql).chars().take(6).collect();
    let head = head.to_ascii_uppercase();
    if head == "SELECT" || head == "WITH" {
        return true;
    }
    match head.strip_prefix("WITH") {
        Some(rest) => rest.starts_with(|c| matches!(c, ' ' | '\t' | '\n' | '(')),
        None => false,
    }
}

fn skip_comments(sql: &str) -> &str {
    let mut rest = sql.trim_start();
    loop {
        let (body, end) = if let Some(body) = rest.strip_prefix("--") {
            (body, "\n")
        } else if let Some(body) = rest.strip_prefix("/*") {
            (body, "*/")
        } else {
            return rest;
        };
        rest = match body.find(end) {
            Some(at) => body[at + end.len()..].trim_start(),
            None => return "",
        };
    }
}

/// Последнее `LIMIT N` в тексте запроса.
pub fn sql_limit_value(sql: &str) -> Option<u64> {
    let mut last = None;
    let mut after_limit = false;
    for word in sql.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ';')) {
        if word.is_empty() {
            continue;
        }
        if after_limit {
            if let Ok(limit) = word.trim_end_matches(',').parse::<u64>() {
                last = Some(limit);
            }
        }
        after_limit = word.eq_ignore_ascii_case("limit");
    }
    last
}

pub fn limit_hint(limit: u64) -> String {
    format!(
        "строк ровно LIMIT {limit} из текста запроса — выдача, возможно, обрезана вашим SQL \
         LIMIT (truncated отражает только лимит инструмента); поднимите LIMIT в SQL или \
         передайте параметр limit"
    )
}

pub const UNORDERED_NOTE: &str = "в запросе нет ORDER BY: чтобы страницы точно не пересеклись, добавьте \
     сортировку по уникальному набору столбцов";

pub const NAMESAKES_HINT: &str = "Имя из запроса носят несколько внешних обработок или отчётов, у каждой \
     в имени папка. Подставьте точное имя из did_you_mean.";

const PROC_HINT: &str = "0 строк — но это, скорее всего, НЕ значит «такого нет». LIKE по name ищет ТОЧНОЕ вхождение \
         подстроки с учётом регистра (SQLite lower() кириллицу НЕ сворачивает) — он промахивается, \
         если имя в коде в другом регистре или обработчик вынесен в общий модуль БСП под \
         иным именем. ▸ search_terms(query=…) идёт по ДРУГОМУ, триграммному FTS-индексу: ищет слова \
         подстрокой от 3 символов, регистр и ё/е неважны, ранжирует по числу совпавших \
         слов; термы = слова имени процедуры + СИНОНИМ объекта-владельца + комментарий. То есть \
         search_terms находит то, что LIKE по имени пропускает. Дай ему 1-3 слова по смыслу, лучше основу слова.";

const EMPTY_HINT: &str = "0 строк (запрос валиден, ничего не найдено). Проверьте фильтры/точность имён. \
         NB: LIKE/= по name ищет точное вхождение с учётом регистра (SQLite lower() кириллицу не \
         сворачивает) — частая причина пустоты. ▸ Если искали процедуру/функционал по СМЫСЛУ — \
         search_terms(query=…) идёт по триграммному индексу (подстроки от 3 символов, регистр/ё \
         неважны) и находит то, что точный LIKE пропускает; термы = имя процедуры + синоним владельца + комментарий.";

pub fn empty_result_hint(sql: &str) -> &'static str {
    if searched_proc_tables(sql) {
        PROC_HINT
    } else {
        EMPTY_HINT
    }
}

/// Запрос обращался к таблицам процедур.
pub fn searched_proc_tables(sql: &str) -> bool {
    let lower = sql.to_lowercase();
    ["functions", "procedure_enrichment", "proc_call_graph"]
        .iter()
        .any(|name| lower.contains(name))
}

/// Содержимое строк в одинарных кавычках.
pub fn string_literals(sql: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut inside: Option<String> = None;
    // Кавычка внутри строки: конец или первая половина `''`.
    let mut closing = false;
    for c in sql.chars() {
        match &mut inside {
            None if c == '\'' => inside = Some(String::new()),
            None => {}
            Some(literal) if closing => {
                closing = false;
                if c == '\'' {
                    literal.push(c);
                } else {
                    out.push(inside.take().unwrap_or_default());
                }
            }
            Some(_) if c == '\'' => closing = true,
            Some(literal) => literal.push(c),
        }
    }
    out.extend(inside);
    out
}

/// Слова литералов и текстовых параметров, соединённые через `OR`.
pub fn terms_query(sql: &str, params: &[Json]) -> Option<String> {
    let mut words = Vec::new();
    for literal in string_literals(sql) {
        words.extend(split_identifier(literal.as_str()));
    }
    for value in params.iter().filter_map(|param| param.as_str()) {
        words.extend(split_identifier(value));
    }
    // Слово короче трёх символов тройками не найти.
    words.retain(|word| word.chars().count() >= 3);
    words.sort();
    words.dedup();
    let mut out = String::new();
    for word in &words {
        if !out.is_empty() {
            out.push_str(" OR ");
        }
        out.push('"');
        out.push_str(word.as_str());
        out.push('"');
    }
    if out.is_empty() { None } else { Some(out) }
}

/// Имена после `FROM` и `JOIN`.
fn tables_in_query(sql: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut after = false;
    for word in sql.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ',' | ';')) {
        if word.is_empty() {
            continue;
        }
        if after {
            let is_part = |c: &char| c.is_ascii_alphanumeric() || *c == '_';
            let name: String = word.chars().take_while(is_part).collect();
            if !name.is_empty() && !out.contains(&name) {
                out.push(name);
            }
        }
        after = word.eq_ignore_ascii_case("from") || word.eq_ignore_ascii_case("join");
    }
    out
}

fn columns_of(table: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(pragma) = Pragma::by_name("pragma_table_info") {
        for row in pragma.rows(Some(table)) {
            if let Some(name) = row.get(1) {
                out.push(name.to_owned_text());
            }
        }
    }
    out
}

/// Расстояние Левенштейна.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut previous: Vec<usize> = (0..b.len() + 1).collect();
    let mut row = 0;
    for x in a.chars() {
        row += 1;
        let mut current = vec![row];
        let mut at = 0;
        for y in &b {
            let change = previous[at] + (x != *y) as usize;
            current.push(change.min(previous[at + 1] + 1).min(current[at] + 1));
            at += 1;
        }
        previous = current;
    }
    previous.last().copied().unwrap_or(0)
}

/// Три ближайших имени не дальше `limit`.
fn nearest(wanted: &str, names: &[String], limit: usize) -> Json {
    let mut found = Vec::new();
    for name in names {
        let far = distance(wanted, name.as_str());
        if far <= limit {
            found.push((far, name.as_str()));
        }
    }
    found.sort();
    let mut out = Vec::new();
    for (_, name) in found.iter().take(3) {
        out.push(text(name));
    }
    Json::Array(out)
}

/// Имя, которого нет в схеме, из текста ошибки SQLite.
fn missing_name(message: &str) -> Option<&str> {
    for start in ["no such column: ", "no such table: "] {
        if let Some(at) = message.find(start) {
            let name = message[at + start.len()..].split_whitespace().next()?;
            return name.rsplit('.').next();
        }
    }
    None
}

/// Ошибка подготовки запроса; к ошибке в имени — похожие имена и столбцы таблиц.
pub fn explain_prepare_error(sql: &str, message: &str) -> Json {
    let mut fields = vec![(
        "error",
        Json::String(format!("SQL prepare error: {message}")),
    )];
    let missing = match missing_name(message) {
        Some(missing) => missing,
        None => return object(fields),
    };
    let mut tables = Vec::new();
    for table in hint_tables() {
        tables.push(table.to_string());
    }
    if message.contains("no such table") {
        fields.push(("did_you_mean", nearest(missing, &tables, usize::MAX)));
        fields.push(("tables", array_of_texts(&tables)));
        return object(fields);
    }
    let mut known = Vec::new();
    let mut schema = Vec::new();
    for table in tables_in_query(sql) {
        let columns = columns_of(table.as_str());
        if !columns.is_empty() {
            schema.push((table, array_of_texts(&columns)));
            known.extend(columns);
        }
    }
    known.sort();
    known.dedup();
    let mut owners = Vec::new();
    for table in &tables {
        if columns_of(table.as_str())
            .iter()
            .any(|column| column == missing)
        {
            owners.push(text(table.as_str()));
        }
    }
    fields.push(("did_you_mean", nearest(missing, &known, 6)));
    fields.push(("column_exists_in_tables", Json::Array(owners)));
    fields.push(("query_tables_columns", Json::Object(schema)));
    object(fields)
}
