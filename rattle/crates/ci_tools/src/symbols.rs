//! `search_function`, `search_class`, `search_text`, `get_function`, `get_class`.

use crate::derived::Notes;
use crate::files::without_mark;
use crate::hints;
use crate::json::{count, failed, object, set, texts, wrap};
use crate::names::{definitions, functions_by_full_name, indexed_symbol, searched_symbol};
use crate::page::{self, PageInfo, Window};
use crate::paths::PathMatcher;
use crate::records::{class_hit, class_record, function_hit, function_record, incomplete, squeeze};
use crate::scope::{Limits, Scope};
use crate::source::{Source, add_binding_hint};
use crate::store::{self, Kind, path_of};
use crate::unicode::nfc;
use crate::view;
use ci_base::index::{Index, Ref};
use ci_json::Json;

const SEARCH_LIMIT: usize = 20;
/// Больше одноимённых определений отдаются без тел.
const MULTI_DEF: usize = 5;
/// Столько процедур расширений показывается у одной функции.
const OVERRIDES_SHOWN: usize = 5;
/// Столько локаций показывается у горячего имени.
pub const LOCATION_CAP: usize = 50;

/// Условия нечёткого поиска.
#[derive(Debug, Clone, Default)]
pub struct Query {
    pub text: String,
    pub window: Window,
    pub language: Option<String>,
    pub path_glob: Option<String>,
}

impl Query {
    /// Строк на странице.
    fn want(&self) -> usize {
        self.window.limit.unwrap_or(SEARCH_LIMIT)
    }

    /// Сколько строк найти: страница и ещё одна, по ней видно, что показано не всё.
    fn need(&self) -> usize {
        self.window
            .offset
            .saturating_add(self.want())
            .saturating_add(1)
    }

    /// Отрезает от найденного страницу.
    fn page<T>(&self, rows: &mut Vec<T>) -> PageInfo {
        let start = page::span(rows.len(), self.window.offset, 0).from;
        rows.drain(..start);
        page::cut(rows, self.window.offset, self.want())
    }
}

/// Образец пути; `None` — отбора нет.
pub fn path_matcher(pattern: &Option<String>) -> Result<Option<PathMatcher>, String> {
    match pattern {
        Some(text) => match PathMatcher::new(text.as_str()) {
            Ok(matcher) => Ok(Some(matcher)),
            Err(message) => Err(message),
        },
        None => Ok(None),
    }
}

/// Поля рядом с `result`: подсказка на пустой ответ либо отметка, что показано не всё.
fn search_extra(index: &Index, hint: &str, page: &PageInfo, limit: usize) -> Vec<(String, Json)> {
    let mut out = Vec::new();
    if page.shown == 0 {
        let hint = if index.files.is_empty() {
            hints::HINT_EMPTY_INDEX
        } else {
            hint
        };
        set(&mut out, "hint", Json::text(hint));
    }
    if page.has_more {
        set(&mut out, "truncated", Json::Bool(true));
        set(&mut out, "limit", count(limit));
    }
    page.put(&mut out);
    out
}

/// Пути файлов находок в порядке выдачи.
pub fn paths_of(index: &Index, rows: &[Ref]) -> Vec<String> {
    let mut out = Vec::new();
    for at in rows {
        out.push(path_of(index, at.file).to_string());
    }
    out
}

fn hit(index: &Index, kind: Kind, at: Ref) -> Vec<(String, Json)> {
    let path = path_of(index, at.file);
    match kind {
        Kind::Function => match store::function(index, at) {
            Some(row) => function_hit(&row, path),
            None => Vec::new(),
        },
        Kind::Class => match store::class(index, at) {
            Some(row) => class_hit(&row, path),
            None => Vec::new(),
        },
    }
}

pub fn search_symbols(source: &Source, kind: Kind, query: &Query, scope: &mut Scope) -> Json {
    let index = source.index;
    let is_function = kind == Kind::Function;
    let tool = if is_function {
        "search_function"
    } else {
        "search_class"
    };
    let hint = if query.language.is_some() || query.path_glob.is_some() {
        hints::HINT_SEARCH_EMPTY_FILTERED
    } else if is_function && source.is_bsl() {
        hints::HINT_SEARCH_EMPTY_BSL
    } else {
        hints::HINT_SEARCH_EMPTY
    };
    let text = if is_function {
        searched_symbol(index, query.text.as_str())
    } else {
        query.text.clone()
    };
    let text = text.as_str();
    let language = query.language.as_deref();
    let found = match path_matcher(&query.path_glob) {
        Ok(Some(paths)) => {
            store::search_in_path(index, kind, text, query.need(), language, &paths, scope)
        }
        Ok(None) => store::search(index, kind, text, query.need(), language, scope),
        Err(message) => return failed("path_glob", message.as_str()),
    };
    let mut rows = match found {
        Ok(rows) => rows,
        Err(message) => return failed(tool, message.as_str()),
    };
    let page = query.page(&mut rows);
    let mut extra = search_extra(index, hint, &page, query.want());
    if is_function {
        add_binding_hint(&mut extra, source, text, rows.len());
    }
    let mut hits = Vec::new();
    for at in &rows {
        hits.push(Json::Object(hit(index, kind, *at)));
    }
    Notes::of(index, &paths_of(index, &rows)).apply(&mut extra);
    wrap(Json::Array(hits), extra)
}

