//! `get_data_links` — окрестность объекта в графе связей данных.
//!
//! Обход в ширину: каждый объект разворачивается один раз, рёбра отдаются
//! страницей по размеру ответа, рядом — счётчики по видам связи.

use crate::BslRepo;
use crate::cap::{next_call_hint, page_window, wrap_error, wrap_with_meta};
use crate::common::{mark_object_found, object_value, request_budget, warn_collapsed_refs};
use crate::externals::{external_namesakes, note_namesakes, resolve_object_or_external};
use crate::get_object_profile::increment;
use crate::get_object_structure::failure;
use crate::json::{bool_of, count, get_mut, object, set, str_of, text, usize_of};
use crate::names::normalize_object_ref;
use crate::pages;
use ci_bsl_base::DataLink;
use ci_bsl_store::Tables;
use ci_json::Json;
use ci_tools::Limits;
use ci_tools::page::span;
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

const TOOL: &str = "get_data_links";
const DEFAULT_LIMIT: i64 = 100;
const MAX_LIMIT: i64 = 1000;
const MAX_WALK_EDGES: usize = 20_000;
const WALK_TIMEOUT_SECS: u64 = 8;

/// Целый аргумент в границах; не число — `default`.
pub fn clamped(args: &Json, key: &str, default: i64, low: i64, high: i64) -> i64 {
    let value = match args.get(key) {
        Some(value) => value.as_i64().unwrap_or(default),
        None => default,
    };
    ci_proved::bound(value, low, high)
}

/// Тот же аргумент для сравнения с длинами; `low` не меньше нуля.
pub fn clamped_size(args: &Json, key: &str, default: i64, low: i64, high: i64) -> usize {
    usize::try_from(clamped(args, key, default, low, high)).unwrap_or(0)
}

/// Рёбра по концу: объект → номера строк в порядке таблицы.
pub fn links_by_end(data: &Tables, outgoing: bool) -> HashMap<&str, Vec<usize>> {
    let mut out: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut at = 0;
    for link in data.data_links() {
        let end = if outgoing {
            link.from_object.as_str()
        } else {
            link.to_object.as_str()
        };
        out.entry(end).or_insert_with(Vec::new).push(at);
        at += 1;
    }
    out
}

pub struct Walk {
    /// Рёбра по возрастанию глубины.
    pub edges: Vec<Json>,
    pub by_kind: Json,
    pub stopped_by_time: bool,
    pub edges_capped: bool,
    /// Полное число рёбер, если оно известно точно (глубина 1).
    pub exact_total: Option<usize>,
}

impl Walk {
    pub fn total(&self) -> usize {
        self.exact_total.unwrap_or(self.edges.len())
    }

    /// Обход собрал не всё, и сколько осталось — неизвестно.
    pub fn total_is_partial(&self) -> bool {
        self.exact_total.is_none() && (self.edges_capped || self.stopped_by_time)
    }
}

/// Сколько рёбер собирать: страница с запасом для счётчиков.
pub fn walk_cap(limit: usize, offset: usize, depth: usize) -> usize {
    let limit = limit.max(1);
    let next = if depth > 1 { 1 } else { 0 };
    offset
        .saturating_add(limit)
        .saturating_add(next)
        .max(limit.saturating_mul(10))
        .min(MAX_WALK_EDGES)
}

fn edge_json(link: &DataLink, depth: usize) -> Json {
    object(vec![
        ("from_object", text(link.from_object.as_str())),
        ("from_path", text(link.from_path.as_str())),
        ("to_object", text(link.to_object.as_str())),
        ("link_kind", text(link.link_kind.as_str())),
        ("is_composite", Json::Bool(link.is_composite)),
        ("is_universal", Json::Bool(link.is_universal)),
        ("depth", count(depth)),
    ])
}

