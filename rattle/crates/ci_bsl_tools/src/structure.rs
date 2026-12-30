//! `query_call_sites`, `get_node_structure` и `get_line_context`: контекст вызовов и
//! скелет кода. Модуль разбирается на месте, поэтому выборка должна быть сужена.

use crate::BslRepo;
use crate::blocks::{self, MODULE_BODY, Structure};
use crate::disk::read_own;
use crate::json::{bool_of, count, object, set, str_of, text, usize_of};
use crate::names::nfc;
use crate::pages;
use crate::qualified_callers::{places_in_any_case, qualified_callers};
use ci_base::index::{Category, Index, Ref};
use ci_base::info::MARK;
use ci_base::rows::{Function, Rows};
use ci_base::segment::Names;
use ci_base::types::ParsedCall;
use ci_bsl_graph::names::lower;
use ci_bsl_graph::receivers::RESULT_CALL_PREFIX;
use ci_bsl_parts::paths::extension;
use ci_json::Json;
use ci_tools::page::{PageInfo, requested_offset, span};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

const MAX_FILES_PER_CALL: usize = 50;
const DEFAULT_LIMIT: usize = 50;
const MAX_LIMIT: usize = 500;
const MAX_DEPTH: usize = 255;

/// Модуль с текстом и разбором.
struct Module {
    structure: Structure,
    lines_total: usize,
    /// `db` — текст из индекса, `disk` — с диска.
    source: &'static str,
}

/// Что лежит по пути из запроса.
enum Found {
    Module(Module),
    /// Файл репозитория, но не модуль 1С: правила 1С дали бы в нём случайные вызовы и блоки.
    /// Внутри — язык или расширение.
    Other(String),
    Missing,
}

/// Почему ответа по файлу нет.
fn other_language(path: &str, kind: &str) -> String {
    format!(
        "Файл «{path}» — не модуль 1С ({kind}). Инструмент разбирает только BSL и OneScript. \
         Для этого файла есть get_file_summary, get_callees и read_file."
    )
}

fn calls_of(content: &str, path: &str) -> Vec<ParsedCall> {
    match ci_lang_c::parse("bsl", content, path) {
        Some(parsed) => parsed.calls,
        None => Vec::new(),
    }
}

/// Путь из запроса так, как он записан в индексе: на macOS папки бывают в разложенной форме
/// Юникода. Если подходят несколько файлов или ни одного, путь остаётся прежним.
fn stored_path<'a>(index: &'a Index, path: &'a str) -> &'a str {
    if path.is_ascii() || index.find(path).is_some() {
        return path;
    }
    let wanted = nfc(path);
    let mut found = None;
    for file in &index.files {
        let have = file.path.as_str();
        if !have.is_ascii() && nfc(have) == wanted {
            if found.is_some() {
                return path;
            }
            found = Some(have);
        }
    }
    found.unwrap_or(path)
}

fn read_module(repo: &BslRepo, path: &str) -> Found {
    let known = repo.index.find(path);
    if let Some(at) = known {
        let info = &repo.index.files[at];
        if info.language != "bsl" {
            return Found::Other(format!("язык {}", info.language));
        }
        if info.category == Category::Code && !info.oversize {
            let file = repo.index.whole(at);
            let content = file.content.as_str();
            let text = content.strip_prefix(MARK).unwrap_or(content);
            // Индекс разбирает текст вместе с меткой порядка байт и маркер сразу за ней не
            // узнаёт: в его вызовах есть удалённые. Здесь метки в тексте уже нет.
            let structure = if text.len() < content.len() && blocks::begins_with_marker(text) {
                blocks::parse(text, &calls_of(text, path))
            } else {
                blocks::parse(text, &file.parsed.calls)
            };
            return Found::Module(Module {
                structure,
                lines_total: text.lines().count(),
                source: "db",
            });
        }
    }
    let content = match read_own(repo, path) {
        Some(content) => content,
        None => return Found::Missing,
    };
    // Файла в индексе нет, его язык виден только по имени.
    let extension = extension(path).unwrap_or("").to_lowercase();
    if known.is_none() && extension != "bsl" && extension != "os" {
        return Found::Other(format!("расширение «{extension}»"));
    }
    let calls = calls_of(content.as_str(), path);
    Found::Module(Module {
        structure: blocks::parse(content.as_str(), &calls),
        lines_total: content.lines().count(),
        source: "disk",
    })
}

fn rows_of(index: &Index, path: &str) -> Arc<Rows> {
    match index.find(path) {
        Some(file) => index.rows(file),
        None => Arc::default(),
    }
}

