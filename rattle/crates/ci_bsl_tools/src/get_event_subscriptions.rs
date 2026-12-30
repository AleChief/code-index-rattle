//! `get_event_subscriptions` — подписки на события с фильтрами по модулю
//! обработчика, событию и объекту-источнику.

use crate::BslRepo;
use crate::cap::{
    RequestBudget, next_call_hint, page_by_bytes, page_window, wrap_error, wrap_with_meta,
};
use crate::common::{
    ISSUE_OBJECT, empty_index_hint, flag, indexed_xml, parse_issues, request_budget,
    resolve_object_name, similar_object_names,
};
use crate::json::{count, object, parse_texts, set, str_of, text, texts, usize_of};
use crate::names::{by_bytes, name_key, normalize_object_ref};
use crate::pages;
use crate::subscription_sources::{SourceMatch, SourceResolver, SourceTypes, is_extension};
use crate::subscription_xml::{event_filter_to_russian, event_xml};
use ci_bsl_base::EventSubscription;
use ci_bsl_store::Tables;
use ci_json::Json;
use ci_tools::Limits;
use ci_tools::page::span;
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};

const TOOL: &str = "get_event_subscriptions";
const DEFAULT_LIMIT: i64 = 50;
const MAX_LIMIT: i64 = 2000;
const MAX_WARNINGS: usize = 80;

fn is_known_param(name: &str) -> bool {
    match name {
        "repo" | "handler_module" | "event" | "source" | "exact_only" | "include_event_xml"
        | "limit" | "offset" | "max_response_bytes" => true,
        _ => false,
    }
}

/// Разобранные фильтры вызова.
struct Filters {
    module: Option<String>,
    module_key: Option<String>,
    event: Option<String>,
    event_key: Option<String>,
    source: Option<String>,
    exact_only: bool,
    with_xml: bool,
    limit: usize,
    offset: usize,
}

fn filters(args: &Json) -> Filters {
    let module = match str_of(args, "handler_module") {
        Some(name) => Some(normalize_object_ref(name)),
        None => None,
    };
    let event = match str_of(args, "event") {
        Some(name) => Some(event_filter_to_russian(name).to_string()),
        None => None,
    };
    let limit = match args.get("limit") {
        Some(value) => value.as_i64().unwrap_or(DEFAULT_LIMIT),
        None => DEFAULT_LIMIT,
    };
    Filters {
        module_key: module.as_deref().map(name_key),
        event_key: event.as_deref().map(name_key),
        module,
        event,
        source: str_of(args, "source").map(|source: &str| source.to_string()),
        exact_only: flag(args, "exact_only", false),
        with_xml: flag(args, "include_event_xml", false),
        limit: usize::try_from(ci_proved::bound(limit, 1, MAX_LIMIT)).unwrap_or(1),
        offset: usize_of(args, "offset").unwrap_or(0),
    }
}

/// Модуль подписки совпадает с ключом целиком или последними частями имени.
fn module_matches(module: &str, key: &str) -> bool {
    format!(".{}", name_key(module)).ends_with(format!(".{key}").as_str())
}

impl Filters {
    fn fits(&self, module: &str, event: &str) -> bool {
        let module_fits = match &self.module_key {
            Some(key) => module_matches(module, key.as_str()),
            None => true,
        };
        let event_fits = match &self.event_key {
            Some(key) => name_key(event) == *key,
            None => true,
        };
        module_fits && event_fits
    }

    fn by_handler(&self) -> bool {
        self.module_key.is_some() || self.event_key.is_some()
    }
}

// ── Заимствованные подписки ───────────────────────────────────────────────

