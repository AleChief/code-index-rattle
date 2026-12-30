//! Страницы ответа: один договор для всех инструментов.
//!
//! Инструмент принимает `offset` и кладёт рядом с данными блок `page`: `offset`, `shown`,
//! `has_more`, `next_offset` и `total`, если полный счёт известен. Готовый вызов следующей
//! страницы `next_call` дописывает сервер из исходных аргументов ([`finish`]): фильтры при
//! листании не теряются, а инструмент о них не думает. Ответ, который поместился целиком,
//! блока не несёт.

use crate::json::{count, get_mut, object, set, take};
use ci_json::Json;

/// Окно выдачи: сколько строк отдать и сколько пропустить.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Window {
    pub limit: Option<usize>,
    pub offset: usize,
}

/// Какие записи набора попадают на страницу: с `from` по `to`, не включая.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub from: usize,
    pub to: usize,
    pub has_more: bool,
}

/// Страница набора из `total` записей. Страницы, взятые подряд со смещения `to`, дают весь
/// набор без пропусков и повторов: это доказано для `ci_proved::window`.
pub fn span(total: usize, offset: usize, want: usize) -> Span {
    let (from, to, has_more) = ci_proved::window(total, offset, want);
    Span { from, to, has_more }
}

/// Место страницы в наборе.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageInfo {
    pub offset: usize,
    pub shown: usize,
    /// Полный счёт, если он известен.
    pub total: Option<usize>,
    pub has_more: bool,
    /// Запись больше предела ответа: показать её нельзя, продолжение идёт за ней.
    oversize: bool,
}

impl PageInfo {
    /// Страница набора, размер которого известен.
    pub fn of_total(offset: usize, shown: usize, total: usize) -> PageInfo {
        PageInfo {
            offset,
            shown,
            total: Some(total),
            has_more: span(total, offset, shown).has_more,
            oversize: false,
        }
    }

    /// Страница набора, о котором известно только, есть ли продолжение.
    pub fn open(offset: usize, shown: usize, has_more: bool) -> PageInfo {
        PageInfo {
            offset,
            shown,
            total: None,
            has_more,
            oversize: false,
        }
    }

    /// Пустая страница с продолжением: `true` — её единственная запись не уместилась в
    /// ответ. Иначе поиск остановился раньше первой находки, и пропускать нечего.
    pub fn oversize(mut self, oversize: bool) -> PageInfo {
        self.oversize = oversize && self.has_more && self.shown == 0;
        self
    }

    fn to_json(self) -> Json {
        let mut page = vec![
            ("offset", count(self.offset)),
            ("shown", count(self.shown)),
            ("has_more", Json::Bool(self.has_more)),
        ];
        if let Some(total) = self.total {
            page.push(("total", count(total)));
        }
        if self.has_more {
            let mut next = self.offset.saturating_add(self.shown);
            if self.oversize {
                next = next.saturating_add(1);
                let note = "одна запись больше предела ответа и пропущена";
                page.push(("note", Json::text(note)));
            }
            page.push(("next_offset", count(next)));
        }
        object(page)
    }

    /// Кладёт блок `page` в поля ответа. Набор, отданный целиком, его не несёт.
    pub fn put(&self, target: &mut Vec<(String, Json)>) {
        if self.has_more || self.offset > 0 {
            set(target, "page", self.to_json());
        }
    }

    /// То же с аргументами, которые продолжение обязано изменить: `HEAD` за время
    /// листания мог уйти вперёд, и страницы сдвинулись бы.
    pub fn put_pinned(&self, target: &mut Vec<(String, Json)>, pin: Json) {
        if self.has_more || self.offset > 0 {
            let mut page = self.to_json();
            if let Json::Object(fields) = &mut page {
                set(fields, "pin", pin);
            }
            set(target, "page", page);
        }
    }
}

/// Укорачивает список до `keep` записей. `true` — список обрезан; `false` — он полный.
/// Это обещание доказано для `ci_proved::cut`.
pub fn shorten<T>(rows: &mut Vec<T>, keep: usize) -> bool {
    let (kept, is_cut) = ci_proved::cut(rows.len(), keep);
    rows.truncate(kept);
    is_cut
}