/// Вырезка из текста вокруг первого слова запроса.
fn snippet(content: &str, query: &str) -> String {
    const WINDOW: usize = 80;
    let mut needle = String::new();
    for word in query.split(|c: char| !c.is_alphanumeric() && c != '_') {
        if !word.is_empty() {
            needle = word.to_lowercase();
            break;
        }
    }
    let mut center = 0;
    if !needle.is_empty() {
        if let Some(at) = content.to_lowercase().find(needle.as_str()) {
            center = at.min(content.len());
        }
    }
    let mut start = center.saturating_sub(WINDOW);
    let mut end = (center + needle.len() + WINDOW).min(content.len());
    while start > 0 && !content.is_char_boundary(start) {
        start -= 1;
    }
    while end < content.len() && !content.is_char_boundary(end) {
        end += 1;
    }
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    out.push_str(squeeze(&content[start..end]).as_str());
    if end < content.len() {
        out.push('…');
    }
    out
}

pub fn search_text(index: &Index, query: &Query, scope: &mut Scope) -> Json {
    let text = query.text.as_str();
    let language = query.language.as_deref();
    let paths = match path_matcher(&query.path_glob) {
        Ok(paths) => paths,
        Err(message) => return failed("path_glob", message.as_str()),
    };
    let mut rows = match store::search_text(index, text, query.need(), language, &paths, scope) {
        Ok(rows) => rows,
        Err(message) => return failed("search_text", message.as_str()),
    };
    let page = query.page(&mut rows);
    let mut paths = Vec::new();
    let mut items = Vec::new();
    for file in &rows {
        let entry = &index.files[*file];
        let snippet = snippet(without_mark(index.text(*file).as_str()), text);
        paths.push(entry.path.clone());
        items.push(object(vec![
            ("path", Json::text(entry.path.as_str())),
            ("snippet", Json::String(snippet)),
        ]));
    }
    let mut extra = search_extra(index, hints::HINT_SEARCH_TEXT_EMPTY, &page, query.want());
    Notes::of(index, &paths).apply(&mut extra);
    wrap(Json::Array(items), extra)
}

/// Дописывает в запись функции свежесть файла и признак неполного разбора.
fn add_file_state(record: &mut Vec<(String, Json)>, index: &Index, file: usize) {
    if let Some(entry) = index.files.get(file) {
        view::add_freshness(record, index, entry);
        if !entry.is_incomplete {
            return;
        }
        if let Some(issue) = &index.rows(file).incomplete {
            set(record, "parse_incomplete", Json::Object(incomplete(issue)));
        }
    }
}

/// Имя метода 1С для сравнения: регистр, «ё» и форма Unicode не важны.
fn method_key(name: &str) -> String {
    nfc(name).to_lowercase().replace('ё', "е")
}

/// Файлы, где функция объявлена в тексте, но разбор её потерял.
fn lost_functions(index: &Index, name: &str, matcher: &Option<PathMatcher>) -> Vec<Json> {
    let key = method_key(name);
    let mut out = Vec::new();
    for (at, entry) in index.files.iter().enumerate() {
        if !entry.is_incomplete {
            continue;
        }
        if let Some(matcher) = matcher {
            if !matcher.is_match(entry.path.as_str()) {
                continue;
            }
        }
        let rows = index.rows(at);
        let issue = match &rows.incomplete {
            Some(issue) => issue,
            None => continue,
        };
        let mut lost = false;
        for missing in &issue.missing {
            if method_key(missing.as_str()) == key {
                lost = true;
                break;
            }
        }
        if lost {
            let mut note = incomplete(issue);
            set(&mut note, "path", Json::text(entry.path.as_str()));
            out.push(Json::Object(note));
        }
    }
    out
}

fn nothing_found(
    index: &Index,
    kind: Kind,
    name: &str,
    matcher: &Option<PathMatcher>,
    scope: &mut Scope,
) -> Vec<(String, Json)> {
    let mut extra = Vec::new();
    if kind == Kind::Function && index.files.is_empty() {
        set(&mut extra, "hint", Json::text(hints::HINT_EMPTY_INDEX));
        return extra;
    }
    set(&mut extra, "hint", Json::text(hints::HINT_GET_EMPTY));
    let similar = store::suggest(index, kind, name, 5, scope);
    if !similar.is_empty() {
        set(&mut extra, "did_you_mean", texts(&similar));
    }
    if kind == Kind::Function {
        let lost = lost_functions(index, name, matcher);
        if !lost.is_empty() {
            set(&mut extra, "hint", Json::text(hints::HINT_GET_LOST));
            set(&mut extra, "parse_incomplete", Json::Array(lost));
        }
    }
    extra
}

