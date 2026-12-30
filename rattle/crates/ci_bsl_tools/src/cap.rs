//! Размер ответа: предел в байтах, обрез списков, свёртка секций и страницы.
//! Повторяет `mcp/cap.rs` оригинала; настройки сервера — в `ci_tools::Limits`.

use crate::json::{MAX_DEPTH, array_of, count, get_mut, object, printed_len, remove, set, set_new};
use ci_json::Json;
use ci_tools::Limits;
use ci_tools::page::span;

pub const CAP_HINT: &str = "Ответ усечён до лимита размера ([mcp].max_response_bytes) во избежание \
сброса в файл на стороне клиента. Самые длинные массивы сокращены — рядом с каждым `<ключ>_total` \
(исходное число элементов) и `<ключ>_truncated`. Нужен полный перечень — запросите точечно \
(по конкретному имени/фильтру) либо поднимите [mcp].max_response_bytes.";

pub const OMIT_HINT: &str = "Крупные секции опущены ЦЕЛИКОМ (массив/мапа = полные данные \
объекта; частичный обрез исказил бы ответ). Рядом — `<секция>_omitted` + `<секция>_count`. \
Любая опущенная секция доступна ПОЛНОСТЬЮ: запроси объект с узким sections=[<секция>] — \
одна секция помещается в ответ, а если она велика, придёт страницами (в ответе будут \
`<секция>_shown`/`<секция>_total` и готовый вызов следующей страницы с offset=). \
Нужно проверить одно конкретное значение — быстрее grep_code/grep_body по его имени.";

/// Предел одного ответа с учётом параметра `max_response_bytes`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestBudget {
    pub applied: usize,
    pub requested: Option<usize>,
    pub clamped: bool,
    /// Больше этого клиент запросить не может.
    pub hard: usize,
}

pub fn resolve_request_budget(requested: Option<usize>, limits: &Limits) -> RequestBudget {
    let hard = limits.response_bytes_hard;
    match requested {
        None | Some(0) => RequestBudget {
            applied: limits.response_bytes,
            requested,
            clamped: false,
            hard,
        },
        Some(bytes) if bytes > hard => RequestBudget {
            applied: hard,
            requested,
            clamped: true,
            hard,
        },
        Some(bytes) => RequestBudget {
            applied: bytes,
            requested,
            clamped: false,
            hard,
        },
    }
}

/// Шаг от объекта к полю или от массива к элементу.
#[derive(Debug, Clone, PartialEq)]
enum Step {
    Key(String),
    Item(usize),
}

/// Секция — поле `key` объекта, до которого ведёт `parent`.
#[derive(Debug, Clone)]
struct Section {
    parent: Vec<Step>,
    key: String,
    items: usize,
    size: usize,
}

fn at_path<'a>(root: &'a mut Json, path: &[Step]) -> Option<&'a mut Json> {
    let mut current = root;
    for step in path {
        current = match (step, current) {
            (Step::Key(key), Json::Object(fields)) => {
                let mut found = None;
                for field in fields.iter_mut() {
                    if field.0.as_str() == key.as_str() {
                        found = Some(&mut field.1);
                        break;
                    }
                }
                match found {
                    Some(value) => value,
                    None => return None,
                }
            }
            (Step::Item(at), Json::Array(items)) => match items.get_mut(*at) {
                Some(value) => value,
                None => return None,
            },
            _ => return None,
        };
    }
    Some(current)
}

/// Минимум ключей, при котором объект считается секцией данных, а не обёрткой.
const OBJECT_MIN_KEYS: usize = 16;

struct Search {
    objects_too: bool,
    best: Option<Section>,
}

fn consider(search: &mut Search, value: &Json, path: &[Step], items: usize) {
    let size = printed_len(value);
    let better = match &search.best {
        Some(best) => size > best.size,
        None => true,
    };
    if !better {
        return;
    }
    if let Some((Step::Key(key), parent)) = path.split_last() {
        let parent = parent.to_vec();
        search.best = Some(Section {
            parent,
            key: key.clone(),
            items,
            size,
        });
    }
}

fn walk(search: &mut Search, value: &Json, path: &mut Vec<Step>, depth: usize) {
    if depth == 0 {
        return;
    }
    let named = match path.last() {
        Some(Step::Key(_)) => true,
        _ => false,
    };
    match value {
        Json::Array(items) => {
            if named && items.len() > 1 {
                consider(search, value, path, items.len());
            }
            let mut at = 0;
            for item in items {
                path.push(Step::Item(at));
                walk(search, item, path, depth - 1);
                path.pop();
                at += 1;
            }
        }
        Json::Object(fields) => {
            if named && search.objects_too && fields.len() > OBJECT_MIN_KEYS {
                consider(search, value, path, fields.len());
            }
            for field in fields {
                path.push(Step::Key(field.0.clone()));
                walk(search, &field.1, path, depth - 1);
                path.pop();
            }
        }
        _ => {}
    }
}

