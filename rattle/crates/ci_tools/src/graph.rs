//! Граф вызовов: `get_callers`, `get_callees`, `find_path`.

use crate::bindings::NOT_BSL;
use crate::derived::mark_missing;
use crate::hints;
use crate::json::{count, error, maybe, object, set, wrap};
use crate::names::indexed_symbol;
use crate::page::{self, PageInfo, Window};
use crate::paths::PathMatcher;
use crate::source::{Source, Targets, is_callback, is_proceed_call};
use crate::store::{self, Kind, path_of};
use crate::symbols::paths_of;
use ci_base::index::{Index, Ref};
use ci_base::segment::Names;
use ci_json::Json;
use std::collections::{BTreeSet, HashMap, HashSet};

const CALLS_LIMIT: usize = 200;
/// Столько определений показывается у неоднозначного имени.
const DEFINITIONS_SHOWN: usize = 10;
/// Метод результата вызова: `Фабрика().Метод` парсер 1С пишет с этим началом.
const RESULT_CALL: &str = "().";

/// Условия `get_callers` и `get_callees`.
#[derive(Debug, Clone, Default)]
pub struct CallQuery {
    pub name: String,
    pub language: Option<String>,
    pub window: Window,
    pub path_glob: Option<String>,
    pub callee_path_glob: Option<String>,
    pub include_event_xml: bool,
}

impl CallQuery {
    /// То же с именем, как оно записано в индексе.
    fn indexed(&self, index: &Index) -> CallQuery {
        let mut out = self.clone();
        out.name = indexed_symbol(index, self.name.as_str());
        out
    }
}

fn is_blank(pattern: &Option<String>) -> bool {
    match pattern {
        Some(text) => text.trim().is_empty(),
        None => true,
    }
}

/// Язык запроса не исключает 1С.
pub fn allows_bsl(language: Option<&str>) -> bool {
    match language {
        Some(language) => language == "bsl",
        None => true,
    }
}

/// Определена ли функция с таким именем; у 1С — в любом регистре.
fn is_defined(index: &Index, name: &str, bsl: bool) -> bool {
    if !store::by_name(index, Kind::Function, name).is_empty() {
        return true;
    }
    if bsl {
        for at in store::by_name_any_case(index, Kind::Function, name) {
            if index.files[at.file].language == "bsl" {
                return true;
            }
        }
    }
    false
}

/// Поля пустого ответа графа: подсказка и признак, что функция определена.
pub fn empty_graph(
    source: &Source,
    name: &str,
    language: Option<&str>,
    hint: &str,
) -> Vec<(String, Json)> {
    let mut out = Vec::new();
    set(&mut out, "hint", Json::text(hint));
    if name.contains('.') {
        return out;
    }
    let found = is_defined(source.index, name, source.wants_bsl(language));
    set(&mut out, "found", Json::Bool(found));
    if !found {
        let hint = "Определение функции с таким именем отсутствует в индексе репозитория. \
                    Вызовите get_function для вариантов имени.";
        set(&mut out, "hint", Json::text(hint));
    }
    out
}

fn ends_with_bsl(path: &str) -> bool {
    match path.rsplit_once('.') {
        Some((_, extension)) => extension.eq_ignore_ascii_case("bsl"),
        None => false,
    }
}

