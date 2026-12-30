//! `find_references` — всё, что ссылается на объект: реквизиты и состав других
//! объектов, обращения в коде, права ролей. Общий режим — счётчики и примеры, режим
//! `section` — одна секция страницами.

use crate::BslRepo;
use crate::cap::{
    Page, next_call_hint, page_by_bytes, wrap_error, wrap_structural, wrap_with_meta,
};
use crate::common::{
    mark_object_found, object_value, request_budget, resolve_object, warn_collapsed_refs,
};
use crate::json::{count, name_or_null, object, set, str_of, text, usize_of};
use crate::names::{by_bytes, normalize_object_ref};
use crate::pages;
use ci_bsl_base::{CodeUsage, DataLink, RoleRight};
use ci_bsl_store::Tables;
use ci_json::Json;
use ci_tools::Limits;
use ci_tools::page::span;
use std::cmp::Ordering;
use std::collections::BTreeMap;

const DEFAULT_LIMIT: i64 = 20;
const MAX_LIMIT: i64 = 200;
/// Сколько строк взвешивать под одну страницу.
const PAGE_ROWS: usize = 2_000;

// ── Ссылки из метаданных ──────────────────────────────────────────────────

/// Ссылается ли связь на объект с ключом `key` либо, когда объект `owner` есть в
/// перечне, на его член (`Document.X.Attribute.Y`). Ссылки объекта на свои же члены
/// не считаются.
fn is_reference(link: &DataLink, key: &str, owner: Option<&str>) -> bool {
    let rest = match link.to_object_key.strip_prefix(key) {
        Some(rest) => rest,
        None => return false,
    };
    if rest.is_empty() {
        return true;
    }
    match owner {
        Some(owner) => rest.starts_with('.') && link.from_object != owner,
        None => false,
    }
}

/// Сначала ссылки на сам объект, затем на члены; внутри — по виду и источнику.
fn data_refs<'a>(data: &'a Tables, key: &str, owner: Option<&str>) -> Vec<&'a DataLink> {
    let mut out: Vec<&DataLink> = Vec::new();
    for link in data.data_links() {
        if is_reference(link, key, owner) {
            out.push(link);
        }
    }
    out.sort_by(|a, b| {
        let members = (a.to_object_key != key).cmp(&(b.to_object_key != key));
        members
            .then(by_bytes(a.link_kind.as_str(), b.link_kind.as_str()))
            .then(by_bytes(a.from_object.as_str(), b.from_object.as_str()))
            .then(by_bytes(a.to_object_key.as_str(), b.to_object_key.as_str()))
    });
    out
}

fn data_ref_json(link: &DataLink, key: &str) -> Json {
    let mut out = object(vec![
        ("from_object", text(link.from_object.as_str())),
        ("from_path", text(link.from_path.as_str())),
        ("link_kind", text(link.link_kind.as_str())),
    ]);
    if link.to_object_key != key {
        set(&mut out, "to_object", text(link.to_object.as_str()));
    }
    out
}

// ── Обращения в коде ──────────────────────────────────────────────────────

/// Обобщённые виды уступают место на одной строке кода более точным.
fn site_rank(usage: &CodeUsage) -> usize {
    match usage.usage_kind.as_str() {
        "manager" | "picture" | "full_name_via_literal" => 1,
        _ => 0,
    }
}

fn by_member(a: &CodeUsage, b: &CodeUsage) -> Ordering {
    match (&a.member_path, &b.member_path) {
        (Some(a), Some(b)) => by_bytes(a.as_str(), b.as_str()),
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
    }
}

fn by_site(a: &CodeUsage, b: &CodeUsage) -> Ordering {
    by_bytes(a.file_path.as_str(), b.file_path.as_str()).then(a.line.cmp(&b.line))
}

/// Обращения по виду, файлу и строке; признак — это обращение представляет свою
/// строку кода в выдаче.
fn code_usages<'a>(data: &'a Tables, key: &str) -> Vec<(&'a CodeUsage, bool)> {
    let mut rows: Vec<(&CodeUsage, bool)> = Vec::new();
    for usage in data.code_usages() {
        if usage.object_ref_key == key {
            rows.push((usage, false));
        }
    }
    rows.sort_by(|a, b| {
        by_site(a.0, b.0)
            .then(site_rank(a.0).cmp(&site_rank(b.0)))
            .then(by_bytes(a.0.usage_kind.as_str(), b.0.usage_kind.as_str()))
            .then(by_member(a.0, b.0))
    });
    let mut at = 0;
    while at < rows.len() {
        rows[at].1 = at == 0 || by_site(rows[at - 1].0, rows[at].0) != Ordering::Equal;
        at += 1;
    }
    rows.sort_by(|a, b| {
        by_bytes(a.0.usage_kind.as_str(), b.0.usage_kind.as_str())
            .then(by_site(a.0, b.0))
            .then(by_member(a.0, b.0))
    });
    rows
}

