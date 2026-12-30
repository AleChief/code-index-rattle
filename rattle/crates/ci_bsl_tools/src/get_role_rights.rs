//! `get_role_rights` — роли с правами на объект и состав прав роли.

use crate::BslRepo;
use crate::cap::{wrap_error, wrap_with_meta};
use crate::common::{
    ISSUE_RIGHTS, column_json, object_list_hint, object_row, parse_issues, parse_issues_json,
    resolve_object_name, similar_object_names,
};
use crate::get_object_structure::failure;
use crate::json::{array_of, count, object, set, str_of, text, texts};
use crate::names::{by_bytes, canonical_meta_type, english_kind, name_key, normalize_object_ref};
use crate::pages;
use ci_bsl_base::RoleRightsFlags;
use ci_bsl_store::Tables;
use ci_json::Json;
use ci_tools::Limits;
use ci_tools::page::requested_offset;
use ci_tools::page::span;
use std::cmp::Ordering;

const TOOL: &str = "get_role_rights";
/// Предел строк прав и подробностей.
const CAP: usize = 4000;
const DEFAULT_PAGE_SIZE: usize = 50;
const MAX_PAGE_SIZE: i64 = 100;
/// Сколько ролей с неполным разбором прав показывать в ответе по объекту.
const PARSE_ISSUES_SHOWN: usize = 20;

const OBJECT_TYPES: [(&str, &str); 15] = [
    ("Конфигурация", "Configuration"),
    ("ОбщаяКоманда", "CommonCommand"),
    ("Подсистема", "Subsystem"),
    ("ОбщаяФорма", "CommonForm"),
    ("ОбщийРеквизит", "CommonAttribute"),
    ("РегламентноеЗадание", "ScheduledJob"),
    ("ПараметрСеанса", "SessionParameter"),
    ("HTTPСервис", "HTTPService"),
    ("ВебСервис", "WebService"),
    ("WebСервис", "WebService"),
    ("ОбщийМодуль", "CommonModule"),
    ("ОпределяемыйТип", "DefinedType"),
    ("Роль", "Role"),
    ("Форма", "Form"),
    ("Команда", "Command"),
];

const CHILD_KINDS: [(&str, &str); 8] = [
    ("Реквизит", "Attribute"),
    ("СтандартныйРеквизит", "StandardAttribute"),
    ("ТабличнаяЧасть", "TabularSection"),
    ("Измерение", "Dimension"),
    ("Ресурс", "Resource"),
    ("Операция", "Operation"),
    ("ШаблонURL", "URLTemplate"),
    ("Метод", "Method"),
];

fn english_name(
    table: &'static [(&'static str, &'static str)],
    word: &str,
) -> Option<&'static str> {
    let folded = word.to_lowercase();
    for (russian, english) in table {
        if russian.to_lowercase() == folded || english.eq_ignore_ascii_case(word) {
            return Some(*english);
        }
    }
    None
}

fn object_type(prefix: &str) -> Option<&'static str> {
    match canonical_meta_type(prefix) {
        Some(known) => Some(known),
        None => english_name(&OBJECT_TYPES, prefix),
    }
}

/// `Реквизит` → `Attribute`, `Команда` → `Command`.
fn child_kind(kind: &str) -> Option<&'static str> {
    match english_name(&CHILD_KINDS, kind) {
        Some(known) => Some(known),
        None => object_type(kind),
    }
}

// ── Аргументы ─────────────────────────────────────────────────────────────

/// Объект — строго по имени ключа: рядом может стоять имя роли.
pub fn object_arg(args: &Json) -> Option<String> {
    let mut found = None;
    for key in ["object", "object_name", "full_name", "name"] {
        if let Some(value) = str_of(args, key) {
            found = Some(value.trim());
            break;
        }
    }
    let name = match found {
        Some(name) if !name.is_empty() => normalize_object_ref(name),
        _ => return None,
    };
    let mut parts = Vec::new();
    let mut at = 0;
    for part in name.split('.') {
        // Имена чередуются с видами подчинённых: `Catalog.X.TabularSection.Y`.
        let kind = if at == 0 {
            object_type(part)
        } else if at % 2 == 0 {
            child_kind(part)
        } else {
            None
        };
        parts.push(kind.unwrap_or(part));
        at += 1;
    }
    Some(parts.join("."))
}