/// Пометка, что имя носят несколько функций. `None` — имя однозначно.
pub fn ambiguous_name(index: &Index, name: &str, bsl: bool) -> Option<Vec<(String, Json)>> {
    if name.contains('.') {
        return None;
    }
    let places = store::definition_places(index, name);
    if places.len() < 2 {
        return None;
    }
    let mut shown = Vec::new();
    let mut seen_bsl = false;
    for at in &places {
        if shown.len() == DEFINITIONS_SHOWN {
            break;
        }
        if let Some(row) = store::function(index, *at) {
            let path = path_of(index, at.file);
            seen_bsl = seen_bsl || ends_with_bsl(path);
            let mut item = vec![("path", Json::text(path)), ("line", count(row.line_start))];
            if row.qualified_name.is_some() {
                item.push(("qualified_name", maybe(&row.qualified_name)));
            }
            shown.push(object(item));
        }
    }
    let note = if bsl && seen_bsl {
        "Для прямых вызовов конкретного метода BSL передайте в callee_path_glob путь нужного определения из definitions[].path. \
         В ответ войдут только вызовы с подтверждённым адресом. path_glob ограничивает файлы вызывающих."
    } else {
        "Имя носят несколько функций: вызовы разных определений идут одним списком. \
         Сузьте отбор — path_glob= (glob по файлу вызова) или language=."
    };
    let mut out = Vec::new();
    set(&mut out, "name", Json::text(name));
    set(&mut out, "definitions_total", count(places.len()));
    set(&mut out, "definitions", Json::Array(shown));
    set(&mut out, "note", Json::text(note));
    Some(out)
}

fn call_record(index: &Index, at: Ref) -> Vec<(String, Json)> {
    let mut out = Vec::new();
    if let Some(row) = store::call(index, at) {
        set(&mut out, "caller", Json::text(row.caller.as_str()));
        set(&mut out, "callee", Json::text(row.callee.as_str()));
        set(&mut out, "line", count(row.line));
        set(&mut out, "path", Json::text(path_of(index, at.file)));
    }
    out
}

/// Поля обрезанного списка вызовов.
fn cut_note(total: usize, cap: usize, hint: &str) -> Vec<(String, Json)> {
    let mut out = Vec::new();
    set(&mut out, "truncated", Json::Bool(true));
    set(&mut out, "total", count(total));
    set(&mut out, "limit", count(cap));
    set(&mut out, "hint", Json::text(hint));
    out
}

/// Отбор по пути; пустой образец — без отбора.
fn matcher_of(pattern: &Option<String>) -> Result<Option<PathMatcher>, String> {
    match pattern {
        Some(text) if !text.trim().is_empty() => Ok(Some(PathMatcher::new(text.as_str())?)),
        _ => Ok(None),
    }
}

fn keeps(matcher: &Option<PathMatcher>, path: &str) -> bool {
    match matcher {
        Some(matcher) => matcher.is_match(path),
        None => true,
    }
}

/// Подсказка пустого ответа: если задан отбор по пути, называет его.
fn empty_hint(filtered: bool) -> &'static str {
    if filtered {
        hints::HINT_CALL_GRAPH_EMPTY_WITH_GLOB
    } else {
        hints::HINT_CALL_GRAPH_EMPTY
    }
}

/// Вызовы, привязанные графом к выбранным определениям. Ошибка — готовый ответ.
fn confirmed_callers(
    source: &Source,
    query: &CallQuery,
    target: &PathMatcher,
    matcher: &Option<PathMatcher>,
) -> Result<Vec<Ref>, String> {
    let index = source.index;
    if !allows_bsl(query.language.as_deref()) {
        return Err(NOT_BSL.to_string());
    }
    let accept = |path: &str| target.is_match(path);
    let found = match source
        .bindings
        .resolved_callers(index, query.name.as_str(), &accept)
    {
        Ok(found) => found,
        // Отказ называет параметр: дело в нём, а не в графе.
        Err(message) if message == NOT_BSL => return Err(message),
        Err(message) => return Err(format!("get_callers: {message}")),
    };
    let mut out = Vec::new();
    for at in found {
        if keeps(matcher, path_of(index, at.file)) {
            out.push(at);
        }
    }
    Ok(out)
}

/// Вызовы по имени и за ними — вызовы с квалификатором, которые назвал язык.
fn callers_by_name(source: &Source, query: &CallQuery, matcher: &Option<PathMatcher>) -> Vec<Ref> {
    let index = source.index;
    let name = query.name.as_str();
    let language = query.language.as_deref();
    let mut out = store::calls(index, false, name, language, query.path_glob.as_deref());
    if !allows_bsl(language) {
        return out;
    }
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    for at in &out {
        seen.insert((at.file, at.item));
    }
    for at in source.bindings.qualified_callers(index, name) {
        if keeps(matcher, path_of(index, at.file)) && seen.insert((at.file, at.item)) {
            out.push(at);
        }
    }
    out
}

