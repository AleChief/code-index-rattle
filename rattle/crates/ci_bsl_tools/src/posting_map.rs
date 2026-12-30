//! `posting_map` — механизм проведения документа: объявленные регистры, код,
//! достижимый из обработчика проведения, найденные записи движений и упоминания
//! регистров.
//!
//! Записи и упоминания не смешиваются: упоминание бывает и чтением остатков.

use crate::BslRepo;
use crate::cap::{
    next_call_hint, page_by_bytes, resolve_request_budget, wrap_error, wrap_structural,
    wrap_with_meta,
};
use crate::common::{flag, object_value};
use crate::externals::canonical_object_name;
use crate::json::{array_of, count, get_mut, object, printed_len, set, text, text_or_null};
use crate::json::{bool_of, texts, usize_of};
use crate::names::{by_bytes, meta_type_to_folder, normalize_object_ref, sql_like, starts_like};
use crate::pages;
use crate::record_sets::{self, Action, Scanner};
use ci_base::index::{Index, Ref};
use ci_base::rows::Rows;
use ci_base::segment::{FUNCTION_BODY, Names, Texts};
use ci_bsl_store::Tables;
use ci_json::Json;
use ci_tools::Limits;
use ci_tools::page::span;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

const TOOL: &str = "posting_map";
const CAP_DECLARED: usize = 500;
/// Предел файлов и процедур в блоке `path`.
const CAP_PATH: usize = 200;
const CAP_MENTIONS: usize = 200;
const CAP_WRITES: usize = 200;
/// Сколько вызовов по коллекции движений просматривать.
const CAP_CALL_ROWS: usize = 20_000;
const DEFAULT_DEPTH: i64 = 3;
const MAX_DEPTH: i64 = 6;

const POSTING_HANDLERS: [&str; 2] = ["ОбработкаПроведения", "Posting"];
const POSTING_HANDLER: &str = "ОбработкаПроведения / Posting";

/// Запись движения. Без регистра — действие по всей коллекции: `Движения.Записать`
/// либо `Движения.Добавить`, где имя регистра лежит в аргументе.
#[derive(Debug, Clone)]
struct WriteRow {
    register: Option<String>,
    member: String,
    procedure: String,
    file: String,
    line: usize,
    hits: usize,
    /// Обход графа дошёл до самой процедуры, а не только до её файла.
    reached: bool,
}

struct Writes {
    rows: Vec<WriteRow>,
    scan_limited: bool,
    /// Регистры без найденных записей, чей набор код передаёт дальше, и место этого.
    unclear: Vec<(String, String)>,
}

/// Достижимое из обработчика проведения.
#[derive(Default)]
struct Reach {
    files: Vec<String>,
    procedures: Vec<String>,
    /// Файл и имя процедуры в нижнем регистре.
    keys: HashSet<(String, String)>,
}

/// Регистры объявленного состава движений и признак «есть ещё».
fn declared_registers(data: &Tables, name: &str) -> (Vec<String>, bool) {
    let mut out: Vec<String> = Vec::new();
    for link in data.data_links() {
        if link.link_kind == "recorder" && link.from_object == name {
            out.push(link.to_object.clone());
        }
    }
    out.sort_by(|a, b| by_bytes(a.as_str(), b.as_str()));
    out.dedup();
    let truncated = out.len() > CAP_DECLARED;
    out.truncate(CAP_DECLARED);
    (out, truncated)
}

/// Модули объекта и менеджера: основная конфигурация раньше расширений, модуль
/// объекта раньше модуля менеджера.
fn object_modules(data: &Tables, name: &str) -> Vec<(String, String)> {
    let owner = match name.split_once('.') {
        Some((kind, name)) => match meta_type_to_folder(kind) {
            Some(folder) => format!("{folder}.{name}"),
            None => return Vec::new(),
        },
        None => return Vec::new(),
    };
    let mut found: Vec<(bool, bool, &String, &String)> = Vec::new();
    for module in data.modules() {
        let is_manager = module.module_type == "ManagerModule";
        if module.object_name != owner || !(is_manager || module.module_type == "ObjectModule") {
            continue;
        }
        let is_extension = match &module.extension_name {
            Some(extension) => !extension.is_empty(),
            None => false,
        };
        if let Some(path) = &module.code_path {
            found.push((is_extension, is_manager, path, &module.module_type));
        }
    }
    found.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(a.1.cmp(&b.1))
            .then(by_bytes(a.2.as_str(), b.2.as_str()))
    });
    let mut out = Vec::new();
    for (_, _, path, module_type) in found {
        out.push((module_type.clone(), path.clone()));
    }
    out
}