/// Подписки основных конфигураций по ключу имени. `None` — их несколько, и событие
/// или обработчик у них разные: какую заимствовало расширение, не определить.
fn adopted_bases(data: &Tables) -> HashMap<String, Option<usize>> {
    let mut out: HashMap<String, Option<usize>> = HashMap::new();
    let mut at = 0;
    while at < data.subscriptions().len() {
        let row = &data.subscriptions()[at];
        if !row.adopted && !row.handler_proc.is_empty() && !is_extension(row.owner.as_str()) {
            let key = name_key(row.name.as_str());
            let next = match out.get(&key) {
                None => Some(at),
                Some(None) => None,
                Some(Some(first)) => {
                    let first = *first;
                    let known = &data.subscriptions()[first];
                    if !same_handler(known, row) {
                        None
                    } else if by_bytes(row.owner.as_str(), known.owner.as_str()) == Ordering::Less {
                        Some(at)
                    } else {
                        Some(first)
                    }
                }
            };
            out.insert(key, next);
        }
        at += 1;
    }
    out
}

fn same_handler(a: &EventSubscription, b: &EventSubscription) -> bool {
    name_key(a.event.as_str()) == name_key(b.event.as_str())
        && name_key(a.handler_module.as_str()) == name_key(b.handler_module.as_str())
        && name_key(a.handler_proc.as_str()) == name_key(b.handler_proc.as_str())
}

// ── Отбор ─────────────────────────────────────────────────────────────────

/// Отобранные записи, пути их описаний и предупреждения.
struct Selection {
    entries: Vec<Json>,
    xml_paths: Vec<Option<String>>,
    warnings: BTreeSet<String>,
}

fn sorted_rows(data: &Tables) -> Vec<&EventSubscription> {
    let mut rows: Vec<&EventSubscription> = Vec::with_capacity(data.subscriptions().len());
    for row in data.subscriptions() {
        rows.push(row);
    }
    rows.sort_by(|a, b| match by_bytes(a.name.as_str(), b.name.as_str()) {
        Ordering::Equal => by_bytes(a.owner.as_str(), b.owner.as_str()),
        other => other,
    });
    rows
}

fn entry(
    row: &EventSubscription,
    base: Option<&EventSubscription>,
    unresolved: bool,
    types: &SourceTypes,
    matched: Option<SourceMatch>,
) -> Json {
    let shown = base.unwrap_or(row);
    let mut out = object(vec![
        ("name", text(row.name.as_str())),
        ("event", Json::Null),
        ("handler_module", Json::Null),
        ("handler_proc", Json::Null),
        ("owner", text(row.owner.as_str())),
    ]);
    if !unresolved {
        set(&mut out, "event", text(shown.event.as_str()));
        set(
            &mut out,
            "handler_module",
            text(shown.handler_module.as_str()),
        );
        set(&mut out, "handler_proc", text(shown.handler_proc.as_str()));
    }
    if is_extension(row.owner.as_str()) {
        set(&mut out, "extension", text(row.owner.as_str()));
    }
    if row.adopted {
        set(&mut out, "adopted", Json::Bool(true));
    }
    if let Some(base) = base {
        set(&mut out, "inherited_from", text(base.owner.as_str()));
    }
    match matched {
        // Полный список источников с фильтром не печатается: у общих подписок
        // в нём сотни типов.
        Some(matched) => {
            set(
                &mut out,
                "sources_count",
                count(types.sources.len() + types.type_sets.len()),
            );
            set(&mut out, "matches_source", Json::Bool(true));
            set(&mut out, "matched_via", text(matched.via));
            set(&mut out, "matched_source", Json::String(matched.source));
            if let Some(name) = matched.defined_type {
                set(&mut out, "defined_type", Json::String(name));
            }
        }
        None => {
            set(&mut out, "source_path", text(row.source_path.as_str()));
            set(&mut out, "sources", texts(&types.sources));
            set(&mut out, "type_sets", texts(&types.type_sets));
        }
    }
    out
}

fn types_of(row: &EventSubscription) -> SourceTypes {
    SourceTypes {
        sources: match &row.sources_json {
            Some(source) => parse_texts(source.as_str()),
            None => Vec::new(),
        },
        type_sets: parse_texts(row.type_sets_json.as_str()),
        warnings: parse_texts(row.warnings_json.as_str()),
    }
}

