//! Команда `grep-body`: поиск по телам функций и классов. У инструмента `grep_body` находки
//! сжаты в строки, а команда печатает их записями.

use crate::fields::field;
use ci_base::index::Index;
use ci_base::rows::Rows;
use ci_json::Json;
use ci_match::{Regex, Searcher};

/// Сколько строк тела перечисляет находка.
const LINES_SHOWN: usize = 3;

struct Body<'a> {
    name: &'a str,
    kind: &'static str,
    line_start: usize,
    line_end: usize,
    text: &'a str,
}

pub struct Query<'a> {
    pub pattern: Option<&'a str>,
    pub regex: Option<&'a str>,
    pub language: Option<&'a str>,
    pub limit: usize,
}

/// Функции и классы файла по номеру строки; на одной строке классы раньше, внутри вида — по
/// имени и концу.
fn bodies<'a>(index: &Index, rows: &'a Rows, content: &'a str) -> Vec<Body<'a>> {
    let mut out = Vec::new();
    for row in &rows.functions {
        out.push(Body {
            name: row.name.as_str(),
            kind: "function",
            line_start: row.line_start,
            line_end: row.line_end,
            text: index.body_in(&row.body, content),
        });
    }
    for row in &rows.classes {
        out.push(Body {
            name: row.name.as_str(),
            kind: "class",
            line_start: row.line_start,
            line_end: row.line_end,
            text: index.body_in(&row.body, content),
        });
    }
    out.sort_by(|a, b| {
        (a.line_start, a.kind, a.name, a.line_end).cmp(&(b.line_start, b.kind, b.name, b.line_end))
    });
    out
}

pub fn grep(index: &Index, query: &Query) -> Result<Vec<Json>, String> {
    let filter = match (query.pattern, query.regex) {
        (Some(pattern), _) => format!("(?i){}", ci_match::escape(pattern)),
        (None, Some(regex)) => regex.to_string(),
        (None, None) => String::new(),
    };
    let mut filter = Regex::with_options(filter.as_str(), true, false)?.searcher();
    // Заданы оба условия: тела отбирает подстрока, поэтому и строки ищет она.
    let mut lines = match query.regex {
        Some(regex) if query.pattern.is_none() => match Regex::new(regex) {
            Ok(regex) => Some(regex.searcher()),
            Err(message) => return Err(format!("grep_body: невалидный regex: {message}")),
        },
        _ => None,
    };
    let lowered = query.pattern.unwrap_or("").to_lowercase();
    let mut out = Vec::new();
    for (file, entry) in index.files.iter().enumerate() {
        if let Some(language) = query.language {
            if entry.language.as_str() != language {
                continue;
            }
        }
        if entry.functions + entry.classes == 0 {
            continue;
        }
        let rows = index.rows(file);
        let content = index.text(file);
        for body in bodies(index, &rows, content.as_str()) {
            if out.len() >= query.limit {
                return Ok(out);
            }
            let is_found = if body.text.contains('\r') {
                filter.is_match(body.text.replace("\r\n", "\n").as_str())
            } else {
                filter.is_match(body.text)
            };
            if is_found {
                out.push(record(entry.path.as_str(), &body, &mut lines, &lowered));
            }
        }
    }
    Ok(out)
}

fn record(path: &str, body: &Body, lines: &mut Option<Searcher>, lowered: &str) -> Json {
    let mut matched = Vec::new();
    let mut count = 0;
    for (at, line) in body.text.lines().enumerate() {
        let is_found = match lines {
            Some(searcher) => searcher.is_match(line),
            None => line.to_lowercase().contains(lowered),
        };
        if is_found {
            count += 1;
            if matched.len() < LINES_SHOWN {
                matched.push(number(body.line_start + at));
            }
        }
    }
    let mut fields = vec![
        field("file_path", Json::text(path)),
        field("name", Json::text(body.name)),
        field("kind", Json::text(body.kind)),
        field("line_start", number(body.line_start)),
        field("line_end", number(body.line_end)),
        field("match_lines", Json::Array(matched)),
    ];
    if count > LINES_SHOWN {
        fields.push(field("match_count", number(count)));
    }
    Json::Object(fields)
}

fn number(value: usize) -> Json {
    Json::Int(value as i64)
}