/// Путь записи о привязке.
pub fn binding_path(binding: &Json) -> Option<&str> {
    match binding.get("path") {
        Some(Json::String(path)) => Some(path.as_str()),
        _ => None,
    }
}

/// Привязки процедуры вне кода, прошедшие отбор по пути.
fn callers_by_metadata(
    source: &Source,
    query: &CallQuery,
    matcher: &Option<PathMatcher>,
) -> Vec<Json> {
    let mut out = Vec::new();
    for binding in source
        .bindings
        .declarative_callers(source.index, query.name.as_str())
    {
        let fits = match (matcher, binding_path(&binding)) {
            (None, _) => true,
            (Some(matcher), Some(path)) => matcher.is_match(path),
            (Some(_), None) => false,
        };
        if fits {
            out.push(binding);
        }
    }
    out
}

/// Отобрал ли `callee_path_glob` хоть одно определение; если нет — какие есть.
fn mark_callee_path(
    extra: &mut Vec<(String, Json)>,
    index: &Index,
    name: &str,
    target: &PathMatcher,
) {
    let mut paths = BTreeSet::new();
    for (_, list) in store::spellings(index, Names::Functions, name) {
        for at in list {
            if index.files[at.file].language == "bsl" {
                paths.insert(path_of(index, at.file));
            }
        }
    }
    if paths.is_empty() {
        return;
    }
    let mut found = false;
    let mut shown = Vec::new();
    for path in &paths {
        found = found || target.is_match(path);
        if shown.len() < DEFINITIONS_SHOWN {
            shown.push(object(vec![("path", Json::text(path))]));
        }
    }
    set(extra, "callee_path_found", Json::Bool(found));
    if found {
        return;
    }
    set(extra, "definitions_total", count(paths.len()));
    set(extra, "definitions", Json::Array(shown));
    let hint = format!(
        "callee_path_glob не отобрал ни одного определения '{name}', поэтому пустой ответ не \
         означает, что вызовов нет. Пути определений — в definitions, они считаются от корня индекса."
    );
    set(extra, "hint", Json::String(hint));
}

/// Дописывает подсказку к уже поставленной.
fn append_hint(extra: &mut Vec<(String, Json)>, hint: &str) {
    let mut text = hint.to_string();
    for (key, value) in extra.iter() {
        if key == "hint" {
            if let Json::String(previous) = value {
                text = format!("{previous} {hint}");
            }
        }
    }
    set(extra, "hint", Json::String(text));
}

/// Записи страницы: вызовы кода и за ними привязки — один список, смещение идёт по нему.
fn callers_page(rows: &mut Vec<Ref>, bindings: &mut Vec<Json>, window: &Window) -> PageInfo {
    let cap = window.limit.unwrap_or(CALLS_LIMIT);
    let in_code = rows.len();
    let total = in_code + bindings.len();
    page::slice(rows, window.offset, cap);
    bindings.drain(..window.offset.saturating_sub(in_code).min(bindings.len()));
    bindings.truncate(cap - rows.len());
    PageInfo::of_total(window.offset, rows.len() + bindings.len(), total)
}

