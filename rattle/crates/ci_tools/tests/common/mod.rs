//! Индекс из нескольких строк описания и вызов инструментов поверх него.
#![allow(dead_code)]

use ci_base::index::{Category, FileEntry, Index};
use ci_base::types::{ParsedCall, ParsedClass, ParsedFunction};
use ci_json::Json;
use ci_tools::bindings::{Bindings, NoBindings};
use ci_tools::{Limits, Reply, call_bound};

/// Файл с кодом.
pub fn code(path: &str, language: &str, content: &str) -> FileEntry {
    FileEntry {
        path: path.to_string(),
        language: language.to_string(),
        category: Category::Code,
        size: content.len() as i64,
        lines_total: content.lines().count(),
        content: content.to_string(),
        indexed_at: "2026-01-01T00:00:00+00:00".to_string(),
        ..FileEntry::default()
    }
}

/// Текстовый файл.
pub fn text(path: &str, content: &str) -> FileEntry {
    FileEntry {
        category: Category::Text,
        ..code(path, "text", content)
    }
}

/// Добавляет в файл функции: имя и первая строка. Тело — одна строка.
pub fn with_functions(mut file: FileEntry, functions: &[(&str, usize)]) -> FileEntry {
    for (name, line) in functions {
        file.parsed.functions.push(ParsedFunction {
            name: name.to_string(),
            line_start: *line,
            line_end: *line,
            body: format!("{name}()"),
            ..ParsedFunction::default()
        });
    }
    file
}

pub fn with_classes(mut file: FileEntry, classes: &[(&str, usize)]) -> FileEntry {
    for (name, line) in classes {
        file.parsed.classes.push(ParsedClass {
            name: name.to_string(),
            line_start: *line,
            line_end: *line,
            body: format!("class {name}"),
            ..ParsedClass::default()
        });
    }
    file
}

/// Добавляет в файл вызовы: вызывающая, вызываемая, строка.
pub fn with_calls(mut file: FileEntry, calls: &[(&str, &str, usize)]) -> FileEntry {
    for (caller, callee, line) in calls {
        file.parsed.calls.push(ParsedCall {
            caller: caller.to_string(),
            callee: callee.to_string(),
            line: *line,
        });
    }
    file
}

pub fn index(files: Vec<FileEntry>) -> Index {
    Index::build(String::new(), files)
}

pub fn json(text: &str) -> Json {
    Json::parse(text).unwrap_or_else(|_| panic!("не JSON: {text}"))
}

/// Ответ инструмента по репозиторию `repo`.
pub fn reply(index: &Index, bindings: &dyn Bindings, tool: &str, args: &str) -> Reply {
    let limits = Limits::standard();
    call_bound("repo", index, tool, &json(args), &limits, bindings)
}

pub fn ask_with(index: &Index, bindings: &dyn Bindings, tool: &str, args: &str) -> Json {
    let reply = reply(index, bindings, tool, args);
    assert!(!reply.is_error, "{tool} {args}: {}", reply.text);
    json(reply.text.as_str())
}

/// То же у языка без расширения.
pub fn ask(index: &Index, tool: &str, args: &str) -> Json {
    ask_with(index, &NoBindings, tool, args)
}

/// Значение по пути вида `result.edges.0.path`; чего нет — `null`.
pub fn at<'a>(value: &'a Json, path: &str) -> &'a Json {
    let mut found = value;
    for step in path.split('.') {
        found = match (found, step.parse::<usize>()) {
            (Json::Array(items), Ok(number)) => items.get(number).unwrap_or(&Json::Null),
            _ => found.get(step).unwrap_or(&Json::Null),
        };
    }
    found
}

pub fn str_at<'a>(value: &'a Json, path: &str) -> &'a str {
    at(value, path).as_str().unwrap_or("")
}

pub fn int_at(value: &Json, path: &str) -> i64 {
    at(value, path).as_i64().unwrap_or(-1)
}

pub fn len_at(value: &Json, path: &str) -> usize {
    at(value, path).as_array().map_or(0, |items| items.len())
}

/// Одно поле у всех записей списка.
pub fn column(value: &Json, path: &str, field: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(items) = at(value, path).as_array() {
        for item in items {
            out.push(str_at(item, field).to_string());
        }
    }
    out
}
