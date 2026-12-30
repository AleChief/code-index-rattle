//! `get_object_structure` — структура объекта конфигурации по полному имени.

use crate::cap::{
    RequestBudget, SearchShrink, next_call_hint, omit_oversize_sections, page_by_bytes,
    shrink_search_results, wrap_error, wrap_structural,
};
use crate::common::{
    ISSUE_OBJECT, add_descriptor_freshness, column_json, dump_areas, expand_criterion, flag,
    indexed_xml, object_list_hint, object_row, object_value, other_descriptors, parse_issues,
    parse_issues_json, request_budget, similar_object_names, string_items, take_descriptor_paths,
};
use crate::externals::{canonical_object_name, external_namesakes, note_namesakes};
use crate::json::{
    MAX_DEPTH, array_of, bool_of, count, get_mut, object, set, str_of, text, text_or_null, texts,
    usize_of,
};
use crate::names::normalize_object_ref;
use crate::pages;
use crate::xml_details::{
    add_table_labels, add_xml_details, fields_without_xml, is_fully_described,
};
use crate::{BslRepo, is_in_set};
use ci_json::Json;
use ci_tools::Limits;
use ci_tools::page::requested_offset;
use ci_tools::page::span;

const TOOL: &str = "get_object_structure";
const NAME_LIKE_CAP: usize = 50;

/// Что просили вернуть у каждого объекта.
struct Request {
    sections: Vec<String>,
    names_only: bool,
    include_xml: bool,
}

pub fn run(repo: &BslRepo, args: &Json, limits: &Limits) -> Json {
    let mut sections = Vec::new();
    for section in string_items(args, "sections") {
        sections.push(section.to_string());
    }
    let request = Request {
        sections,
        names_only: flag(args, "names_only", false),
        include_xml: flag(args, "include_xml", false),
    };
    let budget = request_budget(args, limits);
    // Список имён `limit` не слушается, кроме вызова по набору репозиториев.
    let limit = usize_of(args, "limit");
    let most = if is_in_set(args) { limit } else { None };
    let offset = requested_offset(args);
    let mut value = if let Some(name_like) = not_blank(args, "name_like") {
        let meta_type = not_blank(args, "meta_type");
        by_criterion(repo, &request, name_like, meta_type, offset, limit)
    } else if let Some(Json::Array(names)) = args.get("full_names") {
        by_names(repo, &request, names, most)
    } else if let Some(name) = object_value(args, "full_name") {
        let mut areas = None;
        resolve(repo, &request, &mut areas, name, offset, budget.applied)
    } else {
        object(vec![(
            "error",
            text(
                "missing parameter: передайте 'full_name' — полное имя вида '<MetaType>.<Name>' (строка)",
            ),
        )])
    };
    let paths = take_descriptor_paths(&mut value);
    if value.get("results").is_some() {
        finish_search(args, value, paths, &budget)
    } else {
        finish_single(repo, args, &request, value, paths, &budget)
    }
}

fn not_blank<'a>(args: &'a Json, key: &str) -> Option<&'a str> {
    match str_of(args, key) {
        Some(value) if !value.trim().is_empty() => Some(value),
        _ => None,
    }
}

// ── Выбор объектов ────────────────────────────────────────────────────────