/// Пути файлов по возрастанию без повторов.
fn first_paths(index: &Index, files: &BTreeSet<usize>, skip: usize) -> (Vec<String>, usize) {
    let page = span(files.len(), skip, MAX_FILES_PER_CALL);
    let mut paths = Vec::new();
    for at in files.iter().skip(page.from).take(page.to - page.from) {
        if let Some(file) = index.files.get(*at) {
            paths.push(file.path.clone());
        }
    }
    (paths, files.len())
}

/// Первые модули с вызовом этого имени и полное их число.
fn files_calling(index: &Index, callee: &str, skip: usize) -> (Vec<String>, usize) {
    let mut files = BTreeSet::new();
    add_modules(
        index,
        &mut files,
        &places_in_any_case(index, Names::Callees, callee),
    );
    if !callee.contains('.') {
        let folded = lower(callee);
        let is_wanted = |name: &str| is_method_on_result(name, folded.as_str());
        for (_, calls) in index.select(Names::Callees, RESULT_CALL_PREFIX, &is_wanted) {
            add_modules(index, &mut files, &calls);
        }
    }
    first_paths(index, &files, skip)
}

/// Файлы 1С из `places`: в выгрузке бывают и скрипты на других языках.
fn add_modules(index: &Index, files: &mut BTreeSet<usize>, places: &[Ref]) {
    for at in places {
        if index.files[at.file].language == "bsl" {
            files.insert(at.file);
        }
    }
}

/// `().Метод` и `().ОбщийМодуль("Имя").Метод` — вызов метода у выражения; `method` — его имя
/// строчными.
fn is_method_on_result(callee: &str, method: &str) -> bool {
    callee.starts_with(RESULT_CALL_PREFIX)
        && match callee.rsplit_once('.') {
            Some((_, last)) => lower(last) == method,
            None => false,
        }
}

/// Первые модули, где объявлена процедура с этим именем в любом регистре, и полное их число.
fn files_defining(index: &Index, name: &str, skip: usize) -> (Vec<String>, usize) {
    let mut files = BTreeSet::new();
    add_modules(
        index,
        &mut files,
        &places_in_any_case(index, Names::Functions, name),
    );
    first_paths(index, &files, skip)
}

fn limit_of(args: &Json) -> usize {
    ci_proved::bound_size(
        usize_of(args, "limit").unwrap_or(DEFAULT_LIMIT),
        1,
        MAX_LIMIT,
    )
}

fn failure(message: String) -> Json {
    object(vec![("error", Json::String(message))])
}

/// Сколько написаний полного имени назвать в подсказке.
const QUALIFIED_SHOWN: usize = 5;

/// Как ещё записан вызов метода `callee`: `ОбщийМодуль.Метод` и число таких вызовов.
/// Имя с точкой уже полное, для него подсказки нет.
fn qualified_calls_hint(repo: &BslRepo, callee: &str) -> Option<String> {
    if callee.contains('.') {
        return None;
    }
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for at in qualified_callers(repo, callee) {
        if let Some(call) = repo.index.calls(at.file).get(at.item) {
            *counts.entry(call.callee.to_string()).or_insert(0) += 1;
        }
    }
    if counts.is_empty() {
        return None;
    }
    let mut total = 0;
    let mut names = Vec::new();
    for (name, calls) in counts {
        total += calls;
        names.push((name, calls));
    }
    // Сортировка устойчивая: при равном числе — по имени.
    names.sort_by(|a, b| b.1.cmp(&a.1));
    let mut list = Vec::new();
    for (name, calls) in names.iter().take(QUALIFIED_SHOWN) {
        list.push(format!("{name} — {calls}"));
    }
    if names.len() > QUALIFIED_SHOWN {
        let rest = names.len() - QUALIFIED_SHOWN;
        list.push(format!("других написаний — {rest}"));
    }
    Some(format!(
        "Здесь только вызовы, записанные как {callee}. Ещё {total} записаны через имя модуля \
         или переменную: {}. Чтобы разобрать и их, передайте полное имя в callee.",
        list.join(", ")
    ))
}

// ── query_call_sites ──────────────────────────────────────────────────────

fn is_wanted(value: bool, wanted: Option<bool>) -> bool {
    match wanted {
        Some(wanted) => value == wanted,
        None => true,
    }
}