fn code_usage_json(usage: &CodeUsage) -> Json {
    object(vec![
        ("file_path", text(usage.file_path.as_str())),
        ("line", count(usage.line)),
        ("usage_kind", text(usage.usage_kind.as_str())),
        ("member_path", name_or_null(&usage.member_path)),
    ])
}

// ── Права ролей ───────────────────────────────────────────────────────────

fn role_rights<'a>(data: &'a Tables, key: &str) -> Vec<&'a RoleRight> {
    let mut out: Vec<&RoleRight> = Vec::new();
    for right in data.role_rights() {
        if right.object_name_key == key {
            out.push(right);
        }
    }
    out.sort_by(|a, b| {
        by_bytes(a.role_name.as_str(), b.role_name.as_str())
            .then(by_bytes(a.right_name.as_str(), b.right_name.as_str()))
    });
    out
}

fn role_right_json(right: &RoleRight) -> Json {
    object(vec![
        ("role_name", text(right.role_name.as_str())),
        ("right_name", text(right.right_name.as_str())),
    ])
}

// ── Общий режим ───────────────────────────────────────────────────────────

/// Счётчики по видам: ключи по возрастанию.
fn tally(kinds: Vec<&str>) -> Json {
    let mut totals: BTreeMap<&str, usize> = BTreeMap::new();
    for kind in kinds {
        *totals.entry(kind).or_insert(0) += 1;
    }
    let mut out = Vec::new();
    for (kind, total) in totals {
        out.push((kind, count(total)));
    }
    object(out)
}

fn data_refs_section(data: &Tables, key: &str, owner: Option<&str>, limit: usize) -> Json {
    let links = data_refs(data, key, owner);
    let mut kinds = Vec::new();
    let mut sample = Vec::new();
    for link in &links {
        kinds.push(link.link_kind.as_str());
        if sample.len() < limit {
            sample.push(data_ref_json(link, key));
        }
    }
    object(vec![
        ("total", count(links.len())),
        ("by_link_kind", tally(kinds)),
        ("sample", Json::Array(sample)),
    ])
}

fn code_usages_section(data: &Tables, key: &str, limit: usize) -> Json {
    let rows = code_usages(data, key);
    let mut kinds = Vec::new();
    let mut sample = Vec::new();
    for (usage, is_shown) in &rows {
        kinds.push(usage.usage_kind.as_str());
        if *is_shown && sample.len() < limit {
            sample.push(code_usage_json(usage));
        }
    }
    object(vec![
        ("total", count(rows.len())),
        ("by_usage_kind", tally(kinds)),
        ("sample", Json::Array(sample)),
    ])
}

fn role_rights_section(data: &Tables, key: &str, limit: usize) -> Json {
    let rights = role_rights(data, key);
    let mut roles = 0;
    let mut last = None;
    let mut sample = Vec::new();
    for right in &rights {
        if last != Some(right.role_name.as_str()) {
            roles += 1;
            last = Some(right.role_name.as_str());
        }
        if sample.len() < limit {
            sample.push(role_right_json(right));
        }
    }
    object(vec![
        ("total", count(rights.len())),
        ("roles", count(roles)),
        ("sample", Json::Array(sample)),
    ])
}

fn is_empty_section(section: &Json) -> bool {
    usize_of(section, "total") == Some(0)
}

// ── Одна секция страницами ────────────────────────────────────────────────

/// Страница набора и смещение следующего вызова.
fn page_from(
    items: Vec<Json>,
    offset: usize,
    total: usize,
    budget: usize,
) -> (Page, Option<usize>) {
    let mut page = page_by_bytes(items, 0, budget);
    page.offset = offset;
    page.total = total;
    page.has_more = span(total, offset, page.shown).has_more;
    let next = page.next_offset();
    (page, next)
}

/// Строки кода не повторяются, а смещение считает все обращения: иначе обход со
/// следующей страницы пропустил бы или повторил строки.
fn code_page(data: &Tables, key: &str, offset: usize, budget: usize) -> (Page, Option<usize>) {
    let rows = code_usages(data, key);
    let mut items = Vec::new();
    let mut positions = Vec::new();
    let mut position = 0;
    for (usage, is_shown) in &rows {
        position += 1;
        if *is_shown && position > offset && items.len() < PAGE_ROWS {
            items.push(code_usage_json(usage));
            positions.push(position);
        }
    }
    let mut page = page_by_bytes(items, 0, budget);
    let last = if page.shown == 0 {
        None
    } else {
        positions.get(page.shown - 1).copied()
    };
    page.offset = offset;
    page.total = rows.len();
    // Страница покрывает обращения от `offset` до `last`; без показанных строк — до конца.
    let upto = last.unwrap_or(page.total).max(offset);
    let window = span(page.total, offset, upto - offset);
    page.has_more = window.has_more;
    let next = if page.has_more { Some(window.to) } else { None };
    (page, next)
}