fn by_criterion(
    repo: &BslRepo,
    request: &Request,
    name_like: &str,
    meta_type: Option<&str>,
    offset: usize,
    limit: Option<usize>,
) -> Json {
    let cap = ci_proved::bound_size(limit.unwrap_or(NAME_LIKE_CAP), 1, NAME_LIKE_CAP);
    let (found, truncated) = expand_criterion(repo.data, name_like, meta_type, offset, cap);
    if found.is_empty() {
        let hint = match object_list_hint(repo) {
            Some(hint) => hint.to_string(),
            None => {
                let kind = match meta_type {
                    Some(kind) => format!(", meta_type='{kind}'"),
                    None => String::new(),
                };
                format!(
                    "Критерий name_like='{name_like}'{kind} не нашёл объектов. Совпадение ищется \
                     внутри имени ИЛИ синонима (и его подписей на других языках) без учёта \
                     регистра (кириллица тоже); \
                     '%' — любая последовательность, '_' — один символ, остальные \
                     символы буквальны. Проверь подстроку/тип или используй \
                     search_terms для поиска по теме."
                )
            }
        };
        return object(vec![
            ("matched", count(0)),
            ("results", Json::Array(Vec::new())),
            ("truncated", Json::Bool(truncated)),
            ("complete", Json::Bool(!truncated)),
            ("hint", Json::String(hint)),
        ]);
    }
    let mut areas = None;
    let mut results = Vec::new();
    for (full_name, matched) in &found {
        let mut value = resolve(repo, request, &mut areas, full_name.as_str(), 0, 0);
        set(&mut value, "matched_by", texts(&matched.tokens()));
        results.push(value);
    }
    object(vec![
        ("matched", count(found.len())),
        ("truncated", Json::Bool(truncated)),
        ("results", Json::Array(results)),
    ])
}

fn by_names(repo: &BslRepo, request: &Request, names: &[Json], most: Option<usize>) -> Json {
    let mut areas = None;
    let mut results = Vec::new();
    for name in names.iter().take(most.unwrap_or(names.len())) {
        results.push(match name.as_str() {
            Some(name) => resolve(repo, request, &mut areas, name, 0, 0),
            None => object(vec![(
                "error",
                text("full_names: каждый элемент должен быть строкой"),
            )]),
        });
    }
    let truncated = results.len() < names.len();
    let mut out = object(vec![("results", Json::Array(results))]);
    if most.is_some() {
        set(&mut out, "truncated", Json::Bool(truncated));
    }
    out
}

// ── Один объект ───────────────────────────────────────────────────────────

/// `areas` — области выгрузки: ищутся один раз на вызов и только если нужны.
fn resolve(
    repo: &BslRepo,
    request: &Request,
    areas: &mut Option<Vec<String>>,
    name: &str,
    offset: usize,
    budget: usize,
) -> Json {
    let mut value = metadata(repo, request, name);
    if value.get("did_you_mean").is_some() {
        if let Some(hint) = object_list_hint(repo) {
            set(&mut value, "hint", text(hint));
        }
        return value;
    }
    if (request.names_only && !request.include_xml) || value.get("error").is_some() {
        return value;
    }
    add_descriptor_freshness(repo, &mut value);
    let has_tables = match value.get("attributes") {
        Some(attributes) => !array_of(attributes, "tabular_sections").is_empty(),
        None => false,
    };
    if request.include_xml || has_tables {
        let result = add_details(repo, request, areas, &mut value, has_tables);
        if let (true, Err(error)) = (request.include_xml, result) {
            set(&mut value, "xml_warning", Json::String(error));
        }
    }
    page_section(repo, request, &mut value, offset, budget);
    value
}

fn metadata(repo: &BslRepo, request: &Request, name: &str) -> Json {
    let normalized = normalize_object_ref(name);
    let full_name = canonical_object_name(repo.data, normalized.as_str());
    let namesakes = external_namesakes(repo.data, normalized.as_str());
    let row = match object_row(repo.data, full_name.as_str()) {
        Some(row) => row,
        None => {
            let error = format!("object '{}' not found in repo '{}'", full_name, repo.alias);
            return object(vec![
                ("error", Json::String(error)),
                (
                    "did_you_mean",
                    texts(&similar_object_names(repo.data, full_name.as_str())),
                ),
                (
                    "hint",
                    text(
                        "Формат '<MetaType>.<Name>': MetaType англ. (Catalog/Document/AccumulationRegister/InformationRegister/ChartOfAccounts/…), Name — точное имя из конфигурации. Список объектов типа — через MCP 1c list_metadata_objects.",
                    ),
                ),
            ]);
        }
    };
    let mut value = object(vec![
        ("full_name", text(full_name.as_str())),
        ("meta_type", text(row.meta_type.as_str())),
        ("name", text(row.name.as_str())),
        ("synonym", text_or_null(&row.synonym)),
    ]);
    note_namesakes(&mut value, &namesakes);
    if request.names_only {
        return value;
    }
    let mut attributes = column_json(&row.attributes_json);
    let mut counts = Json::Object(Vec::new());
    if let Json::Object(fields) = &mut attributes {
        if !request.sections.is_empty() {
            fields.retain(|field: &(String, Json)| request.sections.contains(&field.0));
        }
        for (key, section) in fields.iter() {
            if let Json::Array(items) = section {
                set(&mut counts, key.as_str(), count(items.len()));
            }
        }
    }
    set(&mut value, "attributes", attributes);
    set(&mut value, "counts", counts);
    let broken = parse_issues(repo.data, ISSUE_OBJECT, Some(full_name.as_str()));
    if !broken.is_empty() {
        set(
            &mut value,
            "parse_incomplete",
            parse_issues_json(&broken, None),
        );
    }
    value
}