pub fn query_call_sites(repo: &BslRepo, args: &Json) -> Json {
    let callee = str_of(args, "callee");
    let caller = str_of(args, "caller");
    let offset = requested_offset(args);
    let files_offset = usize_of(args, "files_offset").unwrap_or(0);
    let (candidates, candidates_total) = match (str_of(args, "path"), caller, callee) {
        (Some(path), _, _) => (vec![stored_path(repo.index, path).to_string()], 1),
        (None, Some(caller), _) => files_defining(repo.index, caller, files_offset),
        (None, None, Some(callee)) => files_calling(repo.index, callee, files_offset),
        (None, None, None) => {
            return object(vec![
                (
                    "error",
                    text("нужно сужение: укажите callee, caller или path"),
                ),
                (
                    "hint",
                    text(
                        "Инструмент не разбирает всю конфигурацию: без сужения он вернул бы \
                         тысячи модулей и считался бы минутами. Например: \
                         query_call_sites(callee=\"РассчитатьСебестоимость\", in_loop=true) — \
                         где эта процедура вызывается в циклах.",
                    ),
                ),
            ]);
        }
    };
    let in_loop = bool_of(args, "in_loop");
    let in_exception = bool_of(args, "in_exception");
    // Глубина в разборе упирается в 255, большее значение значит то же.
    let min_depth = ci_proved::bound_size(usize_of(args, "min_depth").unwrap_or(0), 0, MAX_DEPTH);
    let limit = limit_of(args);

    let mut rows: Vec<Json> = Vec::new();
    let mut from_db = 0;
    let mut from_disk = 0;
    let mut truncated = false;
    let mut to_skip = offset;
    let folded_callee = callee.map(lower);
    let folded_caller = caller.map(lower);
    let mut other = None;
    for path in &candidates {
        let module = match read_module(repo, path.as_str()) {
            Found::Module(module) => module,
            Found::Other(language) => {
                other = Some(other_language(path.as_str(), language.as_str()));
                continue;
            }
            Found::Missing => continue,
        };
        if module.source == "db" {
            from_db += 1;
        } else {
            from_disk += 1;
        }
        for call in &module.structure.calls {
            let same_callee = match folded_callee.as_deref() {
                Some(name) => {
                    lower(call.callee.as_str()) == name
                        || (!name.contains('.') && is_method_on_result(call.callee.as_str(), name))
                }
                None => true,
            };
            let same_caller = match folded_caller.as_deref() {
                Some(name) => lower(call.caller.as_str()) == name,
                None => true,
            };
            if !same_callee
                || !same_caller
                || !is_wanted(call.in_loop, in_loop)
                || !is_wanted(call.in_exception, in_exception)
                || call.depth < min_depth
            {
                continue;
            }
            if to_skip > 0 {
                to_skip -= 1;
                continue;
            }
            if rows.len() >= limit {
                truncated = true;
                break;
            }
            rows.push(object(vec![
                ("path", text(path.as_str())),
                ("caller", text(call.caller.as_str())),
                ("callee", text(call.callee.as_str())),
                ("line", count(call.line)),
                ("in_loop", Json::Bool(call.in_loop)),
                ("in_exception", Json::Bool(call.in_exception)),
                ("depth", count(call.depth)),
            ]));
        }
        if truncated {
            break;
        }
    }

    let shown = rows.len();
    let mut out = object(vec![
        ("count", count(shown)),
        ("calls", Json::Array(rows)),
        ("files_candidates", count(candidates_total)),
        ("files_scanned", count(from_db + from_disk)),
        ("files_limit", count(MAX_FILES_PER_CALL)),
        ("limit", count(limit)),
    ]);
    if truncated {
        set(&mut out, "truncated", Json::Bool(true));
    }
    // Сначала совпадения этих модулей, затем следующие модули-кандидаты.
    let files_seen = files_offset + candidates.len();
    if truncated {
        let next = Some(offset + shown);
        set(
            &mut out,
            "page",
            pages::block(offset, shown, None, next, pages::no_pin()),
        );
    } else if files_seen < candidates_total {
        let mut page = object(vec![
            ("offset", count(offset)),
            ("shown", count(shown)),
            ("has_more", Json::Bool(true)),
            ("pin", object(vec![("files_offset", count(files_seen))])),
        ]);
        // Эти модули пропущены целиком: остаток смещения — по следующим.
        if to_skip > 0 {
            set(&mut page, "next_offset", count(to_skip));
        }
        set(&mut out, "page", page);
    } else if offset > 0 || files_offset > 0 {
        let page = pages::block(offset, shown, None, None, pages::no_pin());
        set(&mut out, "page", page);
    }
    if files_seen < candidates_total {
        set(&mut out, "candidates_truncated", Json::Bool(true));
        let hint = "Кандидатов больше потолка разбора: сузьте запрос (например, добавьте path \
                    или caller) — иначе часть модулей не проверялась.";
        set(&mut out, "hint", text(hint));
    }
    if let Some(hint) = other {
        set(&mut out, "files_candidates", count(0));
        set(&mut out, "hint", Json::String(hint));
    }
    if let Some(callee) = callee {
        if let Some(hint) = qualified_calls_hint(repo, callee) {
            set(&mut out, "qualified_calls_hint", Json::String(hint));
        }
    }
    if from_db > 0 {
        let sources = object(vec![("db", count(from_db)), ("disk", count(from_disk))]);
        set(&mut out, "sources", sources);
    }
    out
}