pub fn get_callers(source: &Source, query: &CallQuery) -> Json {
    let index = source.index;
    let query = &query.indexed(index);
    let name = query.name.as_str();
    let language = query.language.as_deref();
    let matcher = match matcher_of(&query.path_glob) {
        Ok(matcher) => matcher,
        Err(message) => return error(message.as_str()),
    };
    let target = match matcher_of(&query.callee_path_glob) {
        Ok(target) => target,
        Err(message) => return error(message.as_str()),
    };
    let mut rows;
    let mut bindings = Vec::new();
    if let Some(target) = &target {
        match confirmed_callers(source, query, target, &matcher) {
            Ok(found) => rows = found,
            Err(message) => return error(message.as_str()),
        }
    } else {
        rows = callers_by_name(source, query, &matcher);
        bindings = callers_by_metadata(source, query, &matcher);
    }
    if query.include_event_xml {
        source.bindings.add_event_xml(index, &mut bindings);
    }
    let cap = query.window.limit.unwrap_or(CALLS_LIMIT);
    let page = callers_page(&mut rows, &mut bindings, &query.window);
    let total = page.total.unwrap_or(0);
    let mut paths = paths_of(index, &rows);
    let mut records = Vec::new();
    for at in &rows {
        records.push(Json::Object(call_record(index, *at)));
    }
    let callbacks = bindings.iter().filter(|found| is_callback(found)).count();
    let hint = if callbacks == 0 {
        hints::HINT_DECLARATIVE_CALLERS.to_string()
    } else if callbacks == bindings.len() {
        hints::HINT_CALLBACK_CALLERS.to_string()
    } else {
        format!(
            "{} {}",
            hints::HINT_DECLARATIVE_CALLERS,
            hints::HINT_CALLBACK_CALLERS
        )
    };
    let bound = !bindings.is_empty();
    for binding in bindings {
        if let Some(path) = binding_path(&binding) {
            paths.push(path.to_string());
        }
        records.push(binding);
    }
    let mut extra = Vec::new();
    if page.has_more {
        let hint = "Показаны первые N вызывателей (горячая функция). Уточните limit= для большего числа или сузьте language=.";
        extra = cut_note(total, cap, hint);
    } else if bound {
        set(&mut extra, "hint", Json::String(hint));
    } else if total == 0 {
        extra = no_callers(source, query, matcher.is_some(), &target);
    }
    if total > 0 && allows_bsl(language) {
        if let Some(hint) = source.bindings.indirect_call_hint(index, name) {
            append_hint(&mut extra, hint.as_str());
        }
    }
    if target.is_none() {
        let bsl = allows_bsl(language) && source.is_bsl();
        if let Some(note) = ambiguous_name(index, name, bsl) {
            set(&mut extra, "ambiguous_name", Json::Object(note));
        }
    }
    page.put(&mut extra);
    mark_missing(&mut extra, index, &paths);
    wrap(Json::Array(records), extra)
}

/// Поля пустого ответа `get_callers`.
fn no_callers(
    source: &Source,
    query: &CallQuery,
    filtered: bool,
    target: &Option<PathMatcher>,
) -> Vec<(String, Json)> {
    let name = query.name.as_str();
    let hint = if target.is_some() {
        "Нет прямых вызовов с подтверждённым адресом. Проверьте имя без модуля, callee_path_glob и path_glob."
    } else {
        empty_hint(filtered)
    };
    let mut out = empty_graph(source, name, query.language.as_deref(), hint);
    if let Some(target) = target {
        mark_callee_path(&mut out, source.index, name, target);
    }
    out
}

/// Единственное определение метода 1С с этим именем (в модуле `module`, если он назван).
fn bsl_definition(index: &Index, short: &str, module: Option<&str>) -> Option<Ref> {
    let owner = match module {
        Some(module) if !module.is_empty() => Some(format!("/{}/", module.to_lowercase())),
        _ => None,
    };
    let mut found = None;
    for (_, list) in store::spellings(index, Names::Functions, short) {
        for at in list {
            let entry = &index.files[at.file];
            if entry.language != "bsl" {
                continue;
            }
            if let Some(owner) = &owner {
                if !entry.path.to_lowercase().contains(owner.as_str()) {
                    continue;
                }
            }
            if found.is_some() {
                return None;
            }
            found = Some(at);
        }
    }
    found
}