/// Укорачивает список вдвое, но не меньше чем до `floor` записей. `true` — список обрезан;
/// `false` — он полный. Доказано для `ci_proved::halve`.
pub fn halve<T>(rows: &mut Vec<T>, floor: usize) -> bool {
    let (kept, is_cut) = ci_proved::halve(rows.len(), floor);
    rows.truncate(kept);
    is_cut
}

/// Отрезает страницу от полного набора.
pub fn slice<T>(rows: &mut Vec<T>, offset: usize, want: usize) -> PageInfo {
    let total = rows.len();
    let page = span(total, offset, want);
    rows.truncate(page.to);
    rows.drain(..page.from);
    PageInfo::of_total(offset, rows.len(), total)
}

/// Отрезает от набора, взятого с одной лишней строкой, страницу из `want` строк.
pub fn cut<T>(rows: &mut Vec<T>, offset: usize, want: usize) -> PageInfo {
    let page = span(rows.len(), 0, want);
    rows.truncate(page.to);
    PageInfo::open(offset, rows.len(), page.has_more)
}

/// Блок `page` с явным продолжением: `next` — смещение следующей страницы, когда оно не
/// равно `offset + shown`; `pin` — аргументы, которые продолжение меняет.
pub fn block(
    offset: usize,
    shown: usize,
    total: Option<usize>,
    next: Option<usize>,
    pin: Json,
) -> Json {
    let mut page = vec![
        ("offset", count(offset)),
        ("shown", count(shown)),
        ("has_more", Json::Bool(next.is_some())),
    ];
    if let Some(total) = total {
        page.push(("total", count(total)));
    }
    if let Some(next) = next {
        page.push(("next_offset", count(next)));
        page.push(("pin", pin));
    }
    object(page)
}

/// Блок `page` ответа, где показаны только счётчики: содержимое — со смещения 0 вызовом с
/// аргументами `pin`.
pub fn first(total: Option<usize>, pin: Json) -> Json {
    block(0, 0, total, Some(0), pin)
}

/// Запас под шапку ответа, служебные поля и подсказку.
const PAGE_OVERHEAD_BYTES: usize = 2_000;

/// Сколько записей с начала `sizes` умещается в `budget` байт, 0 — без предела. Первая
/// берётся всегда, иначе обход зациклится.
pub fn fitting(sizes: &[usize], budget: usize) -> usize {
    let room = budget.saturating_sub(PAGE_OVERHEAD_BYTES);
    let mut used = 0usize;
    let mut taken = 0;
    while taken < sizes.len() {
        used = used.saturating_add(sizes[taken]).saturating_add(1);
        if budget != 0 && taken > 0 && used > room {
            break;
        }
        taken += 1;
    }
    taken
}

/// Страница плоского списка `items` в ответе `head`: не меньше одной записи, дальше сколько
/// уместится в `budget` байт.
pub fn list_page(
    mut head: Vec<(String, Json)>,
    mut items: Vec<Json>,
    offset: usize,
    budget: usize,
) -> Json {
    let total = items.len();
    let start = span(total, offset, 0).from;
    let mut sizes = Vec::with_capacity(total - start);
    for item in &items[start..] {
        sizes.push(item.to_text().len());
    }
    let page = span(total, offset, fitting(&sizes, budget));
    items.truncate(page.to);
    items.drain(..page.from);
    let shown = items.len();
    let next = if page.has_more { Some(page.to) } else { None };
    let page = block(offset, shown, Some(total), next, Json::Object(Vec::new()));
    set(&mut head, "page", page);
    set(&mut head, "items", Json::Array(items));
    Json::Object(head)
}