// ── get_node_structure ────────────────────────────────────────────────────

fn block_json(block: &blocks::Block) -> Json {
    object(vec![
        ("kind", text(block.kind.as_str())),
        ("line_start", count(block.line_start)),
        ("line_end", count(block.line_end)),
        ("depth", count(block.depth)),
    ])
}

/// Переменные владельца с `offset`, не больше `limit`, и полное их число.
fn variables_of(
    structure: &Structure,
    caller: &str,
    offset: usize,
    limit: usize,
) -> (Vec<Json>, usize) {
    let mut out = Vec::new();
    let mut total = 0;
    for variable in &structure.variables {
        if variable.caller != caller {
            continue;
        }
        total += 1;
        if total > offset && out.len() < limit {
            out.push(object(vec![
                ("name", text(variable.name.as_str())),
                ("line", count(variable.line)),
            ]));
        }
    }
    (out, total)
}

/// Процедура файла: её объявленное имя, первая и последняя строки.
struct Declared {
    name: String,
    start: usize,
    end: usize,
}

/// Процедура файла по имени в любом регистре. Точное написание важнее, из одноимённых берётся
/// первая.
fn procedure_range(index: &Index, path: &str, name: &str) -> Option<Declared> {
    let rows = rows_of(index, path);
    let folded = lower(name);
    let mut best: Option<(bool, usize, &Function)> = None;
    for function in &rows.functions {
        let is_other = function.name != name;
        if is_other && lower(function.name.as_str()) != folded {
            continue;
        }
        let is_better = match best {
            Some((other, start, _)) => (is_other, function.line_start) < (other, start),
            None => true,
        };
        if is_better {
            best = Some((is_other, function.line_start, function));
        }
    }
    let (_, _, function) = best?;
    Some(Declared {
        name: function.name.clone(),
        start: function.line_start,
        end: function.line_end,
    })
}

/// Первый из файлов, где процедура нашлась и модуль прочитан.
fn find_in(repo: &BslRepo, files: &[String], name: &str) -> Option<(String, Declared, Module)> {
    for path in files {
        let declared = match procedure_range(repo.index, path.as_str(), name) {
            Some(declared) => declared,
            None => continue,
        };
        if let Found::Module(module) = read_module(repo, path.as_str()) {
            return Some((path.clone(), declared, module));
        }
    }
    None
}

