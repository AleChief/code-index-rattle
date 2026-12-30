//! `find_symbol`, `get_imports`, `get_file_summary`.

use crate::cap::cap_response;
use crate::derived::{Notes, mark_missing};
use crate::files::missing_file;
use crate::hints;
use crate::json::{count, error, failed, maybe, object, set, take, wrap};
use crate::names::indexed_symbol;
use crate::page::{self, PageInfo, Window};
use crate::paths::PathMatcher;
use crate::records::{
    class_hit, function_hit, import_record, incomplete, short_doc, variable_record,
};
use crate::scope::{Scope, Usage};
use crate::source::{Source, add_binding_hint};
use crate::store::{self, Kind, Symbols, path_of, resolve_path};
use crate::symbols::{LOCATION_CAP, path_matcher, paths_of};
use ci_base::index::{Index, Ref};
use ci_base::rows::{Class, Function};
use ci_json::Json;

const IMPORTS_LIMIT: usize = 200;
/// Больше функций или классов в файле — карта без подробностей.
const MAP_DETAIL: usize = 120;

/// Имена этого файла — имена 1С: он модуль либо, когда нужны и `metadata`, описание
/// объекта конфигурации в XML.
fn has_1c_names(index: &Index, at: Ref, metadata: bool) -> bool {
    match index.files.get(at.file) {
        Some(entry) => entry.language == "bsl" || (metadata && entry.language == "xml_1c"),
        None => false,
    }
}

/// Дописывает определения 1С с тем же именем в другом регистре.
fn add_any_case(index: &Index, kind: Kind, name: &str, metadata: bool, rows: &mut Vec<Ref>) {
    let exact = rows.len();
    for at in store::by_name_any_case(index, kind, name) {
        if !rows[..exact].contains(&at) && has_1c_names(index, at, metadata) {
            rows.push(at);
        }
    }
}

fn keep_paths(index: &Index, matcher: &PathMatcher, rows: &mut Vec<Ref>) {
    let mut passed = Vec::with_capacity(rows.len());
    for at in rows.iter() {
        passed.push(matcher.is_match(path_of(index, at.file)));
    }
    *rows = crate::paths::keep_passed(std::mem::take(rows), &passed);
}

/// Общий предел на все виды находок: сначала функции, потом остальные.
fn truncate_all(found: &mut Symbols, limit: usize) {
    let mut left = limit;
    found.functions.truncate(left);
    left -= found.functions.len();
    found.classes.truncate(left);
    left -= found.classes.len();
    found.variables.truncate(left);
    left -= found.variables.len();
    found.imports.truncate(left);
}

/// Записи страницы: каждый вид листается своим смещением.
fn page_of(found: &Symbols, offset: usize, cap: usize) -> Symbols {
    let cut = |rows: &[Ref]| {
        let page = page::span(rows.len(), offset, cap);
        rows[page.from..page.to].to_vec()
    };
    Symbols {
        functions: cut(&found.functions),
        classes: cut(&found.classes),
        variables: cut(&found.variables),
        imports: cut(&found.imports),
    }
}

fn symbol_paths(index: &Index, found: &Symbols) -> Vec<String> {
    let mut out = Vec::new();
    for rows in [
        &found.functions,
        &found.classes,
        &found.variables,
        &found.imports,
    ] {
        for path in paths_of(index, rows) {
            out.push(path);
        }
    }
    out
}

fn symbol_payload(index: &Index, found: &Symbols) -> Vec<(String, Json)> {
    let mut functions = Vec::new();
    for at in &found.functions {
        if let Some(row) = store::function(index, *at) {
            functions.push(Json::Object(function_hit(&row, path_of(index, at.file))));
        }
    }
    let mut classes = Vec::new();
    for at in &found.classes {
        if let Some(row) = store::class(index, *at) {
            classes.push(Json::Object(class_hit(&row, path_of(index, at.file))));
        }
    }
    let mut variables = Vec::new();
    for at in &found.variables {
        if let Some(row) = store::variable(index, *at) {
            let mut record = variable_record(&row);
            set(&mut record, "path", Json::text(path_of(index, at.file)));
            variables.push(Json::Object(record));
        }
    }
    let mut imports = Vec::new();
    for at in &found.imports {
        if let Some(row) = store::import(index, *at) {
            let mut record = import_record(&row);
            set(&mut record, "path", Json::text(path_of(index, at.file)));
            imports.push(Json::Object(record));
        }
    }
    let mut out = Vec::new();
    set(&mut out, "functions", Json::Array(functions));
    set(&mut out, "classes", Json::Array(classes));
    set(&mut out, "variables", Json::Array(variables));
    set(&mut out, "imports", Json::Array(imports));
    out
}