/// Готовая строка следующего вызова: `get_data_links(object='Catalog.X', offset=100)`.
/// Значение пишется как есть, в том числе `\w` у regex. С апострофом внутри кавычки двойные.
pub fn next_call_hint(tool: &str, args: &[(&str, Json)]) -> String {
    let mut out = String::from(tool);
    out.push('(');
    let mut first = true;
    for (key, value) in args {
        if !first {
            out.push_str(", ");
        }
        first = false;
        out.push_str(key);
        out.push('=');
        match value {
            Json::String(text) if !text.contains('\'') => {
                out.push('\'');
                out.push_str(text.as_str());
                out.push('\'');
            }
            Json::String(text) if !text.contains('"') => {
                out.push('"');
                out.push_str(text.as_str());
                out.push('"');
            }
            other => out.push_str(other.to_text().as_str()),
        }
    }
    out.push(')');
    out
}

/// Место блока `page`: рядом с `result` либо внутри него.
fn page_of(payload: &mut Json) -> Option<&mut Vec<(String, Json)>> {
    let own = matches!(payload.get("page"), Some(Json::Object(_)));
    let holder = if own {
        payload
    } else {
        get_mut(payload, "result")?
    };
    match get_mut(holder, "page")? {
        Json::Object(page) => Some(page),
        _ => None,
    }
}

fn find<'a>(fields: &'a [(String, Json)], key: &str) -> Option<&'a Json> {
    for (name, value) in fields {
        if name == key {
            return Some(value);
        }
    }
    None
}

fn is_true(value: Option<&Json>) -> bool {
    value == Some(&Json::Bool(true))
}

/// Смещение из аргументов вызова.
pub fn requested_offset(args: &Json) -> usize {
    match args.get("offset") {
        Some(Json::Int(offset)) => usize::try_from(*offset).unwrap_or(0),
        _ => 0,
    }
}

/// Вызов следующей страницы. `None` — продолжать нечего.
fn next_call(page: &mut Vec<(String, Json)>, tool: &str, args: &Json) -> Option<String> {
    // Аргументы, которые продолжение обязано изменить: закреплённая ревизия git, следующая
    // строка файла, раздел или направление. `null` убирает аргумент.
    let pin = match take(page, "pin") {
        Some(Json::Object(pin)) => pin,
        _ => Vec::new(),
    };
    if !is_true(find(page, "has_more")) {
        return None;
    }
    let next = match find(page, "next_offset") {
        Some(Json::Int(next)) => usize::try_from(*next).ok(),
        _ => None,
    };
    // Поиск остановлен по времени раньше первой находки: тот же вызов — не продолжение.
    if next == Some(requested_offset(args)) && pin.is_empty() {
        return None;
    }
    let mut call: Vec<(&str, Json)> = Vec::new();
    if let Json::Object(fields) = args {
        for (key, value) in fields {
            if key != "offset" && !value.is_null() && find(&pin, key.as_str()).is_none() {
                call.push((key.as_str(), value.clone()));
            }
        }
    }
    call.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    for (key, value) in &pin {
        if !value.is_null() {
            call.push((key.as_str(), value.clone()));
        }
    }
    // `repo` первым, `offset` последним: так вызов легче читать.
    if let Some(at) = call.iter().position(|part| part.0 == "repo") {
        let repo = call.remove(at);
        call.insert(0, repo);
    }
    match next {
        None | Some(0) => {}
        Some(next) => call.push(("offset", count(next))),
    }
    Some(next_call_hint(tool, &call))
}

/// Аргументы вызова набора для одного его репозитория.
fn single_repo_args(args: &Json, repo: &Json) -> Json {
    let mut one = Vec::new();
    if let Json::Object(fields) = args {
        for (key, value) in fields {
            if key != "repos" {
                set(&mut one, key.as_str(), value.clone());
            }
        }
    }
    set(&mut one, "repo", repo.clone());
    Json::Object(one)
}