fn add_copy(
    request: &Request,
    value: &mut Json,
    content: &str,
    has_tables: bool,
) -> Result<(), String> {
    if has_tables {
        add_table_labels(content, value, request.include_xml)?;
    }
    if request.include_xml {
        add_xml_details(content, value, &request.sections)?;
    }
    Ok(())
}

/// Дополнить структуру подписями и типами из основного описания, а чего в нём нет —
/// из копий объекта в расширениях.
fn add_details(
    repo: &BslRepo,
    request: &Request,
    areas: &mut Option<Vec<String>>,
    value: &mut Json,
    has_tables: bool,
) -> Result<(), String> {
    let mut primary = None;
    if let Some(freshness) = value.get("descriptor_freshness") {
        if let Some(path) = str_of(freshness, "path") {
            if path.ends_with(".xml") {
                primary = Some(path.to_string());
            }
        }
    }
    let missing = "no unique indexed Designer XML descriptor";
    let primary = match primary {
        Some(primary) => primary,
        None => return Err(missing.to_string()),
    };
    let content = match indexed_xml(repo, primary.as_str()) {
        Some(content) => content,
        None => return Err(missing.to_string()),
    };
    add_copy(request, value, content.as_str(), has_tables)?;
    if is_fully_described(value, request.include_xml) {
        return Ok(());
    }
    if areas.is_none() {
        *areas = Some(dump_areas(repo));
    }
    let known: &[String] = match areas {
        Some(areas) => areas.as_slice(),
        None => &[],
    };
    let mut used = Vec::new();
    for path in other_descriptors(repo, known, primary.as_str()) {
        if is_fully_described(value, request.include_xml) {
            break;
        }
        if let Some(content) = indexed_xml(repo, path.as_str()) {
            if add_copy(request, value, content.as_str(), has_tables).is_ok() {
                used.push(path);
            }
        }
    }
    if !used.is_empty() {
        if let Some(freshness) = get_mut(value, "descriptor_freshness") {
            set(freshness, "other_paths", texts(&used));
        }
    }
    if request.include_xml {
        let missing = fields_without_xml(value);
        if !missing.is_empty() {
            return Err(format!("no XML details for fields: {}", missing.join(", ")));
        }
    }
    Ok(())
}