/// Первая по строке объявления процедура модуля, чьё имя принял `accept`.
fn find_procedure(repo: &BslRepo, path: &str, accept: &dyn Fn(&str) -> bool) -> Option<String> {
    let rows = repo.index.rows(repo.index.find(path)?);
    let mut best: Option<(usize, &String)> = None;
    for function in &rows.functions {
        let is_earlier = match best {
            Some((line, _)) => function.line_start < line,
            None => true,
        };
        if is_earlier && accept(function.name.as_str()) {
            best = Some((function.line_start, &function.name));
        }
    }
    match best {
        Some((_, name)) => Some(name.clone()),
        None => None,
    }
}

/// Точка входа `<путь>::<Имя>`. Процедуру с похожим именем ею не считаем: карта от
/// неё выглядела бы точной, будучи неверной, — такая попадает только в замечания.
fn entry_point(repo: &BslRepo, name: &str, warnings: &mut Vec<String>) -> Option<String> {
    let modules = object_modules(repo.data, name);
    if modules.is_empty() {
        warnings.push(format!(
            "в metadata_modules нет модулей объекта '{name}' — выгрузка неполная либо объект не проиндексирован"
        ));
        return None;
    }
    for (_, path) in &modules {
        for handler in POSTING_HANDLERS {
            let is_handler = |name: &str| name.to_lowercase() == handler.to_lowercase();
            if let Some(procedure) = find_procedure(repo, path.as_str(), &is_handler) {
                return Some(format!("{path}::{procedure}"));
            }
        }
    }
    let is_near =
        |name: &str| name.to_lowercase().contains("проведен") || sql_like("%Posting%", name, None);
    for (module_type, path) in &modules {
        let found = find_procedure(repo, path.as_str(), &is_near);
        if let Some(procedure) = found {
            warnings.push(format!(
                "обработчик '{POSTING_HANDLER}' не найден; ближайшая по имени процедура — '{procedure}' модуля {module_type} ({path})"
            ));
            break;
        }
    }
    None
}

/// Обход графа вызовов в ширину на `depth` шагов.
fn reachable(data: &Tables, entry: &str, depth: i64) -> Reach {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut order: Vec<&str> = vec![entry];
    seen.insert(entry);
    let mut level: HashSet<&str> = HashSet::new();
    level.insert(entry);
    let mut step = 0;
    while step < depth && !level.is_empty() {
        let mut next: HashSet<&str> = HashSet::new();
        for edge in data.call_graph() {
            if !level.contains(edge.caller_proc_key.as_str()) {
                continue;
            }
            if let Some(callee) = &edge.callee_proc_key {
                if seen.insert(callee.as_str()) {
                    next.insert(callee.as_str());
                    order.push(callee.as_str());
                }
            }
        }
        level = next;
        step += 1;
    }
    let mut out = Reach::default();
    for key in order {
        let (path, name) = match key.split_once("::") {
            Some(parts) => parts,
            None => (key, ""),
        };
        out.keys.insert((path.to_string(), name.to_lowercase()));
        if !path.is_empty() {
            out.files.push(path.to_string());
        }
        if !name.is_empty() {
            out.procedures.push(name.to_string());
        }
    }
    out.files.sort_by(|a, b| by_bytes(a.as_str(), b.as_str()));
    out.files.dedup();
    out.procedures
        .sort_by(|a, b| by_bytes(a.as_str(), b.as_str()));
    out.procedures.dedup();
    out
}

/// Файл не из форм и не переопределяемый модуль: область поиска без точки входа.
fn is_plain_path(path: &str, patterns: &[&str]) -> bool {
    for pattern in patterns {
        if sql_like(pattern, path, None) {
            return false;
        }
    }
    true
}