/// Имя роли; префикс `Role.` / `Роль.` необязателен.
pub fn role_arg(args: &Json) -> Option<String> {
    let name = match str_of(args, "role") {
        Some(name) if !name.trim().is_empty() => name.trim(),
        _ => return None,
    };
    if let Some((prefix, rest)) = name.split_once('.') {
        if english_kind(prefix) == Some("Role") {
            return Some(rest.to_string());
        }
    }
    Some(name.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RolePage {
    pub limit: usize,
    pub offset: usize,
}

pub fn role_page_args(args: &Json, by_role: bool) -> Result<Option<RolePage>, &'static str> {
    // Клиент присылает `null` вместо отсутствующего параметра.
    let given = |name: &str| match args.get(name) {
        Some(Json::Null) | None => None,
        value => value,
    };
    let limit = given("limit");
    let offset = given("offset");
    if limit.is_none() && offset.is_none() {
        return Ok(None);
    }
    if !by_role {
        // По объекту листается список ролей, размер страницы у него постоянный.
        return if limit.is_some() {
            Err("Параметр limit применяется только при запросе по role.")
        } else {
            Ok(None)
        };
    }
    let mut page = RolePage {
        limit: DEFAULT_PAGE_SIZE,
        offset: 0,
    };
    if let Some(limit) = limit {
        page.limit = match limit.as_i64() {
            Some(value) if value >= 1 && value <= MAX_PAGE_SIZE => {
                usize::try_from(value).unwrap_or(DEFAULT_PAGE_SIZE)
            }
            _ => return Err("limit должен быть целым числом от 1 до 100."),
        };
    }
    if let Some(offset) = offset {
        page.offset = match crate::json::as_usize(offset) {
            Some(value) => value,
            None => return Err("offset должен быть неотрицательным целым числом."),
        };
    }
    Ok(Some(page))
}

// ── Строки прав ───────────────────────────────────────────────────────────

/// Имя (роль или объект) и его права по порядку.
type Rights = Vec<(String, Vec<String>)>;

fn compare_pairs(a: &(&str, &str), b: &(&str, &str)) -> Ordering {
    match by_bytes(a.0, b.0) {
        Ordering::Equal => by_bytes(a.1, b.1),
        other => other,
    }
}

/// Собрать отсортированные пары в «имя → права».
fn group(rows: &[(&str, &str)]) -> Rights {
    let mut out: Rights = Vec::new();
    for (name, right) in rows {
        let same = match out.last() {
            Some((last, _)) => last == name,
            None => false,
        };
        if !same {
            out.push((name.to_string(), Vec::new()));
        }
        if let Some((_, rights)) = out.last_mut() {
            rights.push(right.to_string());
        }
    }
    out
}

fn rights_of<'a>(rights: &'a Rights, name: &str) -> Option<&'a Vec<String>> {
    match rights.binary_search_by(|item: &(String, Vec<String>)| by_bytes(item.0.as_str(), name)) {
        Ok(at) => Some(&rights[at].1),
        Err(_) => None,
    }
}

/// Подробности: права с ограничениями и явные запреты.
struct Details {
    restricted: Rights,
    denied: Rights,
    truncated: bool,
}

/// `rows` — имя, право и признак «разрешено».
fn details(mut rows: Vec<(&str, &str, bool)>, distinct: bool) -> Details {
    rows.sort_by(|a, b| match compare_pairs(&(a.0, a.1), &(b.0, b.1)) {
        Ordering::Equal => a.2.cmp(&b.2),
        other => other,
    });
    if distinct {
        rows.dedup();
    }
    let truncated = ci_tools::page::shorten(&mut rows, CAP);
    let mut restricted = Vec::new();
    let mut denied = Vec::new();
    for (name, right, granted) in rows {
        if granted {
            restricted.push((name, right));
        } else {
            denied.push((name, right));
        }
    }
    Details {
        restricted: group(&restricted),
        denied: group(&denied),
        truncated,
    }
}

fn granted_json(key: &str, granted: &Rights, restricted: &Rights) -> Vec<Json> {
    let mut out = Vec::new();
    for (name, rights) in granted {
        let mut item = object(vec![(key, text(name.as_str())), ("rights", texts(rights))]);
        if let Some(limited) = rights_of(restricted, name.as_str()) {
            set(&mut item, "restricted_rights", texts(limited));
        }
        out.push(item);
    }
    out
}

fn denied_json(key: &str, denied: &Rights) -> Json {
    let mut out = Vec::new();
    for (name, rights) in denied {
        out.push(object(vec![
            (key, text(name.as_str())),
            ("rights", texts(rights)),
        ]));
    }
    Json::Array(out)
}