/// Самая тяжёлая секция: массив длиннее одного элемента либо (с `objects_too`)
/// объект больше `OBJECT_MIN_KEYS` ключей. При равенстве — первая по порядку.
fn heaviest(root: &Json, objects_too: bool) -> Option<Section> {
    let mut search = Search {
        objects_too,
        best: None,
    };
    let mut path = Vec::new();
    walk(&mut search, root, &mut path, MAX_DEPTH);
    search.best
}

/// Заменить секцию отметками `<ключ>_omitted` и `<ключ>_count`.
fn omit(root: &mut Json, section: &Section) -> bool {
    match at_path(root, &section.parent) {
        Some(parent) => {
            if parent.as_object().is_none() {
                return false;
            }
            let key = section.key.as_str();
            remove(parent, key);
            set(parent, format!("{key}_omitted").as_str(), Json::Bool(true));
            set(
                parent,
                format!("{key}_count").as_str(),
                count(section.items),
            );
            true
        }
        None => false,
    }
}

/// Выбросить самые тяжёлые секции целиком, пока ответ не уложится в `budget`.
pub fn omit_oversize_sections(value: &mut Json, budget: usize) -> bool {
    if budget == 0 || printed_len(value) <= budget {
        return false;
    }
    let mut any = false;
    let mut steps = 0;
    while steps < 256 && printed_len(value) > budget {
        steps += 1;
        let section = match heaviest(value, true) {
            Some(section) => section,
            None => break,
        };
        if !omit(value, &section) {
            break;
        }
        any = true;
    }
    any
}

const RESULTS_MARKERS_BYTES: usize = 48;

/// Что пришлось сделать с ответом-поиском, чтобы уложиться в предел.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SearchShrink {
    pub full_bytes: usize,
    pub sections_omitted: bool,
    pub results_shortened: bool,
    pub results_total: usize,
    pub results_shown: usize,
}

impl SearchShrink {
    pub fn any(&self) -> bool {
        self.sections_omitted || self.results_shortened
    }
}

fn is_protected(key: &str) -> bool {
    match key {
        "full_name" | "meta_type" | "name" | "synonym" | "matched_by" => true,
        _ => false,
    }
}

fn heaviest_in_results(root: &Json) -> Option<Section> {
    let mut best: Option<Section> = None;
    let mut at = 0;
    for item in array_of(root, "results") {
        if let Some(mut section) = heaviest(item, true) {
            let better = match &best {
                Some(found) => section.size > found.size,
                None => true,
            };
            if better && !is_protected(section.key.as_str()) {
                let mut parent = vec![Step::Key("results".to_string()), Step::Item(at)];
                parent.append(&mut section.parent);
                section.parent = parent;
                best = Some(section);
            }
        }
        at += 1;
    }
    best
}

/// Ужать `{results: […]}`: сначала секции внутри найденных, потом сам список.
/// Опознание найденного не выбрасывается, хотя бы один элемент остаётся всегда.
pub fn shrink_search_results(value: &mut Json, budget: usize) -> SearchShrink {
    let mut out = SearchShrink {
        full_bytes: printed_len(value),
        ..SearchShrink::default()
    };
    if budget == 0 || out.full_bytes <= budget {
        return out;
    }
    let mut steps = 0;
    while steps < 1024 && printed_len(value) > budget {
        steps += 1;
        let section = match heaviest_in_results(value) {
            Some(section) => section,
            None => break,
        };
        if !omit(value, &section) {
            break;
        }
        out.sections_omitted = true;
    }
    if printed_len(value) <= budget {
        return out;
    }
    let total = array_of(value, "results").len();
    let mut shown = total;
    while shown > 1 && printed_len(value) + RESULTS_MARKERS_BYTES > budget {
        shown -= 1;
        if let Some(Json::Array(items)) = get_mut(value, "results") {
            items.truncate(shown);
        }
    }
    if shown < total {
        set(value, "results_total", count(total));
        set(value, "results_shown", count(shown));
        out.results_shortened = true;
        out.results_total = total;
        out.results_shown = shown;
    }
    out
}

/// Укорачивать вдвое самый тяжёлый массив, пока ответ не уложится в `budget`.
pub fn cap_response(value: &mut Json, budget: usize) -> bool {
    if budget == 0 || printed_len(value) <= budget {
        return false;
    }
    let mut any = false;
    let mut steps = 0;
    while steps < 256 && printed_len(value) > budget {
        steps += 1;
        let section = match heaviest(value, false) {
            Some(section) => section,
            None => break,
        };
        let parent = match at_path(value, &section.parent) {
            Some(parent) => parent,
            None => break,
        };
        let key = section.key.as_str();
        // Отметка ставится, только если список и правда стал короче.
        let is_cut = match get_mut(parent, key) {
            Some(Json::Array(items)) => ci_tools::page::halve(items, 0),
            _ => false,
        };
        if !is_cut {
            break;
        }
        set_new(
            parent,
            format!("{key}_total").as_str(),
            count(section.items),
        );
        set(
            parent,
            format!("{key}_truncated").as_str(),
            Json::Bool(true),
        );
        any = true;
    }
    any
}