/// Страница единственной запрошенной секции.
fn page_section(repo: &BslRepo, request: &Request, value: &mut Json, offset: usize, budget: usize) {
    if request.sections.len() != 1 {
        return;
    }
    let key = request.sections[0].as_str();
    let page = match get_mut(value, "attributes") {
        Some(attributes) => match get_mut(attributes, key) {
            Some(Json::Array(items)) => {
                let mut page = page_by_bytes(std::mem::take(items), offset, budget);
                *items = std::mem::take(&mut page.items);
                page
            }
            _ => return,
        },
        None => return,
    };
    page.annotate(value, key);
    if page.has_more || offset > 0 {
        let next = page.next_offset();
        let block = pages::block(offset, page.shown, Some(page.total), next, pages::no_pin());
        set(value, "page", block);
    }
    let next = match page.next_offset() {
        Some(next) => next,
        None => return,
    };
    let full_name = str_of(value, "full_name").unwrap_or("").to_string();
    let mut params = vec![
        ("repo", text(repo.alias)),
        ("full_name", Json::String(full_name)),
        ("sections", Json::Array(vec![text(key)])),
        ("offset", count(next)),
    ];
    if request.include_xml {
        params.push(("include_xml", Json::Bool(true)));
    }
    let hint = format!(
        "Показано {} из {}. Следующая страница — 1 вызов:\n{}",
        page.shown,
        page.total,
        next_call_hint(TOOL, &params)
    );
    set(value, "hint", Json::String(hint));
}

// ── Ответ ─────────────────────────────────────────────────────────────────

fn joined(paths: Vec<Vec<String>>) -> Vec<String> {
    let mut out = Vec::new();
    for mut group in paths {
        out.append(&mut group);
    }
    out
}

/// Страница списка объектов: по критерию — следующие объекты, по списку имён — те имена,
/// что не поместились.
fn search_page(args: &Json, result: &Json, shown: usize) -> Option<Json> {
    if let Some(Json::Array(names)) = args.get("full_names") {
        if shown == 0 || !span(names.len(), 0, shown).has_more {
            return None;
        }
        let rest = Json::Array(names[shown..].to_vec());
        return Some(object(vec![
            ("offset", count(0)),
            ("shown", count(shown)),
            ("total", count(names.len())),
            ("has_more", Json::Bool(true)),
            ("pin", object(vec![("full_names", rest)])),
        ]));
    }
    let offset = requested_offset(args);
    let matched = usize_of(result, "matched").unwrap_or(0);
    let is_cut = bool_of(result, "truncated") == Some(true);
    let has_more = shown > 0 && (span(matched, 0, shown).has_more || is_cut);
    if !has_more && offset == 0 {
        return None;
    }
    let next = if has_more { Some(offset + shown) } else { None };
    Some(pages::block(offset, shown, None, next, pages::no_pin()))
}

fn finish_search(
    args: &Json,
    mut value: Json,
    mut paths: Vec<Vec<String>>,
    budget: &RequestBudget,
) -> Json {
    let shrink = shrink_search_results(&mut value, budget.applied);
    let shown = array_of(&value, "results").len();
    paths.truncate(shown);
    if let Some(page) = search_page(args, &value, shown) {
        set(&mut value, "page", page);
    }
    let mut out = wrap_structural(value, joined(paths), false);
    if shrink.sections_omitted {
        set(&mut out, "response_sections_omitted", Json::Bool(true));
    }
    if shrink.results_shortened {
        set(&mut out, "response_results_shortened", Json::Bool(true));
    }
    if shrink.any() {
        set(
            &mut out,
            "response_shrink_hint",
            Json::String(shrink_hint(&shrink, budget)),
        );
    }
    if shrink.any() || budget.requested.is_some() {
        set(&mut out, "response_budget_applied", count(budget.applied));
    }
    out
}

fn finish_single(
    repo: &BslRepo,
    args: &Json,
    request: &Request,
    mut value: Json,
    paths: Vec<Vec<String>>,
    budget: &RequestBudget,
) -> Json {
    let omitted = omit_oversize_sections(&mut value, budget.applied);
    let sections = omitted_section_names(&value);
    let mut out = wrap_structural(value, joined(paths), omitted);
    if let (Some(section), Some(name)) = (sections.first(), object_value(args, "full_name")) {
        let mut params = vec![
            ("repo", text(repo.alias)),
            ("full_name", text(name)),
            ("sections", Json::Array(vec![text(section.as_str())])),
        ];
        if request.include_xml {
            params.push(("include_xml", Json::Bool(true)));
        }
        let hint = format!(
            "Секции опущены целиком (рядом `<секция>_omitted` + `<секция>_count`): {}. \
             Любая из них доступна ПОЛНОСТЬЮ — запросите её отдельно, при большом \
             объёме придёт страницами (в ответе `<секция>_shown`/`<секция>_total` \
             и вызов следующей страницы). Например — 1 вызов:\n{}",
            sections.join(", "),
            next_call_hint(TOOL, &params)
        );
        set(
            &mut out,
            "response_sections_omitted_hint",
            Json::String(hint),
        );
    }
    if budget.requested.is_some() {
        set(&mut out, "response_budget_applied", count(budget.applied));
    }
    out
}