// ── По объекту ────────────────────────────────────────────────────────────

fn section_of(kind: &str) -> Option<&'static str> {
    match kind {
        "Attribute" => Some("attributes"),
        "AddressingAttribute" => Some("addressing_attributes"),
        "Dimension" => Some("dimensions"),
        "Resource" => Some("resources"),
        "TabularSection" => Some("tabular_sections"),
        "Command" => Some("commands"),
        _ => None,
    }
}

fn find_member<'a>(node: &'a Json, kind: &str, name: &str) -> Option<&'a Json> {
    let section = match section_of(kind) {
        Some(section) => section,
        None => return None,
    };
    let key = name_key(name);
    for item in array_of(node, section) {
        if let Some(found) = str_of(item, "name") {
            if name_key(found) == key {
                return Some(item);
            }
        }
    }
    None
}

/// Есть ли у владельца такой реквизит, табличная часть и подобное.
fn member_exists(data: &Tables, owner: &str, member: &[&str]) -> bool {
    let structure = match object_row(data, owner) {
        Some(row) => column_json(&row.attributes_json),
        None => return false,
    };
    match member {
        [kind, name] => find_member(&structure, kind, name).is_some(),
        ["TabularSection", table, "Attribute", name] => {
            match find_member(&structure, "TabularSection", table) {
                Some(table) => find_member(table, "Attribute", name).is_some(),
                None => false,
            }
        }
        _ => false,
    }
}

/// Объект запроса: имя из конфигурации и то, что известно о его владельце.
struct Target {
    name: String,
    key: String,
    resolved: bool,
    /// `None` — имя не подчинённое, иначе имя владельца и есть ли он.
    owner: Option<(String, bool)>,
    member_found: bool,
}

fn target(data: &Tables, asked: String) -> Target {
    let resolved = resolve_object_name(data, asked.as_str());
    let is_resolved = resolved.is_some();
    let name = resolved.unwrap_or(asked);
    let parts: Vec<&str> = name.split('.').collect();
    let mut owner = None;
    let mut member_found = false;
    if parts.len() > 2 {
        let full = parts[..2].join(".");
        let known = resolve_object_name(data, full.as_str());
        if let (Some(known), false) = (&known, is_resolved) {
            member_found = member_exists(data, known.as_str(), &parts[2..]);
        }
        owner = Some((full, known.is_some()));
    }
    let key = name.to_lowercase();
    Target {
        name,
        key,
        resolved: is_resolved,
        owner,
        member_found,
    }
}

fn unknown_type(prefix: &str) -> Json {
    let mut known = Vec::new();
    for (russian, english) in OBJECT_TYPES.iter() {
        known.push(Json::String(format!("{russian}/{english}")));
    }
    object(vec![
        (
            "error",
            Json::String(format!("Неизвестный тип объекта '{prefix}'")),
        ),
        (
            "hint",
            text(
                "Укажите тип и имя через точку. Основные типы: Catalog/Справочник, Document/Документ, Report/Отчет. Имя из индекса можно проверить через get_object_structure.",
            ),
        ),
        ("supported_prefix_examples", Json::Array(known)),
    ])
}

fn new_object_defaults(data: &Tables) -> (Vec<String>, bool) {
    let mut roles = Vec::new();
    for row in data.role_flags() {
        if row.set_for_new_objects {
            roles.push(row.role_name.clone());
        }
    }
    roles.sort_by(|a: &String, b: &String| by_bytes(a.as_str(), b.as_str()));
    let truncated = ci_tools::page::shorten(&mut roles, CAP);
    (roles, truncated)
}

/// Права ролей с роли номер `offset`; смещение считается ролями, чтобы страница не
/// разрезала права одной роли. `true` — показаны не все.
fn page_of_roles(rows: &mut Vec<(&str, &str)>, offset: usize) -> bool {
    let mut role = 0;
    let mut at = 0;
    while at < rows.len() {
        if at > 0 && rows[at].0 != rows[at - 1].0 {
            role += 1;
        }
        if role == offset {
            break;
        }
        at += 1;
    }
    rows.drain(..at);
    if rows.len() <= CAP {
        return false;
    }
    // Роль, чьи права оборвал предел, целиком придёт со следующей страницей.
    let cut = rows[CAP].0;
    let mut end = CAP;
    if rows[0].0 != cut {
        while end > 0 && rows[end - 1].0 == cut {
            end -= 1;
        }
    }
    rows.truncate(end);
    true
}