/// Полный вариант, если он укладывается в предел, иначе свёрнутый.
pub fn fold_to_budget(full: Json, folded: Json, budget: usize) -> (Json, bool) {
    if budget == 0 || printed_len(&full) <= budget {
        (full, false)
    } else {
        (folded, true)
    }
}

/// Запас под шапку ответа, служебные поля и подсказку.
const PAGE_OVERHEAD_BYTES: usize = 2_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub items: Vec<Json>,
    pub offset: usize,
    pub shown: usize,
    pub total: usize,
    pub has_more: bool,
}

impl Page {
    pub fn next_offset(&self) -> Option<usize> {
        if self.has_more {
            Some(self.offset + self.shown)
        } else {
            None
        }
    }

    /// `<ключ>_shown`, `<ключ>_total`, `<ключ>_offset`, `<ключ>_has_more`.
    pub fn annotate(&self, target: &mut Json, key: &str) {
        set(target, format!("{key}_shown").as_str(), count(self.shown));
        set(target, format!("{key}_total").as_str(), count(self.total));
        set(target, format!("{key}_offset").as_str(), count(self.offset));
        set(
            target,
            format!("{key}_has_more").as_str(),
            Json::Bool(self.has_more),
        );
    }
}

/// Страница по байтам. Первый элемент берётся всегда, иначе обход зациклится.
pub fn page_by_bytes(items: Vec<Json>, offset: usize, budget: usize) -> Page {
    let total = items.len();
    page_of(items, offset, total, budget)
}

/// Страница из окна `offset..offset + limit`; `total` считается по всему набору.
pub fn page_window(items: Vec<Json>, offset: usize, limit: usize, budget: usize) -> Page {
    page_of(items, offset, limit.max(1), budget)
}

fn page_of(mut items: Vec<Json>, offset: usize, limit: usize, budget: usize) -> Page {
    let total = items.len();
    // Сколько записей от смещения умещается; само окно режет `ci_proved::window`.
    let start = span(total, offset, 0).from;
    let room = budget.saturating_sub(PAGE_OVERHEAD_BYTES);
    let mut used = 0usize;
    let mut fit = 0;
    while start + fit < total && fit < limit {
        let size = printed_len(&items[start + fit]) + 1;
        if budget != 0 && fit > 0 && used + size > room {
            break;
        }
        used += size;
        fit += 1;
    }
    let window = span(total, offset, fit);
    items.truncate(window.to);
    items.drain(..window.from);
    Page {
        items,
        offset: window.from,
        shown: window.to - window.from,
        total,
        has_more: window.has_more,
    }
}

/// Готовая строка следующего вызова: `get_data_links(object='Catalog.X', offset=100)`.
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
            Json::String(value) => {
                out.push('\'');
                out.push_str(value.as_str());
                out.push('\'');
            }
            other => out.push_str(other.to_text().as_str()),
        }
    }
    out.push(')');
    out
}

/// Обёртка `{_meta, result}`; списочные инструменты урезаются до предела.
pub fn wrap_with_meta(
    tool: &str,
    mut result: Json,
    dependent_files: Vec<String>,
    limits: &Limits,
) -> Json {
    let truncated = limits.cuts_lists_of(tool)
        && crate::pages::cap_page(tool, &mut result, limits.response_bytes);
    let mut out = wrap(result, dependent_files);
    if truncated {
        set(&mut out, "response_truncated", Json::Bool(true));
        set(&mut out, "response_truncated_hint", Json::text(CAP_HINT));
    }
    out
}

/// То же для структурных инструментов: своим размером они управляют сами.
pub fn wrap_structural(result: Json, dependent_files: Vec<String>, omitted: bool) -> Json {
    let mut out = wrap(result, dependent_files);
    if omitted {
        set(&mut out, "response_sections_omitted", Json::Bool(true));
        set(
            &mut out,
            "response_sections_omitted_hint",
            Json::text(OMIT_HINT),
        );
    }
    out
}

fn wrap(result: Json, dependent_files: Vec<String>) -> Json {
    let meta = object(vec![(
        "dependent_files",
        crate::json::texts(&dependent_files),
    )]);
    object(vec![("_meta", meta), ("result", result)])
}

pub fn wrap_error(error: Json) -> Json {
    wrap(error, Vec::new())
}