fn section_page(
    data: &Tables,
    key: &str,
    owner: Option<&str>,
    section: &str,
    offset: usize,
    budget: usize,
) -> Option<(Page, Option<usize>)> {
    let mut items = Vec::new();
    let total = match section {
        "code_usages" => return Some(code_page(data, key, offset, budget)),
        "data_refs" => {
            let links = data_refs(data, key, owner);
            let window = span(links.len(), offset, PAGE_ROWS);
            for link in &links[window.from..window.to] {
                items.push(data_ref_json(link, key));
            }
            links.len()
        }
        "role_rights" => {
            let rights = role_rights(data, key);
            let window = span(rights.len(), offset, PAGE_ROWS);
            for right in &rights[window.from..window.to] {
                items.push(role_right_json(right));
            }
            rights.len()
        }
        _ => return None,
    };
    Some(page_from(items, offset, total, budget))
}

fn has_any_reference(data: &Tables, key: &str) -> bool {
    for link in data.data_links() {
        if link.to_object_key == key {
            return true;
        }
    }
    for usage in data.code_usages() {
        if usage.object_ref_key == key {
            return true;
        }
    }
    for right in data.role_rights() {
        if right.object_name_key == key {
            return true;
        }
    }
    false
}

pub fn run(repo: &BslRepo, args: &Json, limits: &Limits) -> Json {
    let data = repo.data;
    let asked = match object_value(args, "object") {
        Some(asked) => normalize_object_ref(asked),
        None => {
            let message = text("missing required parameter 'object' (string)");
            return wrap_error(object(vec![("error", message)]));
        }
    };
    let limit = match args.get("limit") {
        Some(limit) => {
            ci_proved::bound(limit.as_i64().unwrap_or(DEFAULT_LIMIT), 1, MAX_LIMIT) as usize
        }
        None => DEFAULT_LIMIT as usize,
    };
    let key = asked.to_lowercase();
    let (name, found) = resolve_object(data, asked.as_str());
    // Члены ищутся только у объекта из перечня: имя вида `Document` собрало бы
    // ссылки на все документы.
    let owner = if found { Some(name.as_str()) } else { None };
    let is_real = !name.starts_with('*');

    let section = match str_of(args, "section") {
        Some(section) => section,
        None => {
            let links = data_refs_section(data, key.as_str(), owner, limit);
            let usages = code_usages_section(data, key.as_str(), limit);
            let rights = role_rights_section(data, key.as_str(), limit);
            let is_empty =
                is_empty_section(&links) && is_empty_section(&usages) && is_empty_section(&rights);
            let mut out = object(vec![
                ("object", text(name.as_str())),
                ("data_refs", links),
                ("code_usages", usages),
                ("role_rights", rights),
            ]);
            if let Some(hint) = mark_object_found(data, &mut out, name.as_str(), found, is_empty) {
                set(&mut out, "hint", Json::String(hint));
            }
            if is_real {
                warn_collapsed_refs(data, &mut out);
            }
            return wrap_with_meta("find_references", out, Vec::new(), limits);
        }
    };

    let offset = usize_of(args, "offset").unwrap_or(0);
    let budget = request_budget(args, limits).applied;
    let (mut page, next) = match section_page(data, key.as_str(), owner, section, offset, budget) {
        Some(found) => found,
        None => {
            return wrap_error(object(vec![
                (
                    "error",
                    Json::String(format!("unknown section '{section}'")),
                ),
                (
                    "hint",
                    text("Допустимые значения: data_refs, code_usages, role_rights."),
                ),
            ]));
        }
    };
    let items = std::mem::take(&mut page.items);
    let mut out = object(vec![
        ("object", text(name.as_str())),
        ("section", text(section)),
        ("items", Json::Array(items)),
    ]);
    // У подчинённого объекта ссылки бывают только в правах ролей, поэтому пустая
    // секция ещё не значит, что имя неверное.
    let is_empty = page.total == 0 && !found && !has_any_reference(data, key.as_str());
    if let Some(hint) = mark_object_found(data, &mut out, name.as_str(), found, is_empty) {
        set(&mut out, "hint", Json::String(hint));
    }
    page.annotate(&mut out, "items");
    if next.is_some() || offset > 0 {
        // Обращения считаются строками индекса, а показаны местами в коде: на одно место
        // бывает несколько строк.
        let total = if section == "code_usages" {
            None
        } else {
            Some(page.total)
        };
        let block = pages::block(offset, page.shown, total, next, pages::no_pin());
        set(&mut out, "page", block);
    }
    if let Some(next) = next {
        let call = next_call_hint(
            "find_references",
            &[
                ("repo", text(repo.alias)),
                ("object", text(name.as_str())),
                ("section", text(section)),
                ("offset", count(next)),
            ],
        );
        let hint = format!(
            "Показано {} из {}. Следующая страница — 1 вызов:\n{call}",
            page.shown, page.total
        );
        set(&mut out, "hint", Json::String(hint));
    }
    if section == "data_refs" && is_real {
        warn_collapsed_refs(data, &mut out);
    }
    // Страница уже набрана по размеру. Общий предел срезал бы её ещё раз, а продолжение
    // считается по строкам индекса: места на стыке страниц повторялись бы.
    wrap_structural(out, Vec::new(), false)
}