/// Обойти окрестность объектов `starts` до `depth` шагов, собрав не больше `cap` рёбер.
pub fn walk_links(
    data: &Tables,
    starts: &[String],
    depth: usize,
    outgoing: bool,
    cap: usize,
    timeout: Duration,
) -> Walk {
    let started = Instant::now();
    let by_end = links_by_end(data, outgoing);
    let mut out = Walk {
        edges: Vec::new(),
        by_kind: object(Vec::new()),
        stopped_by_time: false,
        edges_capped: false,
        exact_total: None,
    };
    let cap = cap.max(1);
    let mut visited: HashSet<&str> = HashSet::new();
    let mut queue: VecDeque<(&str, usize)> = VecDeque::new();
    for start in starts {
        visited.insert(start.as_str());
        queue.push_back((start.as_str(), 0));
    }
    while let Some((node, node_depth)) = queue.pop_front() {
        if node_depth >= depth {
            continue;
        }
        if started.elapsed() >= timeout {
            out.stopped_by_time = true;
            break;
        }
        let rows = match by_end.get(node) {
            Some(rows) => rows,
            None => continue,
        };
        for &row in rows {
            let link = &data.data_links()[row];
            increment(&mut out.by_kind, link.link_kind.as_str());
            out.edges.push(edge_json(link, node_depth + 1));
            if out.edges.len() >= cap {
                out.edges_capped = true;
                break;
            }
            // У обобщённых ссылок исходящих рёбер нет.
            let next = if !outgoing {
                link.from_object.as_str()
            } else if link.is_universal {
                continue;
            } else {
                link.to_object.as_str()
            };
            if node_depth + 1 < depth && visited.insert(next) {
                queue.push_back((next, node_depth + 1));
            }
        }
        if out.edges_capped {
            break;
        }
    }
    if depth == 1 && (out.edges_capped || out.stopped_by_time) {
        // Остановка не мешает точным числам: на глубине 1 это все рёбра объекта.
        let mut total = 0;
        let mut by_kind = object(Vec::new());
        for start in starts {
            if let Some(rows) = by_end.get(start.as_str()) {
                total += rows.len();
                for &row in rows {
                    increment(&mut by_kind, data.data_links()[row].link_kind.as_str());
                }
            }
        }
        out.by_kind = by_kind;
        out.exact_total = Some(total);
    }
    out
}

fn has_edges(data: &Tables, name: &str) -> bool {
    for link in data.data_links() {
        if link.from_object == name || link.to_object == name {
            return true;
        }
    }
    false
}

struct Request {
    name: String,
    direction: String,
    depth: usize,
    limit: usize,
    offset: usize,
}

/// Блок страницы направления `key`. Не поместились обе стороны — у второй своё
/// продолжение.
fn add_page(
    result: &mut Json,
    key: &str,
    offset: usize,
    shown: usize,
    total: usize,
    has_more: bool,
) {
    let next = if has_more { Some(offset + shown) } else { None };
    let pin = object(vec![("direction", text(key))]);
    let block = pages::block(offset, shown, Some(total), next, pin);
    let is_free = match result.get("page") {
        Some(page) => bool_of(page, "has_more") != Some(true) && has_more,
        None => true,
    };
    if is_free {
        set(result, "page", block);
    } else if has_more {
        if let Some(page) = get_mut(result, "page") {
            set(page, "also", block);
        }
    }
}

/// Рёбра одного направления — в `result`; возвращает подсказку следующей страницы.
fn add_direction(
    repo: &BslRepo,
    request: &Request,
    key: &str,
    mut walk: Walk,
    budget: usize,
    result: &mut Json,
) -> Option<String> {
    let total = walk.total();
    let partial = walk.total_is_partial();
    let edges = std::mem::take(&mut walk.edges);
    let mut page = page_window(edges, request.offset, request.limit, budget);
    let shown = page.shown;
    page.total = total;
    page.has_more = shown > 0 && span(total, request.offset, shown).has_more;
    set(result, key, Json::Array(std::mem::take(&mut page.items)));
    page.annotate(result, key);
    set(result, format!("{key}_by_kind").as_str(), walk.by_kind);
    set(
        result,
        format!("{key}_truncated").as_str(),
        Json::Bool(page.has_more),
    );
    if partial {
        set(
            result,
            format!("{key}_total_partial").as_str(),
            Json::Bool(true),
        );
    }
    if page.has_more || request.offset > 0 {
        add_page(result, key, request.offset, shown, total, page.has_more);
    }
    if !page.has_more {
        return None;
    }
    let params = [
        ("repo", text(repo.alias)),
        ("object", text(request.name.as_str())),
        ("direction", text(key)),
        ("depth", count(request.depth)),
        ("limit", count(request.limit)),
        ("offset", count(request.offset + shown)),
    ];
    Some(format!(
        "Направление '{}': показано {} рёбер из {}. Следующая страница — 1 вызов:\n{}\n\
         Часто дешевле не листать, а сузить запрос: счётчики по видам связи — в {}_by_kind.",
        key,
        shown,
        total,
        next_call_hint(TOOL, &params),
        key
    ))
}