/// `Движения.<Регистр>.<Член>` или `Движения.<Член>`: регистр и член, если это запись.
/// Чтение и настройка набора (`Движения.X.ДополнительныеСвойства.Вставить`) — `None`.
fn movement_call(callee: &str) -> Option<(Option<&str>, &str)> {
    let mut parts = callee.split('.');
    if !record_sets::is_movements(parts.next()?) {
        return None;
    }
    let second = parts.next()?;
    let third = parts.next();
    let member = third.unwrap_or(second);
    let lower = member.to_lowercase();
    // У коллекции загрузки нет.
    let is_load = third.is_some() && record_sets::is_load_member(lower.as_str());
    if !is_load && !record_sets::is_write_member(lower.as_str()) {
        return None;
    }
    if third.is_none() {
        return Some((None, member));
    }
    if parts.next().is_some() {
        return None;
    }
    Some((Some(second), member))
}

/// Найденная запись до сложения одинаковых.
struct Pending {
    file: usize,
    register: Option<String>,
    member: String,
    line: usize,
    caller: String,
    /// Флаг `Записывать = Истина`, а не вызов.
    is_flag: bool,
}

/// Записи по вызовам `Движения.*`; признак — просмотрены не все вызовы.
fn written_by_calls(
    index: &Index,
    files: &[usize],
    declared: &HashMap<String, String>,
) -> (Vec<Pending>, bool) {
    let is_movement = |callee: &str| {
        callee.to_lowercase().starts_with("движения.") || starts_like(callee, "RegisterRecords.")
    };
    let mut found = Vec::new();
    for start in ["движения.", "registerrecords."] {
        for (_, places) in index.select(Names::Callees, start, &is_movement) {
            for at in places {
                if files.binary_search(&at.file).is_ok() {
                    found.push(at);
                }
            }
        }
    }
    found.sort();
    let is_limited = found.len() > CAP_CALL_ROWS;
    found.truncate(CAP_CALL_ROWS);
    let mut out = Vec::new();
    for at in found {
        let calls = index.calls(at.file);
        let call = match calls.get(at.item) {
            Some(call) => call,
            None => continue,
        };
        let (register, member) = match movement_call(call.callee) {
            Some(parts) => parts,
            None => continue,
        };
        let register = match register {
            Some(name) => match declared.get(name.to_lowercase().as_str()) {
                Some(full) => Some(full.clone()),
                // Регистра нет в составе движений этого документа.
                None => continue,
            },
            None => None,
        };
        out.push(Pending {
            file: at.file,
            register,
            member: member.to_string(),
            line: call.line,
            caller: call.caller.to_string(),
            is_flag: false,
        });
    }
    (out, is_limited)
}

/// Функции файлов `files`, в телах которых есть слово «Движения» или `RegisterRecords`.
fn naming_movements(index: &Index, files: &[usize]) -> BTreeSet<Ref> {
    let mut out = BTreeSet::new();
    for word in ["движения", "registerrecords"] {
        for found in index.matches(Texts::Functions, &[word.to_string()], false) {
            if found.counts[FUNCTION_BODY] > 0 && files.binary_search(&found.at.file).is_ok() {
                out.insert(found.at);
            }
        }
    }
    out
}

/// Флаги записи и наборы в переменных. Второй ответ — регистр и место, где его набор
/// передан дальше.
fn written_by_text(
    index: &Index,
    files: &[usize],
    declared: &HashMap<String, String>,
) -> (Vec<Pending>, BTreeMap<String, String>) {
    let mut flags = Vec::new();
    let mut sets = Vec::new();
    let mut passed_on: BTreeMap<String, String> = BTreeMap::new();
    let mut scanner = match Scanner::new() {
        Some(scanner) => scanner,
        None => return (flags, passed_on),
    };
    for at in naming_movements(index, files) {
        let function = match index.function(at) {
            Some(function) => function,
            None => continue,
        };
        let body = index.body(at.file, &function.body);
        for found in scanner.flags(body.as_str()) {
            let register = match declared.get(found.register.to_lowercase().as_str()) {
                Some(full) => full.clone(),
                None => continue,
            };
            if let Action::Flag(member) = found.action {
                flags.push(Pending {
                    file: at.file,
                    register: Some(register),
                    member,
                    line: function.line_start.saturating_add(found.line),
                    caller: function.name.clone(),
                    is_flag: true,
                });
            }
        }
        for found in scanner.record_sets(body.as_str(), declared) {
            let line = function.line_start.saturating_add(found.line);
            let (member, is_flag) = match found.action {
                Action::Call(member) => (member, false),
                Action::Flag(member) => (member, true),
                Action::PassedOn => {
                    let path = index.files[at.file].path.as_str();
                    let place = format!("{} ({path}:{line})", function.name);
                    passed_on.entry(found.register).or_insert(place);
                    continue;
                }
            };
            sets.push(Pending {
                file: at.file,
                register: Some(found.register),
                member,
                line,
                caller: function.name.clone(),
                is_flag,
            });
        }
    }
    flags.append(&mut sets);
    (flags, passed_on)
}