/// Единственное определение вызываемой функции; тёзки остаются без адреса.
fn callee_definition(index: &Index, callee: &str, bsl: bool) -> Option<Ref> {
    if callee.starts_with(RESULT_CALL) {
        return None;
    }
    let (module, short) = match callee.rsplit_once('.') {
        Some((module, short)) => (Some(module), short),
        None => (None, callee),
    };
    if bsl {
        return bsl_definition(index, short, module);
    }
    let owner = match module {
        Some(module) if !module.is_empty() => Some(format!("/{module}/")),
        _ => None,
    };
    let mut found = None;
    for at in store::by_name(index, Kind::Function, short) {
        if let Some(owner) = &owner {
            if !path_of(index, at.file).contains(owner.as_str()) {
                continue;
            }
        }
        if found.is_some() {
            return None;
        }
        found = Some(at);
    }
    found
}

/// Дописывает к вызову место определения, если оно известно языку: файл и строку.
fn add_bound_target(
    record: &mut Vec<(String, Json)>,
    index: &Index,
    callee: &str,
    target: &(String, String),
) {
    let (path, name) = target;
    set(record, "callee_path", Json::text(path.as_str()));
    let file = index.find(path.as_str());
    for at in store::by_name(index, Kind::Function, name.as_str()) {
        if Some(at.file) == file {
            if let Some(row) = store::function(index, at) {
                set(record, "callee_line", count(row.line_start));
                break;
            }
        }
    }
    // `ПродолжитьВызов` не называет метод, который вызывает.
    if is_proceed_call(callee) {
        set(record, "override_target", Json::text(name.as_str()));
    }
}

pub fn get_callees(source: &Source, query: &CallQuery) -> Json {
    let index = source.index;
    let query = &query.indexed(index);
    let name = query.name.as_str();
    let language = query.language.as_deref();
    let mut rows = store::calls(index, true, name, language, query.path_glob.as_deref());
    let cap = query.window.limit.unwrap_or(CALLS_LIMIT);
    let page = page::slice(&mut rows, query.window.offset, cap);
    // Адрес ищется один раз на имя — по первому вызову с ним.
    let mut known: HashMap<String, Option<Ref>> = HashMap::new();
    let mut targets = Targets::default();
    let mut records = Vec::new();
    for at in &rows {
        let mut record = call_record(index, *at);
        if let Some(row) = store::call(index, *at) {
            let definition = match known.get(row.callee.as_str()) {
                Some(definition) => *definition,
                None => {
                    let bsl = allows_bsl(language) && ends_with_bsl(path_of(index, at.file));
                    let definition = callee_definition(index, row.callee.as_str(), bsl);
                    known.insert(row.callee.clone(), definition);
                    definition
                }
            };
            let callee = row.callee.as_str();
            // Граф языка точнее поиска по имени.
            if let Some(target) = targets.find(source, at.file, row.caller.as_str(), callee) {
                add_bound_target(&mut record, index, callee, &target);
            } else if let Some(definition) = definition {
                if let Some(target) = store::function(index, definition) {
                    let path = Json::text(path_of(index, definition.file));
                    set(&mut record, "callee_path", path);
                    set(&mut record, "callee_line", count(target.line_start));
                }
            }
        }
        records.push(Json::Object(record));
    }
    let mut extra = Vec::new();
    if page.has_more {
        let hint = "Показаны первые N вызываемых. Уточните limit= для большего числа или сузьте language=.";
        extra = cut_note(page.total.unwrap_or(0), cap, hint);
    } else if rows.is_empty() {
        let filtered = !is_blank(&query.path_glob);
        extra = empty_graph(source, name, language, empty_hint(filtered));
    }
    if let Some(note) = ambiguous_name(index, name, false) {
        set(&mut extra, "ambiguous_name", Json::Object(note));
    }
    page.put(&mut extra);
    wrap(Json::Array(records), extra)
}

/// Дополняет `extra` пометкой о неоднозначном корне дерева.
pub fn note_ambiguous_root(extra: &mut Vec<(String, Json)>, index: &Index, root: &str) {
    if let Some(mut note) = ambiguous_name(index, root, true) {
        set(
            &mut note,
            "note",
            Json::text(hints::CALL_TREE_AMBIGUOUS_ROOT_NOTE),
        );
        set(extra, "ambiguous_name", Json::Object(note));
    }
}