fn stop_hint(depth: usize) -> String {
    if depth > 1 {
        format!(
            "Обход прерван по времени ({WALK_TIMEOUT_SECS} с) — отдано то, что успело собраться. \
             Уменьшите depth: на глубине больше 1 число рёбер растёт кратно."
        )
    } else {
        format!(
            "Обход прерван по времени ({WALK_TIMEOUT_SECS} с) — отдано то, что успело собраться; \
             полное число рёбер и счётчики по видам связи подсчитаны точно. \
             Рёбра направления, до которого обход не дошёл, — отдельным вызовом с direction."
        )
    }
}

fn cap_hint(depth: usize, cap: usize) -> String {
    if depth > 1 {
        format!(
            "Обход остановлен на {cap} рёбрах — столько в один ответ всё равно не уходит. \
             Уменьшите depth или разбирайте по видам связи."
        )
    } else {
        format!(
            "Обход остановлен на {cap} рёбрах — столько в один ответ всё равно не уходит. \
             Полное число рёбер и счётчики по видам связи подсчитаны точно."
        )
    }
}

pub fn run(repo: &BslRepo, args: &Json, limits: &Limits) -> Json {
    let asked = match object_value(args, "object") {
        Some(value) => normalize_object_ref(value),
        None => return failure("missing required parameter 'object' (string)"),
    };
    let direction = str_of(args, "direction").unwrap_or("both");
    let both = direction == "both";
    let offset = usize_of(args, "offset").unwrap_or(0);
    if offset > 0 && both {
        return wrap_error(object(vec![
            ("error", text("offset требует одного направления")),
            (
                "hint",
                text(
                    "Повторите вызов с direction='out' или direction='in' — страницы считаются по одному направлению.",
                ),
            ),
        ]));
    }
    let budget = request_budget(args, limits);
    let namesakes = external_namesakes(repo.data, asked.as_str());
    let (name, found) = resolve_object_or_external(repo.data, asked.as_str());
    let starts = if namesakes.is_empty() {
        vec![name.clone()]
    } else {
        namesakes.clone()
    };
    let request = Request {
        name,
        direction: direction.to_string(),
        depth: clamped_size(args, "depth", 1, 1, 4),
        limit: clamped_size(args, "limit", DEFAULT_LIMIT, 1, MAX_LIMIT),
        offset,
    };
    let share = if both {
        budget.applied / 2
    } else {
        budget.applied
    };
    let mut result = object(vec![
        ("object", text(request.name.as_str())),
        ("depth", count(request.depth)),
        ("direction", text(request.direction.as_str())),
        ("limit", count(request.limit)),
    ]);
    note_namesakes(&mut result, &namesakes);
    let cap = walk_cap(request.limit, offset, request.depth);
    let mut hints: Vec<String> = Vec::new();
    let mut stopped = false;
    let mut capped = false;
    let mut total = 0;
    let started = Instant::now();
    for key in ["out", "in"] {
        if !both && request.direction != key {
            continue;
        }
        let left = Duration::from_secs(WALK_TIMEOUT_SECS).saturating_sub(started.elapsed());
        let outgoing = key == "out";
        let walk = walk_links(repo.data, &starts, request.depth, outgoing, cap, left);
        stopped = stopped || walk.stopped_by_time;
        capped = capped || walk.edges_capped;
        total += walk.total();
        if let Some(hint) = add_direction(repo, &request, key, walk, share, &mut result) {
            hints.push(hint);
        }
    }
    // У узла вне перечня рёбра могут идти только в другом направлении.
    let suggest = !found
        && total == 0
        && !stopped
        && !capped
        && (both || !has_edges(repo.data, request.name.as_str()));
    let name = request.name.as_str();
    if let Some(hint) = mark_object_found(repo.data, &mut result, name, found, suggest) {
        hints.push(hint);
    }
    if stopped {
        set(&mut result, "walk_stopped_by_time", Json::Bool(true));
        hints.push(stop_hint(request.depth));
    }
    if capped {
        set(&mut result, "walk_edges_capped", Json::Bool(true));
        hints.push(cap_hint(request.depth, cap));
    }
    if !hints.is_empty() {
        set(&mut result, "hint", Json::String(hints.join("\n")));
    }
    if budget.requested.is_some() {
        set(
            &mut result,
            "response_budget_applied",
            count(budget.applied),
        );
    }
    if (both || request.direction == "in") && (request.depth > 1 || !name.starts_with('*')) {
        warn_collapsed_refs(repo.data, &mut result);
    }
    wrap_with_meta(TOOL, result, Vec::new(), limits)
}