/// Имя процедуры, внутри которой лежит строка: самая поздняя по началу.
fn procedure_at(rows: &Rows, line: usize) -> Option<&String> {
    let mut best: Option<(usize, &String)> = None;
    for function in &rows.functions {
        if function.line_start > line || line > function.line_end {
            continue;
        }
        let is_later = match best {
            Some((start, _)) => function.line_start >= start,
            None => true,
        };
        if is_later {
            best = Some((function.line_start, &function.name));
        }
    }
    match best {
        Some((_, name)) => Some(name),
        None => None,
    }
}

type WriteKey = (String, String, String, String);

/// Сложить записи по регистру, члену, процедуре и файлу. Флаг рядом с прямой записью
/// того же регистра в той же процедуре нового места не называет и строки не даёт.
fn aggregate(repo: &BslRepo, pending: Vec<Pending>) -> Vec<WriteRow> {
    let mut with_registers: HashSet<usize> = HashSet::new();
    for write in &pending {
        if write.register.is_some() {
            with_registers.insert(write.file);
        }
    }
    let mut resolved: Vec<(WriteKey, usize, bool)> = Vec::new();
    let mut direct: HashSet<(String, String, String)> = HashSet::new();
    for write in pending {
        // Действие по всей коллекции оставляем только рядом с записями регистров
        // этого документа: иначе попали бы чужие документы.
        if write.register.is_none() && !with_registers.contains(&write.file) {
            continue;
        }
        let file = match repo.index.files.get(write.file) {
            Some(file) => file,
            None => continue,
        };
        let procedure = match procedure_at(&repo.index.rows(write.file), write.line) {
            Some(name) => name.clone(),
            None => write.caller,
        };
        let has_register = write.register.is_some();
        let register = write.register.unwrap_or_default();
        if has_register && !write.is_flag {
            direct.insert((register.clone(), procedure.clone(), file.path.clone()));
        }
        let key = (register, write.member, procedure, file.path.clone());
        resolved.push((key, write.line, write.is_flag));
    }
    let mut totals: BTreeMap<WriteKey, (usize, usize)> = BTreeMap::new();
    for (key, line, is_flag) in resolved {
        let place = (key.0.clone(), key.2.clone(), key.3.clone());
        if is_flag && direct.contains(&place) {
            continue;
        }
        let entry = totals.entry(key).or_insert((0, line));
        entry.0 += 1;
        entry.1 = entry.1.min(line);
    }
    let mut rows = Vec::new();
    for ((register, member, procedure, file), (hits, line)) in totals {
        let register = if register.is_empty() {
            None
        } else {
            Some(register)
        };
        rows.push(WriteRow {
            register,
            member,
            procedure,
            file,
            line,
            hits,
            reached: true,
        });
    }
    rows.sort_by(|a, b| {
        b.hits
            .cmp(&a.hits)
            .then_with(|| a.register.cmp(&b.register))
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.line.cmp(&b.line))
    });
    rows
}

/// Записи движений по объявленным регистрам. `reach` — достижимые файлы; `None` — все,
/// кроме форм и переопределяемых модулей.
fn collect_writes(repo: &BslRepo, declared: &[String], reach: Option<&Reach>) -> Writes {
    let mut by_name: HashMap<String, String> = HashMap::new();
    for full in declared {
        if let Some((_, name)) = full.split_once('.') {
            by_name.insert(name.to_lowercase(), full.clone());
        }
    }
    let mut out = Writes {
        rows: Vec::new(),
        scan_limited: false,
        unclear: Vec::new(),
    };
    if by_name.is_empty() {
        return out;
    }
    // По возрастанию: пути области упорядочены так же, как файлы индекса.
    let mut files: Vec<usize> = Vec::new();
    match reach {
        Some(reach) => {
            for path in &reach.files {
                if let Some(at) = repo.index.find(path) {
                    files.push(at);
                }
            }
        }
        None => {
            let skipped = [
                "%/Forms/%",
                "%/Form/%",
                "%Переопределяемый%",
                "%Overridable%",
            ];
            let mut at = 0;
            for file in &repo.index.files {
                if is_plain_path(file.path.as_str(), &skipped) {
                    files.push(at);
                }
                at += 1;
            }
        }
    }
    let (mut pending, scan_limited) = written_by_calls(repo.index, &files, &by_name);
    let (mut from_text, passed_on) = written_by_text(repo.index, &files, &by_name);
    pending.append(&mut from_text);
    out.scan_limited = scan_limited;
    out.rows = aggregate(repo, pending);
    for (register, place) in passed_on {
        let mut is_written = false;
        for row in &out.rows {
            is_written = is_written || row.register.as_ref() == Some(&register);
        }
        if !is_written {
            out.unclear.push((register, place));
        }
    }
    out
}