/// Роли с правами на объект. `Err` — готовый ответ об ошибке.
fn add_object(
    repo: &BslRepo,
    target: &Target,
    offset: usize,
    payload: &mut Json,
) -> Result<(), Json> {
    let data = repo.data;
    let mut rows = Vec::new();
    for row in data.role_rights() {
        if row.object_name_key == target.key {
            rows.push((row.role_name.as_str(), row.right_name.as_str()));
        }
    }
    rows.sort_by(compare_pairs);
    rows.dedup();
    let prefix = target.name.split('.').next().unwrap_or("");
    if rows.is_empty() && !target.resolved && object_type(prefix).is_none() {
        return Err(wrap_error(unknown_type(prefix)));
    }
    let has_rights = !rows.is_empty();
    let truncated = page_of_roles(&mut rows, offset);
    let mut detail_rows = Vec::new();
    for row in data.role_details() {
        if row.object_name_key == target.key {
            detail_rows.push((row.role_name.as_str(), row.right_name.as_str(), row.granted));
        }
    }
    let found = target.resolved || target.member_found || has_rights || !detail_rows.is_empty();
    let details = details(detail_rows, true);
    let roles = granted_json("role", &group(&rows), &details.restricted);
    let (defaults, defaults_cut) = new_object_defaults(data);
    set(payload, "object_found", Json::Bool(found));
    set(
        payload,
        "explicit_denials",
        denied_json("role", &details.denied),
    );
    if found {
        // К неизвестному имени настройки новых объектов не относятся.
        set(payload, "roles_with_new_object_defaults", texts(&defaults));
    }
    if details.truncated || defaults_cut {
        set(payload, "rights_details_truncated", Json::Bool(true));
    }
    set(
        payload,
        "access_scope",
        text(
            "Явные записи Rights.xml и настройки ролей. Итоговый доступ зависит от правил платформы, расширений и RLS.",
        ),
    );
    set(payload, "object", text(target.name.as_str()));
    set(payload, "roles_count", count(roles.len()));
    let nothing = roles.is_empty();
    let shown = roles.len();
    set(payload, "roles", Json::Array(roles));
    if truncated {
        set(payload, "roles_truncated", Json::Bool(true));
    }
    if truncated || offset > 0 {
        let next = if truncated {
            Some(offset + shown)
        } else {
            None
        };
        let block = pages::block(offset, shown, None, next, pages::no_pin());
        set(payload, "page", block);
    }
    let broken = parse_issues(data, ISSUE_RIGHTS, None);
    if !broken.is_empty() {
        let shown = &broken[..broken.len().min(PARSE_ISSUES_SHOWN)];
        set(payload, "roles_parse_incomplete_count", count(broken.len()));
        set(
            payload,
            "roles_parse_incomplete",
            parse_issues_json(shown, Some("role")),
        );
    }
    if !found {
        add_unknown_object(data, target, payload);
    } else if nothing {
        set(
            payload,
            "hint",
            text(
                "Для объекта нет явных разрешений в индексе. Проверьте имя через get_object_structure и настройки прав по умолчанию.",
            ),
        );
    }
    Ok(())
}

fn add_unknown_object(data: &Tables, target: &Target, payload: &mut Json) {
    let lookup = match &target.owner {
        Some((owner, known)) => {
            set(payload, "owner_found", Json::Bool(*known));
            if *known { "" } else { owner.as_str() }
        }
        None => target.name.as_str(),
    };
    if !lookup.is_empty() {
        set(
            payload,
            "did_you_mean",
            texts(&similar_object_names(data, lookup)),
        );
    }
    let hint = format!(
        "Имени '{}' нет ни в перечне метаданных (у подчинённого \
         имени — среди членов владельца), ни в правах ролей: проверьте \
         тип и имя (похожие — в did_you_mean). Настройки прав по \
         умолчанию к неизвестному имени не применяются.",
        target.name
    );
    set(payload, "hint", Json::String(hint));
}

// ── По роли ───────────────────────────────────────────────────────────────

struct Summary {
    objects: Vec<Json>,
    denied: Json,
    has_denials: bool,
    truncated: bool,
    details_truncated: bool,
    has_more: bool,
}

/// Объект с ключом `only` вместе с подчинёнными; пустой ключ — без отбора.
fn is_within(key: &str, only: &str) -> bool {
    if only.is_empty() || key == only {
        return true;
    }
    match key.strip_prefix(only) {
        Some(rest) => rest.starts_with('.'),
        None => false,
    }
}