/// Основа заимствованной строки: `None` — в репозитории её нет, `Some(None)` —
/// их несколько разных.
type Base = Option<Option<usize>>;

/// Проходит ли строка фильтры модуля и события; чего нельзя проверить — в `warnings`.
fn passes(
    filters: &Filters,
    row: &EventSubscription,
    scoped: &str,
    candidate: Base,
    shown: &EventSubscription,
    warnings: &mut BTreeSet<String>,
) -> bool {
    if !row.adopted || !filters.by_handler() {
        return true;
    }
    if shown.handler_module.is_empty() && shown.handler_proc.is_empty() {
        if candidate.is_none() {
            warnings.insert(format!(
                "{scoped}: adopted subscription: its event and handler \
                 are defined in the base configuration, and no base configuration \
                 in this repository has a subscription with this name, so the \
                 event/handler_module filter cannot be checked"
            ));
        }
        return false;
    }
    filters.fits(shown.handler_module.as_str(), shown.event.as_str())
}

fn select(repo: &BslRepo, filters: &Filters, resolver: Option<&SourceResolver>) -> Selection {
    let mut out = Selection {
        entries: Vec::new(),
        xml_paths: Vec::new(),
        warnings: BTreeSet::new(),
    };
    let mut bases: Option<HashMap<String, Option<usize>>> = None;
    for row in sorted_rows(repo.data) {
        let own = filters.fits(row.handler_module.as_str(), row.event.as_str());
        if !own && !row.adopted {
            continue;
        }
        let types = types_of(row);
        let mut found = BTreeSet::new();
        for warning in &types.warnings {
            found.insert(warning.clone());
        }
        let matched = match resolver {
            Some(resolver) => {
                resolver.matches(&types, row.owner.as_str(), filters.exact_only, &mut found)
            }
            None => None,
        };
        for warning in &found {
            out.warnings
                .insert(format!("{}/{}: {}", row.owner, row.name, warning));
        }
        if resolver.is_some() && matched.is_none() {
            continue;
        }
        let scoped = if row.owner.is_empty() {
            row.name.clone()
        } else {
            format!("{}/{}", row.owner, row.name)
        };
        let mut candidate: Base = None;
        if row.adopted && row.handler_module.is_empty() && row.handler_proc.is_empty() {
            if bases.is_none() {
                bases = Some(adopted_bases(repo.data));
            }
            if let Some(bases) = &bases {
                candidate = bases.get(&name_key(row.name.as_str())).copied();
            }
        }
        let base = match candidate {
            Some(Some(at)) => Some(&repo.data.subscriptions()[at]),
            _ => None,
        };
        if candidate == Some(None) {
            out.warnings.insert(format!(
                "{scoped}: adopted subscription: several base configurations \
                 in this repository define a subscription with this name and \
                 different event or handler, so neither is taken"
            ));
        }
        let shown = base.unwrap_or(row);
        if !passes(
            filters,
            row,
            scoped.as_str(),
            candidate,
            shown,
            &mut out.warnings,
        ) {
            continue;
        }
        let unresolved =
            row.adopted && shown.handler_module.is_empty() && shown.handler_proc.is_empty();
        if filters.with_xml {
            let known = !unresolved && !shown.source_path.is_empty();
            out.xml_paths.push(if known {
                Some(shown.source_path.clone())
            } else {
                None
            });
        }
        out.entries
            .push(entry(row, base, unresolved, &types, matched));
    }
    out
}

// ── Ответ ─────────────────────────────────────────────────────────────────

fn event_xml_of(repo: &BslRepo, item: &Json, path: &Option<String>) -> Json {
    let found = match (path, str_of(item, "name"), str_of(item, "event")) {
        (Some(path), Some(name), Some(event)) => match indexed_xml(repo, path.as_str()) {
            Some(content) => event_xml(content.as_str(), name, event),
            None => None,
        },
        _ => None,
    };
    match found {
        Some(event) => Json::String(event),
        None => Json::Null,
    }
}