/// Отметить записи из процедур, до которых обход не дошёл. Строки остаются в ответе:
/// ребро могло не разрешиться или оказаться глубже `depth`.
fn mark_unreached(rows: &mut [WriteRow], reach: &Reach) {
    for row in rows {
        let key = (row.file.clone(), row.procedure.to_lowercase());
        row.reached = reach.keys.contains(&key);
    }
}

fn write_json(row: &WriteRow) -> Json {
    let member = row.member.to_lowercase();
    let is_whole_set = row.register.is_none() && (member == "записать" || member == "write");
    let level = if row.register.is_some() {
        "register"
    } else {
        "collection"
    };
    let mut out = object(vec![
        ("register", text_or_null(&row.register)),
        ("level", text(level)),
        ("whole_set", Json::Bool(is_whole_set)),
        ("member", text(row.member.as_str())),
        ("procedure", text(row.procedure.as_str())),
        ("file", text(row.file.as_str())),
        ("line", count(row.line)),
        ("hits", count(row.hits)),
    ]);
    if !row.reached {
        set(&mut out, "reached", Json::Bool(false));
    }
    out
}

/// Счётчики и продолжение по строкам, которые остались в ответе.
fn set_write_cursor(writes: &mut Json, offset: usize, total: usize) {
    let rows = array_of(writes, "rows");
    let shown = rows.len();
    let mut whole_sets = 0;
    for row in rows {
        if bool_of(row, "whole_set") == Some(true) {
            whole_sets += 1;
        }
    }
    let window = span(total, offset, shown);
    let next = window.to;
    let has_more = window.has_more;
    set(writes, "count", count(shown));
    set(writes, "whole_set_count", count(whole_sets));
    set(writes, "truncated", Json::Bool(has_more));
    set(writes, "has_more", Json::Bool(has_more));
    set(
        writes,
        "next_offset",
        if has_more { count(next) } else { Json::Null },
    );
}

fn writes_json(rows: Vec<Json>, offset: usize, total: usize, complete: bool) -> Json {
    let mut out = object(vec![
        ("rows", Json::Array(rows)),
        ("offset", count(offset)),
        ("total", count(total)),
        ("complete", Json::Bool(complete)),
    ]);
    set_write_cursor(&mut out, offset, total);
    out
}

/// Упоминания регистров: регистр, процедура, файл → число и первая строка.
struct Mentions {
    rows: Vec<Json>,
    truncated: bool,
    registers: HashSet<String>,
}