fn role_summary(data: &Tables, role: &str, only: &str, page: Option<RolePage>) -> Summary {
    let mut rows = Vec::new();
    for row in data.role_rights() {
        if row.role_name == role && is_within(row.object_name_key.as_str(), only) {
            rows.push((row.object_name.as_str(), row.right_name.as_str()));
        }
    }
    let mut detail_rows = Vec::new();
    for row in data.role_details() {
        if row.role_name == role && is_within(row.object_name_key.as_str(), only) {
            detail_rows.push((
                row.object_name.as_str(),
                row.right_name.as_str(),
                row.granted,
            ));
        }
    }
    let mut has_more = false;
    let mut names: Vec<&str> = Vec::new();
    if let Some(page) = page {
        for row in &rows {
            names.push(row.0);
        }
        for row in &detail_rows {
            names.push(row.0);
        }
        names.sort_by(|a, b| by_bytes(a, b));
        names.dedup();
        let window = span(names.len(), page.offset, page.limit);
        has_more = window.has_more;
        names = names[window.from..window.to].to_vec();
        let (first, last) = match (names.first(), names.last()) {
            (Some(first), Some(last)) => (first.as_bytes(), last.as_bytes()),
            _ => {
                return Summary {
                    objects: Vec::new(),
                    denied: Json::Array(Vec::new()),
                    has_denials: false,
                    truncated: false,
                    details_truncated: false,
                    has_more: false,
                };
            }
        };
        rows.retain(|row: &(&str, &str)| row.0.as_bytes() >= first && row.0.as_bytes() <= last);
        detail_rows.retain(|row: &(&str, &str, bool)| {
            row.0.as_bytes() >= first && row.0.as_bytes() <= last
        });
    }
    rows.sort_by(compare_pairs);
    let truncated = ci_tools::page::shorten(&mut rows, CAP);
    let mut granted = group(&rows);
    if page.is_some() {
        // На странице и объекты, у которых есть только запреты.
        let mut whole: Rights = Vec::new();
        for name in &names {
            let rights = match rights_of(&granted, name) {
                Some(rights) => rights.clone(),
                None => Vec::new(),
            };
            whole.push((name.to_string(), rights));
        }
        granted = whole;
    }
    let details = details(detail_rows, false);
    Summary {
        objects: granted_json("object", &granted, &details.restricted),
        denied: denied_json("object", &details.denied),
        has_denials: !details.denied.is_empty(),
        truncated,
        details_truncated: details.truncated,
        has_more,
    }
}

fn flags_of<'a>(data: &'a Tables, role: &str) -> Option<&'a RoleRightsFlags> {
    for row in data.role_flags() {
        if row.role_name == role {
            return Some(row);
        }
    }
    None
}

fn canonical_role_name(data: &Tables, role: &str) -> String {
    if let Some(full_name) = resolve_object_name(data, format!("Role.{role}").as_str()) {
        if let Some(name) = full_name.strip_prefix("Role.") {
            return name.to_string();
        }
    }
    role.to_string()
}

fn has_rights(data: &Tables, role: &str) -> bool {
    for row in data.role_rights() {
        if row.role_name == role {
            return true;
        }
    }
    false
}

fn add_flags(payload: &mut Json, flags: &RoleRightsFlags) {
    let by_default = flags.set_for_attributes_by_default;
    let independent = flags.independent_rights_of_child_objects;
    set(
        payload,
        "set_for_new_objects",
        Json::Bool(flags.set_for_new_objects),
    );
    set(
        payload,
        "set_for_attributes_by_default",
        Json::Bool(by_default),
    );
    set(
        payload,
        "independent_rights_of_child_objects",
        Json::Bool(independent),
    );
}