/// Группа набора, от которой продолжать нечего: очередь до репозитория не дошла либо его
/// ответ срезан. Вызов за ней начинает список сначала.
pub fn restart_group(group: &mut Vec<(String, Json)>, tool: &str, args: &Json) {
    let repo = match find(group, "repo") {
        Some(repo) => repo.clone(),
        None => Json::Null,
    };
    let mut start = vec![("has_more".to_string(), Json::Bool(true))];
    let one = single_repo_args(args, &repo);
    if let Some(call) = next_call(&mut start, tool, &one) {
        set(group, "next_call", Json::String(call));
    }
}

/// Продолжения групп набора: у каждого репозитория своё.
fn add_group_calls(groups: &mut [Json], tool: &str, args: &Json) {
    for group in groups.iter_mut() {
        let mut is_cut = group.get("status") == Some(&Json::text("skipped"));
        let mut is_continued = false;
        let one = match group.get("repo") {
            Some(repo) => single_repo_args(args, repo),
            None => continue,
        };
        if let Some(payload) = get_mut(group, "payload") {
            add_next_call(payload, tool, &one);
            is_continued = match page_of(payload) {
                Some(page) => find(page, "next_call").is_some(),
                None => false,
            };
            let inner = match payload.get("result") {
                Some(result) => is_true(result.get("truncated")),
                None => false,
            };
            is_cut = inner || is_true(payload.get("truncated"));
        }
        if let (true, false, Json::Object(fields)) = (is_cut, is_continued, group) {
            restart_group(fields, tool, args);
        }
    }
}

/// Группы ответа набора; `None` — ответ не набора.
fn groups_of(payload: &mut Json) -> Option<&mut Vec<Json>> {
    match get_mut(get_mut(payload, "result")?, "repos")? {
        Json::Array(groups) => Some(groups),
        _ => None,
    }
}

/// Дописывает в `page` готовый вызов следующей страницы. `args` — аргументы, с которыми
/// пришёл вызов.
pub fn add_next_call(payload: &mut Json, tool: &str, args: &Json) {
    if let Some(groups) = groups_of(payload) {
        add_group_calls(groups, tool, args);
        return;
    }
    let Some(page) = page_of(payload) else {
        return;
    };
    // Второй список того же ответа (связи в обе стороны) листается своим вызовом.
    if let Some(Json::Object(mut also)) = take(page, "also") {
        if let Some(call) = next_call(&mut also, tool, args) {
            set(page, "also_next_call", Json::String(call));
        }
    }
    if let Some(call) = next_call(page, tool, args) {
        set(page, "next_call", Json::String(call));
    }
}

/// Инструменты, у которых смещение обязано вернуться в `page.offset`.
pub const PAGED_TOOLS: [&str; 30] = [
    "search_function",
    "search_class",
    "search_text",
    "grep_body",
    "grep_text",
    "grep_code",
    "get_callers",
    "get_callees",
    "get_imports",
    "list_files",
    "find_symbol",
    "get_function",
    "get_class",
    "get_call_tree",
    "git_log",
    "git_changed_files",
    "git_changed_functions",
    "git_changes_by_object",
    "git_diff",
    "git_show_file",
    "search_terms",
    "bsl_sql",
    "query_call_sites",
    "get_node_structure",
    "get_form_handlers",
    "get_dcs_schema",
    "get_object_profile",
    "get_file_summary",
    "posting_map",
    "get_register_writers",
];

/// Статусы служебных отказов: отдаются обычным ответом, но данных в нём нет.
const TRANSIENT_STATUSES: [&str; 6] = [
    "not_started",
    "indexing",
    "error",
    "daemon_offline",
    "unknown_repo",
    "federation_error",
];

/// Служебный ли это отказ, а не данные.
pub fn is_refusal(payload: &Json) -> bool {
    if payload.get("error").is_some() {
        return true;
    }
    match payload.get("status") {
        Some(Json::String(status)) => TRANSIENT_STATUSES.contains(&status.as_str()),
        _ => false,
    }
}

fn is_empty_list(value: Option<&Json>) -> bool {
    match value {
        Some(Json::Array(items)) => items.is_empty(),
        _ => false,
    }
}