fn counts_of(found: &Symbols) -> [usize; 4] {
    [
        found.functions.len(),
        found.classes.len(),
        found.variables.len(),
        found.imports.len(),
    ]
}

fn largest(counts: &[usize; 4]) -> usize {
    let mut most = 0;
    for size in counts {
        most = most.max(*size);
    }
    most
}

/// Поля рядом с находками. `cap` — записей каждого вида на странице, `limit` — общий предел
/// в наборе репозиториев: набран целиком — дальше могло быть ещё.
fn symbol_extra(
    source: &Source,
    counts: &[usize; 4],
    page: &PageInfo,
    cap: usize,
    limit: Option<usize>,
) -> Vec<(String, Json)> {
    let total = counts[0] + counts[1] + counts[2] + counts[3];
    let is_full = match limit {
        Some(limit) => total >= limit,
        None => false,
    };
    let mut out = Vec::new();
    if page.shown == 0 {
        let hint = if source.index.files.is_empty() {
            hints::HINT_EMPTY_INDEX
        } else if source.is_bsl() {
            hints::HINT_FIND_SYMBOL_EMPTY_BSL
        } else {
            hints::HINT_FIND_SYMBOL_EMPTY
        };
        set(&mut out, "hint", Json::text(hint));
    } else if page.has_more || is_full {
        let totals = object(vec![
            ("functions", count(counts[0])),
            ("classes", count(counts[1])),
            ("variables", count(counts[2])),
            ("imports", count(counts[3])),
        ]);
        let hint = "Локаций больше cap — показаны первые по каждой категории. \
                    Сузьте path_glob к нужному файлу.";
        set(&mut out, "truncated", Json::Bool(true));
        set(&mut out, "shown_cap", count(cap));
        set(&mut out, "lower_bound_only", Json::Bool(limit.is_some()));
        set(&mut out, "totals", totals);
        set(&mut out, "hint", Json::text(hint));
    }
    out
}

/// Условия `find_symbol`.
#[derive(Debug, Clone, Default)]
pub struct FindQuery {
    pub name: String,
    pub language: Option<String>,
    pub path_glob: Option<String>,
    pub window: Window,
}

/// Больше записей одного вида `find_symbol` на странице не показывает.
const MOST_LOCATIONS: usize = 500;

/// Находки с общим пределом `limit`, которым набор репозиториев ограничивает всех.
fn symbols_of(
    source: &Source,
    name: &str,
    query: &FindQuery,
    matcher: &Option<PathMatcher>,
    limit: Option<usize>,
) -> Symbols {
    let index = source.index;
    let language = query.language.as_deref();
    let bsl = source.wants_bsl(language);
    let mut found = match limit {
        Some(limit) => {
            store::find_symbol_limited(index, name, language, query.path_glob.as_deref(), limit)
        }
        None => store::find_symbol(index, name, language),
    };
    // `language="bsl"` оставляет только модули.
    let metadata = language.is_none();
    if bsl {
        add_any_case(index, Kind::Function, name, metadata, &mut found.functions);
        add_any_case(index, Kind::Class, name, metadata, &mut found.classes);
    }
    if let Some(matcher) = matcher {
        keep_paths(index, matcher, &mut found.functions);
        keep_paths(index, matcher, &mut found.classes);
        keep_paths(index, matcher, &mut found.variables);
        keep_paths(index, matcher, &mut found.imports);
    }
    let left = match limit {
        Some(limit) => limit
            .saturating_sub(found.functions.len() + found.classes.len() + found.variables.len()),
        None => usize::MAX,
    };
    if bsl && left > 0 {
        for at in store::variables_any_case(index, name, metadata, matcher, left) {
            found.variables.push(at);
        }
    }
    if let Some(limit) = limit {
        truncate_all(&mut found, limit);
    }
    found
}