/// Готовый вызов следующей страницы с теми же фильтрами.
fn next_page(repo: &BslRepo, filters: &Filters, budget: &RequestBudget, next: usize) -> String {
    let mut params = vec![("repo", text(repo.alias))];
    if let Some(source) = &filters.source {
        params.push(("source", text(source.as_str())));
    }
    if let Some(event) = &filters.event {
        params.push(("event", text(event.as_str())));
    }
    if let Some(module) = &filters.module {
        params.push(("handler_module", text(module.as_str())));
    }
    if filters.exact_only {
        params.push(("exact_only", Json::Bool(true)));
    }
    if filters.with_xml {
        params.push(("include_event_xml", Json::Bool(true)));
    }
    params.push(("limit", count(filters.limit)));
    if let Some(requested) = budget.requested {
        params.push(("max_response_bytes", count(requested)));
    }
    params.push(("offset", count(next)));
    next_call_hint(TOOL, &params)
}

/// Записать, есть ли модуль фильтра; для неизвестного — похожие имена и подсказка.
fn mark_module(repo: &BslRepo, module: &str, any: bool, result: &mut Json) -> Option<String> {
    let full = if module.contains('.') {
        module.to_string()
    } else {
        format!("CommonModule.{module}")
    };
    let mut found = any
        || (name_key(full.as_str()).starts_with("commonmodule.")
            && resolve_object_name(repo.data, full.as_str()).is_some());
    if !found {
        // Подписка модуля могла не пройти остальные фильтры.
        let key = name_key(module);
        for row in repo.data.subscriptions() {
            if !row.handler_module.is_empty()
                && module_matches(row.handler_module.as_str(), key.as_str())
            {
                found = true;
                break;
            }
        }
    }
    set(result, "handler_module_found", Json::Bool(found));
    if found {
        return None;
    }
    let mut similar = Vec::new();
    for name in similar_object_names(repo.data, full.as_str()) {
        if name.starts_with("CommonModule.") {
            similar.push(name);
        }
    }
    let see = if similar.is_empty() {
        ""
    } else {
        " (похожие — в did_you_mean)"
    };
    set(result, "did_you_mean", texts(&similar));
    Some(format!(
        "Общего модуля '{module}' нет ни в перечне метаданных, ни в подписках, \
         поэтому пустой ответ не означает, что подписок у модуля нет: проверьте \
         имя{see}."
    ))
}

/// События, на которые в индексе есть подписки, по алфавиту.
fn stored_events(data: &Tables) -> Vec<String> {
    let mut out = BTreeSet::new();
    for row in data.subscriptions() {
        if !row.event.is_empty() {
            out.insert(row.event.clone());
        }
    }
    Vec::from_iter(out)
}

/// Событие с опечаткой: сверяется с событиями самого индекса.
fn mark_event(data: &Tables, key: &str, result: &mut Json) -> Option<String> {
    let known = stored_events(data);
    let mut found = false;
    for name in &known {
        found = found || name_key(name.as_str()) == key;
    }
    set(result, "event_found", Json::Bool(found));
    if found || known.is_empty() {
        return None;
    }
    Some(format!(
        "Подписок на такое событие в конфигурации нет. События подписок: {}.",
        known.join(", ")
    ))
}

fn unknown_params(args: &Json) -> Option<Json> {
    let mut unknown = Vec::new();
    if let Json::Object(fields) = args {
        for (key, _) in fields {
            if !is_known_param(key.as_str()) {
                unknown.push(key.clone());
            }
        }
    }
    if unknown.is_empty() {
        return None;
    }
    let error = format!("неизвестные параметры: {}", unknown.join(", "));
    Some(object(vec![
        ("error", Json::String(error)),
        (
            "hint",
            text(
                "Допустимые фильтры: handler_module (модуль-обработчик), \
             event (событие, рус./англ.), source (объект-источник, \
             например 'Document.ЗаказКлиента' или короткое имя), exact_only, include_event_xml, limit.",
            ),
        ),
    ]))
}