fn add_role(repo: &BslRepo, asked: &str, only: &str, page: Option<RolePage>, payload: &mut Json) {
    let data = repo.data;
    let role = canonical_role_name(data, asked);
    let summary = role_summary(data, role.as_str(), only, page);
    set(payload, "role_explicit_denials", summary.denied);
    if summary.details_truncated {
        set(payload, "role_rights_details_truncated", Json::Bool(true));
    }
    let flags = flags_of(data, role.as_str());
    if let Some(flags) = flags {
        add_flags(payload, flags);
    }
    let broken = parse_issues(data, ISSUE_RIGHTS, Some(role.as_str()));
    if !broken.is_empty() {
        set(
            payload,
            "parse_incomplete",
            parse_issues_json(&broken, None),
        );
    }
    let full_name = format!("Role.{role}");
    let found = !broken.is_empty()
        || resolve_object_name(data, full_name.as_str()).is_some()
        || has_rights(data, role.as_str())
        || summary.has_denials;
    let shown = summary.objects.len();
    set(payload, "role_found", Json::Bool(found));
    set(payload, "role", text(role.as_str()));
    set(payload, "objects_count", count(shown));
    if summary.truncated {
        set(payload, "objects_truncated", Json::Bool(true));
        if page.is_none() {
            // Последний объект мог попасть в ответ не со всеми правами, поэтому страницы
            // начинаются сначала.
            let pin = object(vec![("limit", Json::Int(MAX_PAGE_SIZE))]);
            set(payload, "page", pages::first(None, pin));
        }
    }
    if let Some(page) = page {
        if summary.has_more || page.offset > 0 {
            let next = if summary.has_more {
                Some(page.offset.saturating_add(shown))
            } else {
                None
            };
            let block = pages::block(page.offset, shown, None, next, pages::no_pin());
            set(payload, "page", block);
        }
        set(payload, "objects_has_more", Json::Bool(summary.has_more));
        if summary.has_more {
            set(
                payload,
                "objects_next_offset",
                count(page.offset.saturating_add(shown)),
            );
        }
    }
    let from_start = match page {
        Some(page) => page.offset == 0,
        None => true,
    };
    if !found {
        let mut similar = Vec::new();
        for name in similar_object_names(data, full_name.as_str()) {
            if let Some(short) = name.strip_prefix("Role.") {
                similar.push(short.to_string());
            }
        }
        set(payload, "role_did_you_mean", texts(&similar));
        let note = format!(
            "Роли '{role}' нет ни в перечне метаданных, ни в правах: \
             проверьте имя (похожие — в role_did_you_mean)."
        );
        // Подсказка по объекту из того же вызова остаётся.
        let hint = match str_of(payload, "hint") {
            Some(previous) => format!("{previous} {note}"),
            None => note,
        };
        set(payload, "hint", Json::String(hint));
    } else if !broken.is_empty() {
        set(
            payload,
            "hint",
            text(
                "Файл прав роли разобран не до конца (см. parse_incomplete): \
             объекты ниже — только права до места ошибки. Исправьте файл; \
             после переиндексации признак снимется.",
            ),
        );
    } else if shown == 0 && from_start && only.is_empty() && flags.is_none() {
        set(
            payload,
            "hint",
            text(
                "У роли нет явных разрешений в индексе. Проверьте наличие и имя роли через get_object_structure.",
            ),
        );
    }
    set(payload, "objects", Json::Array(summary.objects));
}

pub fn run(repo: &BslRepo, args: &Json, limits: &Limits) -> Json {
    let asked = object_arg(args);
    let role = role_arg(args);
    let page = match role_page_args(args, role.is_some()) {
        Ok(page) => page,
        Err(error) => return failure(error),
    };
    if asked.is_none() && role.is_none() {
        return failure(
            "укажите 'object' (права каких ролей на объект) либо 'role' (что разрешено роли)",
        );
    }
    let mut payload = object(vec![("rights_details_indexed", Json::Bool(true))]);
    let mut only = String::new();
    if let Some(asked) = asked {
        let target = target(repo.data, asked);
        // Вместе с ролью смещение относится к её объектам.
        let offset = if page.is_none() {
            requested_offset(args)
        } else {
            0
        };
        if let Err(error) = add_object(repo, &target, offset, &mut payload) {
            return error;
        }
        only = target.key;
    }
    if let Some(role) = role {
        add_role(repo, role.as_str(), only.as_str(), page, &mut payload);
    }
    if array_of(&payload, "roles").is_empty() && array_of(&payload, "objects").is_empty() {
        if let Some(hint) = object_list_hint(repo) {
            set(&mut payload, "hint", text(hint));
        }
    }
    let answer = wrap_with_meta(TOOL, payload, Vec::new(), limits);
    // В прореженном списке не хватало бы объектов, а смещение следующей страницы их
    // уже не вернёт.
    if page.is_some() && answer.get("response_truncated").is_some() {
        return wrap_error(object(vec![
            (
                "error",
                text("Страница прав роли превышает лимит размера ответа."),
            ),
            (
                "hint",
                text("Уменьшите limit или запрашивайте object отдельно."),
            ),
        ]));
    }
    answer
}