pub fn find_symbol(source: &Source, query: &FindQuery, scope: &mut Scope) -> Json {
    let index = source.index;
    let limit = scope.limit;
    let name = indexed_symbol(index, query.name.as_str());
    let name = name.as_str();
    let matcher = match path_matcher(&query.path_glob) {
        Ok(matcher) => matcher,
        Err(message) => return failed("path_glob", message.as_str()),
    };
    let found = symbols_of(source, name, query, &matcher, limit);
    let cap = match (limit, query.window.limit) {
        (Some(limit), _) => limit,
        (None, Some(limit)) => ci_proved::bound_size(limit, 1, MOST_LOCATIONS),
        (None, None) => LOCATION_CAP,
    };
    let offset = query.window.offset;
    let counts = counts_of(&found);
    let most = largest(&counts);
    // Каждый вид листается одним смещением, и страница кончается вместе с самым длинным.
    let whole = page::span(most, offset, cap);
    let info = PageInfo::of_total(offset, whole.to - whole.from, most);
    let shown = page_of(&found, offset, cap);
    record_symbols(&page_of(&found, offset, usize::MAX), scope);
    let paths = symbol_paths(index, &shown);
    let mut payload = symbol_payload(index, &shown);
    Notes::of(index, &paths).apply(&mut payload);
    mark_missing(&mut payload, index, &paths);
    let mut extra = symbol_extra(source, &counts, &info, cap, limit);
    let total = counts[0] + counts[1] + counts[2] + counts[3];
    add_binding_hint(&mut extra, source, name, total);
    info.put(&mut extra);
    wrap(Json::Object(payload), extra)
}

/// Учитывает просмотренные файлы и находки в общем расходе вызова.
fn record_symbols(found: &Symbols, scope: &mut Scope) {
    let mut files = Vec::new();
    for rows in [
        &found.functions,
        &found.classes,
        &found.variables,
        &found.imports,
    ] {
        for at in rows {
            files.push(at.file);
        }
    }
    let matches = files.len();
    files.sort();
    files.dedup();
    let usage = Usage {
        files: files.len(),
        matches,
        ..Usage::default()
    };
    scope.record(&usage, &files);
}

/// Условия `get_imports`.
#[derive(Debug, Clone, Default)]
pub struct ImportQuery {
    pub file_id: Option<i64>,
    pub path: Option<String>,
    pub module: Option<String>,
    pub language: Option<String>,
    pub window: Window,
}

/// Отказ: файла с таким путём в индексе нет.
fn no_such_file(index: &Index, path: &str) -> Json {
    let mut out = vec![("error", Json::String(format!("Файл '{path}' не найден")))];
    if index.files.is_empty() {
        out.push(("hint", Json::text(hints::HINT_EMPTY_INDEX)));
    }
    missing_file(index, path, object(out))
}

/// Импорты файла (`path` или `file_id`) либо все места, где импортируют `module`. `path`
/// вместе с `module` — импорты этого модуля в одном файле.
pub fn get_imports(index: &Index, query: &ImportQuery) -> Json {
    let mut named = None;
    if let Some(path) = &query.path {
        named = match resolve_path(index, path.as_str()) {
            Ok(Some(at)) => Some(at),
            Ok(None) => return no_such_file(index, path.as_str()),
            Err(message) => return failed("get_imports", message.as_str()),
        };
    }
    let language = query.language.as_deref();
    let (mut rows, hint) = match (named, query.file_id, &query.module) {
        (Some(file), _, Some(module)) => {
            let mut rows = store::imports_of_module(index, module.as_str(), language);
            rows.retain(|at| at.file == file);
            (rows, hints::HINT_IMPORTS_MODULE_EMPTY)
        }
        (Some(file), _, None) => (
            store::imports_of_file(index, file),
            hints::HINT_IMPORTS_FILE_EMPTY,
        ),
        // `file_id` вместе с `module` всегда отдавал все импорты файла.
        (None, Some(id), _) => {
            let rows = match usize::try_from(id) {
                Ok(id) if id > 0 => store::imports_of_file(index, id - 1),
                _ => Vec::new(),
            };
            (rows, hints::HINT_IMPORTS_FILE_EMPTY)
        }
        (None, None, Some(module)) => (
            store::imports_of_module(index, module.as_str(), language),
            hints::HINT_IMPORTS_MODULE_EMPTY,
        ),
        (None, None, None) => {
            return error("Укажите path (или file_id) либо module");
        }
    };
    let cap = query.window.limit.unwrap_or(IMPORTS_LIMIT);
    let page = page::slice(&mut rows, query.window.offset, cap);
    let mut extra = Vec::new();
    if page.has_more {
        set(&mut extra, "truncated", Json::Bool(true));
        set(&mut extra, "total", count(page.total.unwrap_or(0)));
        set(&mut extra, "limit", count(cap));
    } else if page.total == Some(0) {
        set(&mut extra, "hint", Json::text(hint));
    }
    page.put(&mut extra);
    wrap(import_list(index, &rows), extra)
}