pub fn get_node_structure(repo: &BslRepo, args: &Json) -> Json {
    let name = match str_of(args, "name") {
        Some(name) => name,
        None => return failure("нужно имя процедуры: name".to_string()),
    };
    let max_depth = ci_proved::bound_size(usize_of(args, "max_depth").unwrap_or(3), 1, 32);
    let offset = requested_offset(args);
    let limit = limit_of(args);
    let given = str_of(args, "path");
    let mut files = match given {
        Some(path) => vec![path.to_string()],
        None => {
            let mut exact = BTreeSet::new();
            let places = repo.index.places(Names::Functions, name);
            add_modules(repo.index, &mut exact, &places);
            first_paths(repo.index, &exact, 0).0
        }
    };
    let mut found = find_in(repo, &files, name);
    // Имя, записанное как в запросе, важнее отличающегося регистром.
    if found.is_none() && given.is_none() {
        files = files_defining(repo.index, name, 0).0;
        found = find_in(repo, &files, name);
    }
    let (path, procedure, module) = match found {
        Some(found) => found,
        None => {
            let mut out = failure(format!("процедура «{name}» не найдена в индексе"));
            set(&mut out, "files_checked", count(files.len()));
            if let Some(path) = given {
                if let Found::Other(language) = read_module(repo, path) {
                    let hint = other_language(path, language.as_str());
                    set(&mut out, "hint", Json::String(hint));
                }
            }
            return out;
        }
    };
    let (start, end) = (procedure.start, procedure.end);
    let name = procedure.name.as_str();

    let mut shown = Vec::new();
    let mut blocks_total = 0;
    let mut depth_truncated = false;
    for block in &module.structure.blocks {
        if block.line_start < start || block.line_end > end {
            continue;
        }
        if block.depth >= max_depth {
            depth_truncated = true;
            continue;
        }
        blocks_total += 1;
        if blocks_total <= offset || shown.len() >= limit {
            continue;
        }
        shown.push(block_json(block));
    }
    let (variables, variables_count) = variables_of(&module.structure, name, offset, limit);
    let (module_variables, module_total) =
        variables_of(&module.structure, MODULE_BODY, offset, limit);
    let mut calls_count = 0;
    for call in &module.structure.calls {
        if call.line >= start && call.line <= end {
            calls_count += 1;
        }
    }
    let mut out = object(vec![
        ("procedure", text(name)),
        ("path", text(path.as_str())),
        ("line_start", count(start)),
        ("line_end", count(end)),
        ("lines", count(end.saturating_sub(start) + 1)),
        ("source", text(module.source)),
        ("max_depth", count(max_depth)),
        ("blocks_count", count(blocks_total)),
        ("blocks", Json::Array(shown)),
        ("variables", Json::Array(variables)),
        ("variables_count", count(variables_count)),
        ("module_variables", Json::Array(module_variables)),
        ("calls_count", count(calls_count)),
    ]);
    // Показано меньше, чем есть: числа рядом — полные.
    let largest = blocks_total.max(variables_count).max(module_total);
    let part = span(largest, offset, limit);
    let page = PageInfo::of_total(offset, part.to - part.from, largest);
    pages::put(&page, &mut out);
    if page.has_more {
        set(&mut out, "truncated", Json::Bool(true));
        set(&mut out, "limit", count(limit));
        set(&mut out, "module_variables_count", count(module_total));
    }
    if depth_truncated {
        set(&mut out, "depth_truncated", Json::Bool(true));
        let hint = "Блоки глубже max_depth не показаны: поднимите max_depth, если нужен \
                    весь скелет целиком.";
        set(&mut out, "hint", text(hint));
    }
    out
}

// ── get_line_context ──────────────────────────────────────────────────────

/// Процедура на строке; если их несколько — та, что начинается раньше.
fn procedure_at(index: &Index, path: &str, line: usize) -> Json {
    let rows = rows_of(index, path);
    let mut found = None;
    for function in &rows.functions {
        if line < function.line_start || line > function.line_end {
            continue;
        }
        let earlier = match found {
            Some((start, _)) => function.line_start < start,
            None => true,
        };
        if earlier {
            found = Some((function.line_start, function));
        }
    }
    match found {
        Some((_, function)) => object(vec![
            ("name", text(function.name.as_str())),
            ("line_start", count(function.line_start)),
            ("line_end", count(function.line_end)),
        ]),
        None => Json::Null,
    }
}

pub fn get_line_context(repo: &BslRepo, args: &Json) -> Json {
    let path = match str_of(args, "path") {
        Some(path) => stored_path(repo.index, path),
        None => return failure("нужен путь модуля: path".to_string()),
    };
    let line = match usize_of(args, "line") {
        Some(line) => line,
        None => return failure("нужен номер строки: line (от 1)".to_string()),
    };
    let module = match read_module(repo, path) {
        Found::Module(module) => module,
        Found::Other(language) => return failure(other_language(path, language.as_str())),
        Found::Missing => {
            return failure(format!("модуль «{path}» не найден ни в базе, ни на диске"));
        }
    };
    let (in_loop, in_exception, depth) = module.structure.context_at(line);
    let mut around = Vec::new();
    for block in &module.structure.blocks {
        if block.line_start <= line && line <= block.line_end {
            around.push(block_json(block));
        }
    }
    let lines_total = module.lines_total;
    let line_found = line >= 1 && line <= lines_total;
    let mut out = object(vec![
        ("path", text(path)),
        ("line", count(line)),
        ("line_found", Json::Bool(line_found)),
        ("lines_total", count(lines_total)),
        ("source", text(module.source)),
        ("procedure", procedure_at(repo.index, path, line)),
        ("in_loop", Json::Bool(in_loop)),
        ("in_exception", Json::Bool(in_exception)),
        ("depth", count(depth)),
        ("blocks", Json::Array(around)),
    ]);
    if !line_found {
        let hint = format!(
            "Строки {line} в модуле нет: строки нумеруются от 1, всего их {lines_total}. \
             Проверьте номер строки и путь модуля."
        );
        set(&mut out, "hint", Json::String(hint));
    }
    out
}