pub fn run(repo: &BslRepo, args: &Json, limits: &Limits) -> Json {
    if let Some(error) = unknown_params(args) {
        return wrap_error(error);
    }
    let filters = filters(args);
    let budget = request_budget(args, limits);
    let resolver = match &filters.source {
        Some(source) => Some(SourceResolver::load(repo.data, source.as_str())),
        None => None,
    };
    let Selection {
        entries,
        xml_paths,
        mut warnings,
    } = select(repo, &filters, resolver.as_ref());
    let mut exact = false;
    for item in &entries {
        exact = exact || str_of(item, "matched_via") == Some("exact");
    }
    if let (Some(resolver), Some(source), false) = (&resolver, &filters.source, exact) {
        if resolver.missing_qualified_object(repo.data) {
            warnings.insert(format!(
                "source_not_found: {source} is absent from indexed metadata. Subscriptions matching a source type set may still be listed"
            ));
        }
    }
    for issue in parse_issues(repo.data, ISSUE_OBJECT, None) {
        if issue.owner.starts_with("EventSubscription.") {
            warnings.insert(format!("{}: {}", issue.path, issue.message));
        }
    }
    let mut page = page_window(entries, filters.offset, filters.limit, budget.applied);
    let mut dependencies = BTreeSet::new();
    if filters.with_xml {
        let paths = &xml_paths[page.offset..page.offset + page.shown];
        let mut items = std::mem::take(&mut page.items);
        for (item, path) in items.iter_mut().zip(paths) {
            let event = event_xml_of(repo, item, path);
            set(item, "event_xml", event);
        }
        // Поле увеличило записи, поэтому страница режется ещё раз.
        let shorter = page_by_bytes(items, 0, budget.applied);
        page.items = shorter.items;
        page.shown = shorter.shown;
        page.has_more = span(page.total, page.offset, page.shown).has_more;
        for path in paths.iter().take(page.shown) {
            if let Some(path) = path {
                dependencies.insert(path.clone());
            }
        }
    }
    let mut shown_warnings = Vec::new();
    for warning in warnings.iter().take(MAX_WARNINGS) {
        shown_warnings.push(warning.clone());
    }
    let mut result = object(vec![
        (
            "subscriptions",
            Json::Array(std::mem::take(&mut page.items)),
        ),
        ("count", count(page.shown)),
        ("total", count(page.total)),
        ("truncated", Json::Bool(page.has_more)),
        ("limit", count(filters.limit)),
        ("complete", Json::Bool(warnings.is_empty())),
        ("warnings_count", count(warnings.len())),
        ("warnings", texts(&shown_warnings)),
    ]);
    let missing_module = match &filters.module {
        Some(module) => mark_module(repo, module.as_str(), page.total > 0, &mut result),
        None => None,
    };
    let missing_event = match &filters.event_key {
        Some(key) if page.total == 0 => mark_event(repo.data, key.as_str(), &mut result),
        _ => None,
    };
    page.annotate(&mut result, "subscriptions");
    if page.has_more || filters.offset > 0 {
        let next = page.next_offset();
        let pin = pages::no_pin();
        let block = pages::block(filters.offset, page.shown, Some(page.total), next, pin);
        set(&mut result, "page", block);
    }
    if budget.requested.is_some() {
        set(
            &mut result,
            "response_budget_applied",
            count(budget.applied),
        );
    }
    if let Some(next) = page.next_offset() {
        let hint = format!(
            "Показано {} из {} (со смещения {}). Следующая страница — 1 вызов:\n{}",
            page.shown,
            page.total,
            filters.offset,
            next_page(repo, &filters, &budget, next)
        );
        set(&mut result, "hint", Json::String(hint));
    } else if page.total == 0 {
        if let Some(hint) = empty_index_hint(repo) {
            set(&mut result, "hint", text(hint));
        } else if let Some(hint) = missing_module.or(missing_event) {
            set(&mut result, "hint", Json::String(hint));
        }
    }
    let mut paths = Vec::new();
    for path in dependencies {
        paths.push(path);
    }
    wrap_with_meta(TOOL, result, paths, limits)
}