fn import_list(index: &Index, rows: &[Ref]) -> Json {
    let mut out = Vec::new();
    for at in rows {
        if let Some(row) = store::import(index, *at) {
            let mut record = import_record(&row);
            // Без пути строка не говорит, какой файл импортирует модуль.
            let path = Json::text(path_of(index, at.file));
            set(&mut record, "file_path", path);
            out.push(Json::Object(record));
        }
    }
    Json::Array(out)
}

fn function_card(row: &Function, compact: bool) -> Json {
    let mut out = vec![
        ("name", Json::text(row.name.as_str())),
        ("line_start", count(row.line_start)),
        ("line_end", count(row.line_end)),
        ("override_type", maybe(&row.override_type)),
    ];
    if !compact {
        out.push(("qualified_name", maybe(&row.qualified_name)));
        out.push(("args", maybe(&row.args)));
        out.push(("return_type", maybe(&row.return_type)));
        out.push(("is_async", Json::Bool(row.is_async)));
        out.push(("docstring", short_doc(&row.docstring)));
        out.push(("override_target", maybe(&row.override_target)));
    }
    object(out)
}

fn class_card(row: &Class, compact: bool) -> Json {
    let mut out = vec![
        ("name", Json::text(row.name.as_str())),
        ("line_start", count(row.line_start)),
        ("line_end", count(row.line_end)),
    ];
    if !compact {
        out.push(("bases", maybe(&row.bases)));
        out.push(("docstring", short_doc(&row.docstring)));
    }
    object(out)
}

fn functions_map(rows: &[Function]) -> Json {
    let mut order = Vec::new();
    let mut at = 0;
    while at < rows.len() {
        order.push(at);
        at += 1;
    }
    order.sort_by(|a, b| rows[*a].line_start.cmp(&rows[*b].line_start));
    let mut out = Vec::new();
    for at in order {
        out.push(function_card(&rows[at], rows.len() > MAP_DETAIL));
    }
    Json::Array(out)
}

fn classes_map(rows: &[Class]) -> Json {
    let mut order = Vec::new();
    let mut at = 0;
    while at < rows.len() {
        order.push(at);
        at += 1;
    }
    order.sort_by(|a, b| rows[*a].line_start.cmp(&rows[*b].line_start));
    let mut out = Vec::new();
    for at in order {
        out.push(class_card(&rows[at], rows.len() > MAP_DETAIL));
    }
    Json::Array(out)
}

/// Переменные вместе со служебными номерами: оригинал снимает их уже после сокращения ответа.
fn variables_map(index: &Index, file: usize) -> Json {
    let mut first = 1;
    for entry in &index.files[..file] {
        first += entry.variables;
    }
    let records = index.rows(file);
    let rows = &records.variables;
    let mut order = Vec::new();
    let mut at = 0;
    while at < rows.len() {
        order.push(at);
        at += 1;
    }
    order.sort_by(|a, b| rows[*a].line.cmp(&rows[*b].line));
    let mut out = Vec::new();
    for at in order {
        let mut row = variable_record(&rows[at]);
        set(&mut row, "id", count(first + at));
        set(&mut row, "file_id", count(file + 1));
        out.push(Json::Object(row));
    }
    Json::Array(out)
}

/// Импорты файла вместе со служебными номерами.
fn imports_map(index: &Index, file: usize) -> Json {
    let mut first = 1;
    for entry in &index.files[..file] {
        first += entry.imports;
    }
    let mut out = Vec::new();
    for at in store::imports_of_file(index, file) {
        if let Some(import) = store::import(index, at) {
            let mut row = import_record(&import);
            set(&mut row, "id", count(first + at.item));
            set(&mut row, "file_id", count(file + 1));
            out.push(Json::Object(row));
        }
    }
    Json::Array(out)
}