fn build_mentions(
    repo: &BslRepo,
    name: &str,
    reach: Option<&Reach>,
    include_manager_module: bool,
    limit: usize,
) -> Mentions {
    // Регистр по ключу: в коде он бывает записан не тем регистром букв, что в конфигурации.
    let mut registers: HashMap<&str, Vec<&str>> = HashMap::new();
    for link in repo.data.data_links() {
        if link.link_kind == "recorder" && link.from_object == name {
            let declared = registers
                .entry(link.to_object_key.as_str())
                .or_insert_with(Vec::new);
            declared.push(link.to_object.as_str());
        }
    }
    let mut skipped = Vec::new();
    let mut wanted: Option<HashSet<&str>> = None;
    match reach {
        Some(reach) => {
            let mut files = HashSet::new();
            for path in &reach.files {
                files.insert(path.as_str());
            }
            wanted = Some(files);
        }
        None => skipped.extend(["%/Forms/%", "%Переопределяемый%", "%Overridable%"]),
    }
    if !include_manager_module {
        skipped.push("%/Ext/ManagerModule.bsl");
    }
    let mut groups: BTreeMap<(&str, String, &str), (usize, usize)> = BTreeMap::new();
    for usage in repo.data.code_usages() {
        let declared = match registers.get(usage.object_ref_key.as_str()) {
            Some(declared) => declared,
            None => continue,
        };
        let path = usage.file_path.as_str();
        let is_wanted = match &wanted {
            Some(files) => files.contains(path),
            None => true,
        };
        if !is_wanted || !is_plain_path(path, &skipped) {
            continue;
        }
        let file = match repo.index.find(path) {
            Some(file) => file,
            None => continue,
        };
        for function in &repo.index.rows(file).functions {
            if function.line_start <= usage.line && usage.line <= function.line_end {
                for register in declared {
                    let key = (*register, function.name.clone(), path);
                    let entry = groups.entry(key).or_insert((0, usage.line));
                    entry.0 += 1;
                    entry.1 = entry.1.min(usage.line);
                }
            }
        }
    }
    let mut touched = HashSet::new();
    let mut found: Vec<(&str, String, &str, usize, usize)> = Vec::new();
    for ((register, procedure, path), (hits, line)) in groups {
        touched.insert(register.to_string());
        found.push((register, procedure, path, hits, line));
    }
    // Порядок внутри одинакового числа — по ключу группы — уже есть.
    found.sort_by(|a, b| b.3.cmp(&a.3));
    let truncated = found.len() > limit;
    let mut rows = Vec::new();
    for (register, procedure, path, hits, line) in found.into_iter().take(limit) {
        rows.push(object(vec![
            ("register", text(register)),
            ("procedure", Json::String(procedure)),
            ("file", text(path)),
            ("hits", count(hits)),
            ("first_line", count(line)),
        ]));
    }
    Mentions {
        rows,
        truncated,
        registers: touched,
    }
}

/// Блок `page` записей: их продолжение берётся со своего смещения. `None` — показаны все.
fn writes_page(writes: &Json, offset: usize, total: usize) -> Option<Json> {
    let next = usize_of(writes, "next_offset")?;
    Some(object(vec![
        ("offset", count(offset)),
        ("shown", count(usize_of(writes, "count").unwrap_or(0))),
        ("total", count(total)),
        ("has_more", Json::Bool(true)),
        ("pin", object(vec![("writes_offset", count(next))])),
    ]))
}

fn scope_of(is_heuristic: bool) -> &'static str {
    if is_heuristic {
        "heuristic"
    } else {
        "call_graph"
    }
}

fn names_json(names: &[String]) -> Vec<Json> {
    let mut out = Vec::with_capacity(names.len());
    for name in names {
        out.push(object(vec![("value", text(name.as_str()))]));
    }
    out
}

/// Строки раздела — в плоский список, у каждой имя раздела.
fn add_section(items: &mut Vec<Json>, section: &str, rows: Vec<Json>) {
    for mut row in rows {
        set(&mut row, "section", text(section));
        items.push(row);
    }
}

/// Страница одних записей.
fn write_page(
    repo: &BslRepo,
    name: &str,
    depth: i64,
    writes: &Writes,
    offset: usize,
    complete: bool,
    requested: Option<usize>,
    limits: &Limits,
) -> Json {
    let total = writes.rows.len();
    let part = span(total, offset, CAP_WRITES);
    let offset = part.from;
    let budget = resolve_request_budget(requested, limits);
    let mut window = Vec::new();
    for row in &writes.rows[part.from..part.to] {
        window.push(write_json(row));
    }
    let page = page_by_bytes(window, 0, budget.applied);
    let payload = writes_json(page.items, offset, total, complete);
    let next = usize_of(&payload, "next_offset");
    let mut result = object(vec![
        ("object", text(name)),
        ("depth", Json::Int(depth)),
        ("writes", payload),
        ("response_budget_applied", count(budget.applied)),
    ]);
    let shown_page = match result.get("writes") {
        Some(writes) => writes_page(writes, offset, total),
        None => None,
    };
    if let Some(page) = shown_page {
        set(&mut result, "page", page);
    }
    if let Some(next) = next {
        let mut args = vec![
            ("repo", text(repo.alias)),
            ("object", text(name)),
            ("depth", Json::Int(depth)),
            ("writes_offset", count(next)),
        ];
        if let Some(requested) = budget.requested {
            args.push(("max_response_bytes", count(requested)));
        }
        set(
            &mut result,
            "hint",
            Json::String(next_call_hint(TOOL, &args)),
        );
    }
    let response = wrap_structural(result, Vec::new(), false);
    if budget.applied != 0 && printed_len(&response) > budget.applied {
        return wrap_error(object(vec![
            ("error", text("страница writes превышает бюджет ответа")),
            (
                "hint",
                text("Увеличьте max_response_bytes и повторите запрос с тем же writes_offset."),
            ),
        ]));
    }
    response
}