fn omitted_within(value: &Json, out: &mut Vec<(String, usize)>, depth: usize) {
    let fields = match value {
        Json::Object(fields) if depth > 0 => fields,
        _ => return,
    };
    for (key, item) in fields {
        if item.as_bool() == Some(true) {
            if let Some(section) = key.strip_suffix("_omitted") {
                let size = usize_of(value, format!("{section}_count").as_str()).unwrap_or(0);
                out.push((section.to_string(), size));
                continue;
            }
        }
        omitted_within(item, out, depth - 1);
    }
}

/// Имена опущенных секций, самая крупная первой.
pub fn omitted_section_names(value: &Json) -> Vec<String> {
    let mut found = Vec::new();
    omitted_within(value, &mut found, MAX_DEPTH);
    found.sort_by(|a, b| match b.1.cmp(&a.1) {
        std::cmp::Ordering::Equal => a.0.as_bytes().cmp(b.0.as_bytes()),
        other => other,
    });
    let mut out = Vec::new();
    for (section, _) in found {
        out.push(section);
    }
    out
}

fn kilobytes(bytes: usize) -> usize {
    (bytes + 512) / 1024
}

/// Подсказка при ужатом ответе-поиске: сколько весил полный ответ и что делать.
pub fn shrink_hint(shrink: &SearchShrink, budget: &RequestBudget) -> String {
    let hard = budget.hard;
    let suggested = (shrink.full_bytes / 1000 + 2) * 1000;
    let mut out = format!(
        "Ответ ужат под бюджет: полный ответ ≈{} КБ ({} байт) при бюджете {} КБ ({} байт). \
         Опознание объектов (full_name/meta_type/name/synonym) сохранено полностью — \
         работай по нему. ",
        kilobytes(shrink.full_bytes),
        shrink.full_bytes,
        kilobytes(budget.applied),
        budget.applied
    );
    if shrink.sections_omitted {
        out.push_str(
            "Тяжёлые секции внутри элементов опущены — рядом `<секция>_omitted` + \
             `<секция>_count`. ",
        );
    }
    if shrink.results_shortened {
        out.push_str(
            format!(
                "Отдано {} элементов из {} (`results_shown` / `results_total`). ",
                shrink.results_shown, shrink.results_total
            )
            .as_str(),
        );
    }
    if budget.clamped {
        out.push_str(
            format!(
                "Запрошенный `max_response_bytes`={} зажат до потолка сервера {}. ",
                budget.requested.unwrap_or(0),
                hard
            )
            .as_str(),
        );
    }
    if suggested <= hard {
        out.push_str(
            format!(
                "Нужны полные секции — повтори ТОТ ЖЕ вызов с `max_response_bytes={suggested}` \
                 (потолок сервера {hard}). "
            )
            .as_str(),
        );
    } else {
        out.push_str(
            format!("Полный ответ не влезает даже в потолок сервера ({hard} байт) — сузь набор. ")
                .as_str(),
        );
    }
    out.push_str(
        "Нужны только имена — повтори с `names_only=true` (самый дешёвый режим). \
         Нужен ОДИН объект из списка — вызови с его `full_name`. \
         Сузить набор — `name_like` поточнее и/или `meta_type`.",
    );
    out
}

/// Ошибка вызова в обычной обёртке.
pub fn failure(message: &str) -> Json {
    wrap_error(object(vec![("error", text(message))]))
}