/// Снимает служебные поля у файла, импортов и переменных готовой карты.
fn strip_plumbing(summary: &mut Json) {
    match summary {
        Json::Object(fields) => {
            let mut at = 0;
            while at < fields.len() {
                match fields[at].0.as_str() {
                    "id" | "file_id" | "node_hash" | "content_hash" => {
                        fields.remove(at);
                    }
                    "file" | "imports" | "variables" | "items" => {
                        strip_plumbing(&mut fields[at].1);
                        at += 1;
                    }
                    _ => at += 1,
                }
            }
        }
        Json::Array(items) => {
            for item in items.iter_mut() {
                if let Json::Object(fields) = item {
                    fields.retain(|field| field.0 != "id" && field.0 != "file_id");
                }
            }
        }
        _ => {}
    }
}

/// Карта файла плоским списком: функции, классы, импорты и переменные записями с `kind`.
fn flat_items(map: &mut Vec<(String, Json)>) -> Vec<Json> {
    let mut items = Vec::new();
    for (key, kind) in [
        ("functions", "function"),
        ("classes", "class"),
        ("imports", "import"),
        ("variables", "variable"),
    ] {
        let Some(Json::Array(rows)) = take(map, key) else {
            continue;
        };
        for mut row in rows {
            if let Json::Object(fields) = &mut row {
                set(fields, "kind", Json::text(kind));
            }
            items.push(row);
        }
    }
    items
}

/// Карта файла. `list` — плоским списком, страницами с `offset`.
pub fn get_file_summary(
    index: &Index,
    path: &str,
    list: bool,
    offset: usize,
    budget: usize,
) -> Json {
    let at = match resolve_path(index, path) {
        Ok(Some(at)) => at,
        Ok(None) => return no_such_file(index, path),
        Err(message) => {
            let text = format!("get_file_summary: {message}");
            return missing_file(index, path, error(text.as_str()));
        }
    };
    let entry = &index.files[at];
    let rows = index.rows(at);
    let functions = entry.functions;
    let classes = entry.classes;
    let note = if functions > MAP_DETAIL || classes > MAP_DETAIL {
        "большой модуль: компактная карта (только имена+строки); сигнатура/docstring/тело — get_function(name) / read_file(line_start,line_end)"
    } else {
        "карта файла без тел функций/классов; тело — get_function(name) или read_file(line_start,line_end)"
    };
    let file = object(vec![
        ("id", count(at + 1)),
        ("content_hash", Json::text(entry.content_hash.as_str())),
        ("path", Json::text(entry.path.as_str())),
        ("language", Json::text(entry.language.as_str())),
        ("lines_total", count(entry.lines_total)),
        ("indexed_at", Json::text(entry.indexed_at.as_str())),
        ("mtime", Json::Int(entry.mtime)),
        ("file_size", Json::Int(entry.size)),
    ]);
    let mut out = vec![
        ("file", file),
        ("functions", functions_map(&rows.functions)),
        ("functions_total", count(functions)),
        ("classes", classes_map(&rows.classes)),
        ("classes_total", count(classes)),
        ("imports", imports_map(index, at)),
        ("variables", variables_map(index, at)),
        ("note", Json::text(note)),
    ];
    if let Some(issue) = &rows.incomplete {
        out.push(("parse_incomplete", Json::Object(incomplete(issue))));
    }
    let mut summary = object(out);
    if list || offset > 0 {
        let mut map = match summary {
            Json::Object(map) => map,
            other => return other,
        };
        let items = flat_items(&mut map);
        let mut summary = page::list_page(map, items, offset, budget);
        strip_plumbing(&mut summary);
        return wrap(summary, Vec::new());
    }
    let is_cut = cap_response(&mut summary, budget);
    strip_plumbing(&mut summary);
    if let (true, Json::Object(fields)) = (is_cut, &mut summary) {
        let pin = object(vec![("list", Json::Bool(true))]);
        set(fields, "page", page::first(None, pin));
    }
    wrap(summary, Vec::new())
}