fn path_json(reach: &Reach) -> Json {
    let files = &reach.files[..reach.files.len().min(CAP_PATH)];
    let procedures = &reach.procedures[..reach.procedures.len().min(CAP_PATH)];
    object(vec![
        ("files", texts(files)),
        ("files_count", count(reach.files.len())),
        ("files_truncated", Json::Bool(reach.files.len() > CAP_PATH)),
        ("procedures", texts(procedures)),
        ("procedures_count", count(reach.procedures.len())),
        (
            "procedures_truncated",
            Json::Bool(reach.procedures.len() > CAP_PATH),
        ),
    ])
}

/// Объявленные регистры без записей, упоминаний и переданных дальше наборов. Это
/// содержательный ответ: такие движения формирует общий механизм по имени регистра.
fn without_code(declared: &[String], writes: &Writes, mentions: &Mentions) -> Vec<String> {
    let mut touched: HashSet<&str> = HashSet::new();
    for row in &writes.rows {
        if let Some(register) = &row.register {
            touched.insert(register.as_str());
        }
    }
    for (register, _) in &writes.unclear {
        touched.insert(register.as_str());
    }
    let mut out = Vec::new();
    for register in declared {
        if !touched.contains(register.as_str()) && !mentions.registers.contains(register) {
            out.push(register.clone());
        }
    }
    out
}