/// Ответ другого узла несёт данные, но не подтверждает смещение. Отказ, ответ о готовности и
/// пустой список подтверждать нечем и не нужно.
fn ignores_offset(payload: &mut Json, tool: &str, args: &Json, offset: usize) -> bool {
    let result = payload.get("result");
    // Список объектов по имени прежний узел отдаёт с начала, не замечая смещения.
    let objects = tool == "get_object_structure"
        && args.get("name_like").is_some()
        && matches!(result, Some(result) if matches!(result.get("results"), Some(Json::Array(_))));
    let is_empty = is_empty_list(result) || payload.get("patch") == Some(&Json::text(""));
    if !(objects || PAGED_TOOLS.contains(&tool)) || is_empty || is_refusal(payload) {
        return false;
    }
    if let Some(result) = result {
        if is_refusal(result) {
            return false;
        }
    }
    match page_of(payload) {
        Some(page) => find(page, "offset") != Some(&count(offset)),
        None => true,
    }
}

/// Вызов, ответ которого с чужого узла надо разобрать, даже если страниц в нём нет.
pub fn asks_import_path(tool: &str, args: &Json) -> bool {
    tool == "get_imports" && matches!(args.get("path"), Some(Json::String(_)))
}

/// Узел прежней версии отбросил `path` в `get_imports`: без `module` он просит `file_id`, а с
/// `module` отдаёт строки всех файлов, и путь в них не назван.
fn ignores_path(payload: &Json) -> bool {
    if payload.get("error") == Some(&Json::text("Укажите file_id или module")) {
        return true;
    }
    if let Some(Json::Array(rows)) = payload.get("result") {
        for row in rows {
            if row.get("file_path").is_none() {
                return true;
            }
        }
    }
    false
}

fn refuse(payload: &mut Json, text: String) -> bool {
    *payload = object(vec![("error", Json::String(text))]);
    true
}

/// Завершает блок `page` готового ответа: вызов следующей страницы, пояснение за концом
/// набора, отказ, если смещение не применено. `remote` — ответ пришёл с другого узла, и его
/// версия может не знать `offset`. `true` — ответ изменён.
pub fn finish(payload: &mut Json, tool: &str, args: &Json, remote: bool) -> bool {
    let offset = requested_offset(args);
    if offset > 0 && matches!(args.get("names"), Some(Json::Array(_))) {
        return refuse(
            payload,
            format!(
                "{tool}: offset не применяется к списку names — он отдаётся целиком. Для \
                 страниц одноимённых определений передайте одно имя в name"
            ),
        );
    }
    if offset > 0 && remote && ignores_offset(payload, tool, args, offset) {
        return refuse(
            payload,
            format!(
                "{tool}: узел, на котором лежит репозиторий, не умеет листать ответ (версия до \
                 1.29.0) и вернул бы первую страницу. Обновите узел или увеличьте limit"
            ),
        );
    }
    if remote && asks_import_path(tool, args) && ignores_path(payload) {
        return refuse(
            payload,
            "get_imports: узел, на котором лежит репозиторий, не принимает path (версия до \
             1.29.0). Обновите узел или возьмите импорты файла из get_file_summary(path)"
                .to_string(),
        );
    }
    let mut had_page = groups_of(payload).is_some();
    let mut is_past_end = false;
    if let Some(page) = page_of(payload) {
        had_page = true;
        is_past_end = find(page, "shown") == Some(&Json::Int(0))
            && !is_true(find(page, "has_more"))
            && offset > 0;
    }
    if is_past_end && !is_true(payload.get("truncated")) {
        if let Json::Object(fields) = payload {
            let hint = "Смещение за концом набора: предыдущая страница была последней.";
            set(fields, "hint", Json::text(hint));
        }
    }
    add_next_call(payload, tool, args);
    if let Some(page) = page_of(payload) {
        if is_true(find(page, "has_more")) && find(page, "next_call").is_none() {
            let note = "время вышло раньше первой находки: сузьте запрос, например через \
                        path_glob, или увеличьте [mcp].tool_timeout_sec";
            set(page, "note", Json::text(note));
        }
    }
    had_page || offset > 0
}