/// Процедуры расширений, которые связаны с этой.
fn add_overrides(record: &mut Vec<(String, Json)>, source: &Source, name: &str, path: &str) {
    let mut rows = source.bindings.function_overrides(source.index, name, path);
    if rows.len() > OVERRIDES_SHOWN {
        rows.truncate(OVERRIDES_SHOWN);
        set(record, "extension_overrides_truncated", Json::Bool(true));
    }
    if !rows.is_empty() {
        set(record, "extension_overrides", Json::Array(rows));
    }
}

/// Условия `get_function` и `get_class`.
#[derive(Debug, Clone, Default)]
pub struct SymbolQuery {
    pub name: String,
    pub path_glob: Option<String>,
    pub language: Option<String>,
    pub offset: usize,
}

/// Столько файлов называет подсказка о других языках.
const OTHER_LANGUAGES_SHOWN: usize = 5;

/// Оставляет записи на языке `language`. Не осталось ничего только из-за языка — подсказка
/// с файлами, где это имя есть.
fn retain_language(index: &Index, rows: &mut Vec<Ref>, language: Option<&str>) -> Option<String> {
    let language = match language {
        Some(language) if !language.is_empty() => language,
        _ => return None,
    };
    let mut kept = Vec::new();
    let mut other = Vec::new();
    for at in rows.iter() {
        let entry = &index.files[at.file];
        if entry.language == language {
            kept.push(*at);
        } else if other.len() < OTHER_LANGUAGES_SHOWN {
            other.push(format!("{} ({})", entry.path, entry.language));
        }
    }
    *rows = kept;
    if !rows.is_empty() || other.is_empty() {
        return None;
    }
    Some(format!(
        "Определений на языке '{language}' нет. Это имя есть на другом языке: {}. \
         Снимите language= или укажите нужный язык.",
        other.join(", ")
    ))
}

/// Записи с телами.
fn symbol_records(source: &Source, kind: Kind, rows: &[Ref], limits: &Limits) -> Vec<Json> {
    let index = source.index;
    let mut out = Vec::new();
    for at in rows {
        let path = path_of(index, at.file);
        match kind {
            Kind::Function => {
                if let Some(row) = store::function(index, *at) {
                    let body = index.body(at.file, &row.body);
                    let mut record = function_record(&row, body.as_str(), path, limits);
                    add_overrides(&mut record, source, row.name.as_str(), path);
                    add_file_state(&mut record, index, at.file);
                    out.push(Json::Object(record));
                }
            }
            Kind::Class => {
                if let Some(row) = store::class(index, *at) {
                    let body = index.body(at.file, &row.body);
                    let record = class_record(&row, body.as_str(), path, limits);
                    out.push(Json::Object(record));
                }
            }
        }
    }
    out
}

/// Записи без тел: у горячего имени тела всех определений раздули бы ответ.
fn locations(index: &Index, kind: Kind, mut rows: Vec<Ref>, offset: usize) -> Json {
    let page = page::slice(&mut rows, offset, LOCATION_CAP);
    let mut out = Vec::new();
    for at in &rows {
        let mut record = hit(index, kind, *at);
        if kind == Kind::Function {
            add_file_state(&mut record, index, at.file);
        }
        out.push(Json::Object(record));
    }
    let mut extra = Vec::new();
    set(&mut extra, "hint", Json::text(hints::HINT_GET_MULTI));
    set(&mut extra, "total", count(page.total.unwrap_or(0)));
    set(&mut extra, "shown", count(out.len()));
    set(&mut extra, "truncated", Json::Bool(page.has_more));
    page.put(&mut extra);
    wrap(Json::Array(out), extra)
}

pub fn get_symbol(
    source: &Source,
    kind: Kind,
    query: &SymbolQuery,
    scope: &mut Scope,
    limits: &Limits,
) -> Json {
    let index = source.index;
    let matcher = match path_matcher(&query.path_glob) {
        Ok(matcher) => matcher,
        Err(message) => return failed("path_glob", message.as_str()),
    };
    let name = match kind {
        Kind::Function => indexed_symbol(index, query.name.as_str()),
        Kind::Class => query.name.clone(),
    };
    let name = name.as_str();
    let mut found = definitions(index, kind, name, source.is_bsl());
    if found.is_empty() && kind == Kind::Function {
        found = functions_by_full_name(source, name);
    }
    let mut passed = Vec::with_capacity(found.len());
    for at in &found {
        passed.push(match &matcher {
            Some(matcher) => matcher.is_match(path_of(index, at.file)),
            None => true,
        });
    }
    let mut rows = crate::paths::keep_passed(found, &passed);
    let other = retain_language(index, &mut rows, query.language.as_deref());
    if rows.len() > MULTI_DEF {
        return locations(index, kind, rows, query.offset);
    }
    let is_found = !rows.is_empty();
    // Определений немного: страница несёт те же записи с телами.
    let page = page::slice(&mut rows, query.offset, usize::MAX);
    let mut extra = match other {
        Some(hint) if !index.files.is_empty() => vec![("hint".to_string(), Json::String(hint))],
        _ if is_found => Vec::new(),
        _ => nothing_found(index, kind, name, &matcher, scope),
    };
    page.put(&mut extra);
    wrap(
        Json::Array(symbol_records(source, kind, &rows, limits)),
        extra,
    )
}