pub fn run(repo: &BslRepo, args: &Json, limits: &Limits) -> Json {
    let asked = match object_value(args, "object") {
        Some(asked) => normalize_object_ref(asked),
        None => {
            let message = "missing required parameter 'object' (string) — ожидается документ, например 'Document.РеализацияТоваровУслуг'";
            return wrap_error(object(vec![("error", text(message))]));
        }
    };
    let number = |key: &str| match args.get(key) {
        Some(value) => value.as_i64(),
        None => None,
    };
    let depth = ci_proved::bound(number("depth").unwrap_or(DEFAULT_DEPTH), 1, MAX_DEPTH);
    let limit = match number("limit") {
        Some(limit) if limit > 0 => usize::try_from(limit).unwrap_or(CAP_MENTIONS),
        _ => CAP_MENTIONS,
    };
    let list = pages::list_offset(args);
    // Список отдаёт упоминания целиком: размер ответа держит страница.
    let limit = match list {
        Some(_) => usize::MAX,
        None => ci_proved::bound_size(limit, 0, CAP_MENTIONS),
    };
    let include_manager_module = flag(args, "include_manager_module", false);
    let name = canonical_object_name(repo.data, asked.as_str());

    let mut warnings: Vec<String> = Vec::new();
    let (declared, declared_truncated) = declared_registers(repo.data, name.as_str());
    if declared.is_empty() {
        warnings.push(format!(
            "у объекта '{name}' нет декларативных движений (recorder-рёбер): либо это не документ, либо состав движений не заполнен в метаданных"
        ));
    }
    let entry = entry_point(repo, name.as_str(), &mut warnings);
    let reach = match &entry {
        Some(entry) => Some(reachable(repo.data, entry.as_str(), depth)),
        None => {
            warnings.push(format!(
                "обработчик проведения ('{POSTING_HANDLER}') не найден ни в модуле объекта, ни в модуле менеджера: код проведения лежит в общем модуле, в модуле расширения или отсутствует в выгрузке; карта построена без ограничения по графу вызовов (исключены формы и переопределяемые модули), а слой записей показывает все записи по объявленным регистрам"
            ));
            None
        }
    };
    let mut writes = collect_writes(repo, &declared, reach.as_ref());
    if writes.scan_limited {
        warnings.push(format!(
            "поиск записей ограничен {CAP_CALL_ROWS} вызовами; набор writes может быть неполон"
        ));
    }
    if let Some(reach) = &reach {
        mark_unreached(&mut writes.rows, reach);
    }
    let code_complete = !declared_truncated && !writes.scan_limited;
    for (register, place) in &writes.unclear {
        warnings.push(format!(
            "{register}: набор движений используется в {place}, но запись в него не распознана — проверьте это место"
        ));
    }
    let writes_complete = code_complete && writes.unclear.is_empty();
    if let Some(offset) = usize_of(args, "writes_offset") {
        let requested = usize_of(args, "max_response_bytes");
        return write_page(
            repo,
            name.as_str(),
            depth,
            &writes,
            offset,
            writes_complete,
            requested,
            limits,
        );
    }

    let mentions = build_mentions(
        repo,
        name.as_str(),
        reach.as_ref(),
        include_manager_module,
        limit,
    );
    let untouched = without_code(&declared, &writes, &mentions);
    if let Some(offset) = list {
        let is_heuristic = reach.is_none();
        let reach = reach.unwrap_or_default();
        let head = object(vec![
            ("object", text(name.as_str())),
            ("depth", Json::Int(depth)),
            ("scope", text(scope_of(is_heuristic))),
            ("entry_point", text_or_null(&entry)),
            ("heuristic", Json::Bool(is_heuristic)),
            ("declared_count", count(declared.len())),
            ("files_count", count(reach.files.len())),
            ("procedures_count", count(reach.procedures.len())),
            ("writes_total", count(writes.rows.len())),
            ("writes_complete", Json::Bool(writes_complete)),
            ("mentions_count", count(mentions.rows.len())),
            ("registers_without_code_complete", Json::Bool(code_complete)),
            ("warnings", texts(&warnings)),
        ]);
        let mut items = Vec::new();
        add_section(&mut items, "declared", names_json(&declared));
        add_section(&mut items, "path.files", names_json(&reach.files));
        add_section(&mut items, "path.procedures", names_json(&reach.procedures));
        let mut rows = Vec::new();
        for row in &writes.rows {
            rows.push(write_json(row));
        }
        add_section(&mut items, "writes", rows);
        add_section(&mut items, "mentions", mentions.rows);
        add_section(&mut items, "registers_without_code", names_json(&untouched));
        let requested = usize_of(args, "max_response_bytes");
        let budget = resolve_request_budget(requested, limits);
        let answer = pages::list_page(head, items, offset, budget.applied);
        return wrap_structural(answer, Vec::new(), false);
    }
    let total = writes.rows.len();
    let mut rows = Vec::new();
    for row in writes.rows.iter().take(CAP_WRITES) {
        rows.push(write_json(row));
    }
    let declared_json = object(vec![
        ("registers", texts(&declared)),
        ("count", count(declared.len())),
        ("truncated", Json::Bool(declared_truncated)),
    ]);
    let mentions_truncated = mentions.truncated;
    let mentions_json = object(vec![
        ("count", count(mentions.rows.len())),
        ("truncated", Json::Bool(mentions.truncated)),
        ("rows", Json::Array(mentions.rows)),
    ]);
    let is_heuristic = reach.is_none();
    let reach = reach.unwrap_or_default();
    let is_cut = declared_truncated
        || reach.files.len() > CAP_PATH
        || reach.procedures.len() > CAP_PATH
        || mentions_truncated;
    let result = object(vec![
        ("object", text(name.as_str())),
        ("depth", Json::Int(depth)),
        ("scope", text(scope_of(is_heuristic))),
        ("entry_point", text_or_null(&entry)),
        ("heuristic", Json::Bool(is_heuristic)),
        ("declared", declared_json),
        ("path", path_json(&reach)),
        ("writes", writes_json(rows, 0, total, writes_complete)),
        ("mentions", mentions_json),
        ("registers_without_code", texts(&untouched)),
        ("registers_without_code_complete", Json::Bool(code_complete)),
        ("warnings", texts(&warnings)),
    ]);
    let mut response = wrap_with_meta(TOOL, result, Vec::new(), limits);
    let is_cut = is_cut || bool_of(&response, "response_truncated") == Some(true);
    // Общий предел мог укоротить показанные записи.
    if let Some(result) = get_mut(&mut response, "result") {
        let mut page = None;
        if let Some(writes) = get_mut(result, "writes") {
            set_write_cursor(writes, 0, total);
            page = writes_page(writes, 0, total);
        }
        if is_cut {
            // Срезаны не только записи: продолжение — список всех разделов.
            let pin = object(vec![("list", Json::Bool(true)), ("limit", Json::Null)]);
            page = Some(pages::first(None, pin));
        }
        if let Some(page) = page {
            set(result, "page", page);
        }
    }
    response
}
