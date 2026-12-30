//! Записи индекса в том виде, в каком их отдают инструменты.

use crate::json::{count, maybe, object, set};
use crate::scope::Limits;
use ci_base::rows::{Class, Function};
use ci_base::types::{ParseIncomplete, ParsedImport, ParsedVariable};
use ci_json::Json;

const DOC_CHARS: usize = 200;
const HEAD_LINES: usize = 60;
const TAIL_LINES: usize = 40;

/// Слова текста через один пробел.
pub fn squeeze(text: &str) -> String {
    let mut out = String::new();
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

/// Комментарий к символу одной строкой, не длиннее 200 символов.
pub fn short_doc(doc: &Option<String>) -> Json {
    let text = match doc {
        Some(text) => squeeze(text.as_str()),
        None => return Json::Null,
    };
    let mut out = String::new();
    let mut size = 0;
    for c in text.chars() {
        if size == DOC_CHARS {
            out.push('…');
            break;
        }
        out.push(c);
        size += 1;
    }
    Json::String(out)
}

/// Функция без тела, с путём файла.
pub fn function_hit(row: &Function, path: &str) -> Vec<(String, Json)> {
    fields(vec![
        ("name", Json::text(row.name.as_str())),
        ("qualified_name", maybe(&row.qualified_name)),
        ("file_path", Json::text(path)),
        ("line_start", count(row.line_start)),
        ("line_end", count(row.line_end)),
        ("args", maybe(&row.args)),
        ("return_type", maybe(&row.return_type)),
        ("docstring", short_doc(&row.docstring)),
        ("override_type", maybe(&row.override_type)),
        ("override_target", maybe(&row.override_target)),
    ])
}

/// Класс без тела, с путём файла.
pub fn class_hit(row: &Class, path: &str) -> Vec<(String, Json)> {
    fields(vec![
        ("name", Json::text(row.name.as_str())),
        ("file_path", Json::text(path)),
        ("line_start", count(row.line_start)),
        ("line_end", count(row.line_end)),
        ("bases", maybe(&row.bases)),
        ("docstring", short_doc(&row.docstring)),
    ])
}

fn fields(items: Vec<(&str, Json)>) -> Vec<(String, Json)> {
    match object(items) {
        Json::Object(fields) => fields,
        _ => Vec::new(),
    }
}

/// Функция целиком.
pub fn function_record(
    row: &Function,
    body: &str,
    path: &str,
    limits: &Limits,
) -> Vec<(String, Json)> {
    let mut out = fields(vec![
        ("path", Json::text(path)),
        ("name", Json::text(row.name.as_str())),
        ("qualified_name", maybe(&row.qualified_name)),
        ("line_start", count(row.line_start)),
        ("line_end", count(row.line_end)),
        ("args", maybe(&row.args)),
        ("return_type", maybe(&row.return_type)),
        ("docstring", maybe(&row.docstring)),
        ("body", Json::text(body)),
        ("is_async", Json::Bool(row.is_async)),
        ("override_type", maybe(&row.override_type)),
        ("override_target", maybe(&row.override_target)),
    ]);
    cap_body(&mut out, body, path, row.line_start, row.line_end, limits);
    out
}

/// Класс целиком.
pub fn class_record(row: &Class, body: &str, path: &str, limits: &Limits) -> Vec<(String, Json)> {
    let mut out = fields(vec![
        ("path", Json::text(path)),
        ("name", Json::text(row.name.as_str())),
        ("line_start", count(row.line_start)),
        ("line_end", count(row.line_end)),
        ("bases", maybe(&row.bases)),
        ("docstring", maybe(&row.docstring)),
        ("body", Json::text(body)),
    ]);
    cap_body(&mut out, body, path, row.line_start, row.line_end, limits);
    out
}

pub fn import_record(row: &ParsedImport) -> Vec<(String, Json)> {
    fields(vec![
        ("module", maybe(&row.module)),
        ("name", maybe(&row.name)),
        ("alias", maybe(&row.alias)),
        ("line", count(row.line)),
        ("kind", Json::text(row.kind.as_str())),
    ])
}

pub fn variable_record(row: &ParsedVariable) -> Vec<(String, Json)> {
    fields(vec![
        ("name", Json::text(row.name.as_str())),
        ("value", maybe(&row.value)),
        ("line", count(row.line)),
    ])
}

pub fn incomplete(issue: &ParseIncomplete) -> Vec<(String, Json)> {
    let line = match issue.line {
        Some(line) => count(line),
        None => Json::Null,
    };
    fields(vec![
        ("reason", Json::text(issue.reason.as_str())),
        ("line", line),
        ("missing", crate::json::texts(&issue.missing)),
    ])
}

/// Очень длинное тело заменяет началом и концом с указанием, как прочитать остальное.
fn cap_body(
    record: &mut Vec<(String, Json)>,
    body: &str,
    path: &str,
    line_start: usize,
    line_end: usize,
    limits: &Limits,
) {
    // Символов не больше, чем байтов: короткое тело считать незачем.
    if limits.body_chars == 0 || body.len() <= limits.body_chars {
        return;
    }
    let chars = body.chars().count();
    let lines: Vec<&str> = body.lines().collect();
    let total = lines.len();
    if chars <= limits.body_chars || total <= HEAD_LINES + TAIL_LINES {
        return;
    }
    let head = lines[..HEAD_LINES].join("\n");
    let tail = lines[total - TAIL_LINES..].join("\n");
    let stub = format!(
        "{head}\n\n…[ТЕЛО УСЕЧЕНО до головы+хвоста: всего {total} строк ({chars} симв.). \
         Показаны первые {HEAD_LINES} и последние {TAIL_LINES}. Нужен фрагмент середины: \
         по СМЫСЛУ (надёжнее — работает и без #Область) — grep_body(repo=<этот repo>, \
         regex=\"<ключевое слово>\", path_glob=\"{path}\", context_lines=20); по СТРОКАМ — \
         read_file(repo=<этот repo>, path=\"{path}\", line_start={line_start}, \
         line_end={line_end}) (сузьте диапазон, иначе вернётся всё тело).]…\n\n{tail}"
    );
    set(record, "body", Json::String(stub));
    set(record, "body_truncated", Json::Bool(true));
    set(record, "body_lines_total", count(total));
    set(record, "body_chars_total", count(chars));
}
