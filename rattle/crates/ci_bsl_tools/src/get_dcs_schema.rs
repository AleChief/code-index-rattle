//! `get_dcs_schema` — разобранные схемы компоновки данных макета или владельца.

use crate::BslRepo;
use crate::cap::{wrap_error, wrap_structural};
use crate::common::{flag, object_row, object_value, request_budget, resolve_object_name};
use crate::externals::{canonical_object_name, external_namesakes, note_namesakes};
use crate::get_object_structure::failure;
use crate::json::{
    MAX_DEPTH, array_of, count, object, parse, printed_len, remove, set, str_of, text, texts,
};
use crate::names::by_bytes;
use crate::pages;
use ci_bsl_base::{DcsDataset, DcsSchema};
use ci_bsl_parts::split_template_name;
use ci_bsl_store::Tables;
use ci_json::Json;
use ci_tools::Limits;
use ci_tools::check::rename;
use std::collections::BTreeSet;

/// Другие имена ключа `full_name`.
const NAME_ALIASES: [&str; 3] = ["object", "name", "template"];

/// Имя необязательно, поэтому берётся только из известных синонимов.
pub fn adopt_name(args: &mut Json) {
    if object_value(args, "full_name").is_some() {
        return;
    }
    let mut found = None;
    for key in NAME_ALIASES {
        if found.is_none() && object_value(args, key).is_some() {
            found = Some(key);
        }
    }
    if let (Some(key), Json::Object(fields)) = (found, args) {
        rename(fields, key, "full_name");
    }
}

fn full_name_arg(args: &Json) -> Option<&str> {
    match object_value(args, "full_name") {
        Some(name) => Some(name.trim()),
        None => None,
    }
}

/// Схема с таким именем макета, иначе все схемы владельца по имени.
fn templates_of<'a>(data: &'a Tables, name: &str) -> Vec<&'a DcsSchema> {
    let mut out: Vec<&DcsSchema> = Vec::new();
    for schema in data.dcs_schemas() {
        if schema.template_full_name == name {
            return vec![schema];
        }
        if schema.owner_full_name == name {
            out.push(schema);
        }
    }
    out.sort_by(|a, b| by_bytes(a.template_full_name.as_str(), b.template_full_name.as_str()));
    out
}

/// Имя макета без владельца.
fn short_template(name: &str) -> Option<&str> {
    match name.split_once(".Template.") {
        Some((_, template)) => Some(template),
        None => None,
    }
}

/// Схемы, которых у самой полной из тёзок нет, берутся у остальных.
fn add_namesake_templates<'a>(
    data: &'a Tables,
    namesakes: &[String],
    templates: &mut Vec<&'a DcsSchema>,
) {
    for name in namesakes {
        for schema in templates_of(data, name.as_str()) {
            let short = short_template(schema.template_full_name.as_str());
            let is_known = templates
                .iter()
                .any(|own: &&DcsSchema| short_template(own.template_full_name.as_str()) == short);
            if !is_known {
                templates.push(schema);
            }
        }
    }
}

// ── Плоский список ────────────────────────────────────────────────────────

fn has_objects(value: &Json) -> bool {
    match value {
        Json::Array(items) => items
            .iter()
            .any(|item: &Json| matches!(item, Json::Object(_))),
        _ => false,
    }
}

/// Объект отдаётся записью из своих простых полей, а тексты запросов и вложенные списки —
/// следующими записями. `at` — место записи в полном ответе: по нему список собирается
/// обратно.
fn flatten_node(at: &str, node: &Json, out: &mut Vec<Json>, depth: usize) {
    let fields = match node {
        Json::Object(fields) if depth > 0 => fields,
        _ => {
            out.push(object(vec![("at", text(at)), ("value", node.clone())]));
            return;
        }
    };
    let mut own = object(Vec::new());
    let mut nested = Vec::new();
    for (key, value) in fields {
        let is_query = key == "query" && matches!(value, Json::String(_));
        if is_query || has_objects(value) {
            nested.push((key, value));
        } else {
            set(&mut own, key.as_str(), value.clone());
        }
    }
    set(&mut own, "at", text(at));
    out.push(own);
    for (key, value) in nested {
        let place = format!("{at}.{key}");
        match value {
            Json::Array(items) => {
                let mut number = 0;
                for item in items {
                    flatten_node(format!("{place}[{number}]").as_str(), item, out, depth - 1);
                    number += 1;
                }
            }
            _ => out.push(object(vec![
                ("at", Json::String(place)),
                ("value", value.clone()),
            ])),
        }
    }
}

/// Какие секции отдавать и с чем внутри наборов.
struct View {
    /// `None` — все секции.
    sections: Option<Vec<String>>,
    include_query: bool,
}

impl View {
    fn wants(&self, key: &str) -> bool {
        match &self.sections {
            Some(sections) => {
                for section in sections {
                    if section == key {
                        return true;
                    }
                }
                false
            }
            None => true,
        }
    }

    /// Поля лежат внутри наборов, поэтому `fields` тянет за собой и наборы.
    fn wants_sets(&self) -> bool {
        self.wants("data_sets") || self.wants("fields")
    }
}

/// Секция из колонки; пустая и повреждённая — пустой массив.
fn section_json(source: &Option<String>) -> Json {
    match source {
        Some(source) => match parse(source.as_str()) {
            Some(value) => value,
            None => Json::Array(Vec::new()),
        },
        None => Json::Array(Vec::new()),
    }
}

// ── Наборы данных ─────────────────────────────────────────────────────────

fn set_json(row: &DcsDataset, view: &View) -> Json {
    let mut out = object(vec![
        ("name", text(row.data_set_name.as_str())),
        ("kind", text(row.kind.as_str())),
    ]);
    if let Some(source) = &row.data_source {
        set(&mut out, "data_source", text(source.as_str()));
    }
    if let Some(name) = &row.object_name {
        set(&mut out, "object_name", text(name.as_str()));
    }
    if let Some(query) = &row.query_text {
        if view.include_query {
            set(&mut out, "query", text(query.as_str()));
        } else {
            set(&mut out, "query_length", count(query.chars().count()));
        }
    }
    let fields = section_json(&row.fields_json);
    if view.wants("fields") {
        set(&mut out, "fields", fields);
    } else {
        let size = match &fields {
            Json::Array(items) => items.len(),
            _ => 0,
        };
        set(&mut out, "fields_count", count(size));
    }
    out
}

/// Наборы под родителем `parent` (номер в `rows`), вложенные — в `items`.
fn sets_under(
    data: &Tables,
    rows: &[usize],
    parent: Option<usize>,
    used: &mut Vec<bool>,
    view: &View,
    depth: usize,
) -> Vec<Json> {
    let (parent_name, start) = match parent {
        Some(at) => (data.dcs_datasets()[rows[at]].data_set_name.as_str(), at + 1),
        None => ("", 0),
    };
    // Дети уровня берутся целиком до спуска вглубь: одноимённый вложенный набор
    // не должен забрать соседей.
    let mut children = Vec::new();
    let mut at = start;
    while at < rows.len() {
        let row = &data.dcs_datasets()[rows[at]];
        let own = match row.parent {
            Some(id) => match parent {
                Some(parent) => rows[parent] == id,
                None => false,
            },
            None => row.parent_set == parent_name,
        };
        if own && !used[at] {
            used[at] = true;
            children.push(at);
        }
        at += 1;
    }
    let mut out = Vec::new();
    for child in children {
        let mut item = set_json(&data.dcs_datasets()[rows[child]], view);
        if depth > 0 {
            let items = sets_under(data, rows, Some(child), used, view, depth - 1);
            if !items.is_empty() {
                set(&mut item, "items", Json::Array(items));
            }
        }
        out.push(item);
    }
    out
}

/// Наборы схемы с путём `nested` (пусто — корневая) в порядке файла. Каждый путь
/// отдаётся один раз: у второй одноимённой вложенной схемы наборов не будет.
fn sets_of(
    data: &Tables,
    template: &str,
    nested: &str,
    view: &View,
    taken: &mut Vec<String>,
) -> Vec<Json> {
    for path in taken.iter() {
        if path == nested {
            return Vec::new();
        }
    }
    taken.push(nested.to_string());
    let mut rows = Vec::new();
    let mut at = 0;
    for row in data.dcs_datasets() {
        if row.template_full_name == template && row.nested_schema == nested {
            rows.push(at);
        }
        at += 1;
    }
    let mut used = vec![false; rows.len()];
    sets_under(data, &rows, None, &mut used, view, MAX_DEPTH)
}

fn count_sets(sets: &[Json], depth: usize) -> usize {
    let mut total = sets.len();
    if depth > 0 {
        for item in sets {
            total += count_sets(array_of(item, "items"), depth - 1);
        }
    }
    total
}

// ── Вложенные схемы ───────────────────────────────────────────────────────

fn inner_schemas(item: &Json) -> &Json {
    match item.get("schema") {
        Some(schema) => schema.get("nested_schemas").unwrap_or(&Json::Null),
        None => &Json::Null,
    }
}

fn count_nested(nested: &Json, depth: usize) -> usize {
    let mut total = 0;
    if let (Json::Array(items), true) = (nested, depth > 0) {
        for item in items {
            total += 1 + count_nested(inner_schemas(item), depth - 1);
        }
    }
    total
}

fn nested_json(
    data: &Tables,
    template: &str,
    nested: &Json,
    parent: &str,
    view: &View,
    taken: &mut Vec<String>,
    depth: usize,
) -> Vec<Json> {
    let mut out = Vec::new();
    let items = match nested {
        Json::Array(items) if depth > 0 => items,
        _ => return out,
    };
    for item in items {
        let name = str_of(item, "name").unwrap_or("");
        let path = if parent.is_empty() {
            name.to_string()
        } else {
            format!("{parent}.{name}")
        };
        let mut value = object(vec![("name", text(name)), ("path", text(path.as_str()))]);
        if let Some(title) = str_of(item, "title") {
            set(&mut value, "title", text(title));
        }
        let sets = sets_of(data, template, path.as_str(), view, taken);
        set(
            &mut value,
            "data_sets_count",
            count(count_sets(&sets, MAX_DEPTH)),
        );
        if view.wants_sets() {
            set(&mut value, "data_sets", Json::Array(sets));
        }
        for section in [
            "links",
            "calculated_fields",
            "totals",
            "parameters",
            "variants",
        ] {
            if !view.wants(section) {
                continue;
            }
            let found = match item.get("schema") {
                Some(schema) => schema.get(section),
                None => None,
            };
            let content = match found {
                Some(found) => found.clone(),
                None => Json::Array(Vec::new()),
            };
            set(&mut value, section, content);
        }
        let inner = inner_schemas(item);
        let inner = nested_json(data, template, inner, path.as_str(), view, taken, depth - 1);
        if !inner.is_empty() {
            set(&mut value, "nested_schemas", Json::Array(inner));
        }
        out.push(value);
    }
    out
}

// ── Что читают запросы ────────────────────────────────────────────────────

fn is_standard_attribute(name: &str) -> bool {
    match name.to_lowercase().as_str() {
        "ссылка"
        | "ref"
        | "пометкаудаления"
        | "deletionmark"
        | "код"
        | "code"
        | "наименование"
        | "description"
        | "дата"
        | "date"
        | "номер"
        | "number"
        | "проведен"
        | "posted"
        | "владелец"
        | "owner"
        | "родитель"
        | "parent"
        | "предопределенный"
        | "predefined"
        | "этогруппа"
        | "isfolder"
        | "регистратор"
        | "recorder"
        | "период"
        | "period"
        | "номерстроки"
        | "linenumber"
        | "активность"
        | "active" => true,
        _ => false,
    }
}

/// Объекты из запросов макета: известные перечню и остальные со статусом.
fn reads(data: &Tables, schema: &DcsSchema) -> (Vec<String>, Vec<Json>) {
    let (_, template) = split_template_name(schema.template_full_name.as_str());
    let prefix = format!("{template}.");
    let mut targets: BTreeSet<&str> = BTreeSet::new();
    for link in data.data_links() {
        if link.link_kind == "dcs_query"
            && link.from_object == schema.owner_full_name
            && (link.from_path == template || link.from_path.starts_with(prefix.as_str()))
        {
            targets.insert(link.to_object.as_str());
        }
    }
    let mut confirmed = Vec::new();
    let mut unconfirmed = Vec::new();
    for target in targets {
        if resolve_object_name(data, target).is_some() {
            confirmed.push(target.to_string());
            continue;
        }
        let name = match target.split_once('.') {
            Some((_, name)) => name,
            None => "",
        };
        let status = if is_standard_attribute(name) {
            "standard_attribute_name"
        } else {
            "not_in_metadata"
        };
        unconfirmed.push(object(vec![
            ("object", text(target)),
            ("status", text(status)),
        ]));
    }
    (confirmed, unconfirmed)
}

// ── Схема целиком ─────────────────────────────────────────────────────────

fn schema_json(data: &Tables, schema: &DcsSchema, view: &View) -> Json {
    let template = schema.template_full_name.as_str();
    let mut out = object(vec![
        ("template_full_name", text(template)),
        ("owner", text(schema.owner_full_name.as_str())),
        ("templates_count", count(schema.templates_count)),
        ("data_sets_count", count(schema.data_sets_count)),
        ("fields_count", count(schema.fields_count)),
        ("links_count", count(schema.links_count)),
        (
            "calculated_fields_count",
            count(schema.calculated_fields_count),
        ),
        ("totals_count", count(schema.totals_count)),
        ("parameters_count", count(schema.parameters_count)),
        ("variants_count", count(schema.variants_count)),
    ]);
    if let Some(title) = &schema.title {
        set(&mut out, "title", text(title.as_str()));
    }
    if let Some(path) = &schema.content_file {
        set(&mut out, "content_file", text(path.as_str()));
    }
    let nested = section_json(&schema.nested_schemas_json);
    let nested_count = count_nested(&nested, MAX_DEPTH);
    if nested_count > 0 {
        set(&mut out, "nested_schemas_count", count(nested_count));
    }
    let (confirmed, unconfirmed) = reads(data, schema);
    if !confirmed.is_empty() {
        set(&mut out, "reads", texts(&confirmed));
    }
    if !unconfirmed.is_empty() {
        set(&mut out, "reads_unconfirmed", Json::Array(unconfirmed));
    }
    let mut taken = Vec::new();
    if view.wants_sets() {
        let sets = sets_of(data, template, "", view, &mut taken);
        set(&mut out, "data_sets", Json::Array(sets));
    }
    for (section, column) in [
        ("links", &schema.links_json),
        ("calculated_fields", &schema.calculated_fields_json),
        ("totals", &schema.totals_json),
        ("parameters", &schema.parameters_json),
        ("variants", &schema.variants_json),
    ] {
        if view.wants(section) {
            set(&mut out, section, section_json(column));
        }
    }
    if nested_count > 0 && view.wants("nested_schemas") {
        let items = nested_json(data, template, &nested, "", view, &mut taken, MAX_DEPTH);
        set(&mut out, "nested_schemas", Json::Array(items));
    }
    out
}

fn not_found_hint(data: &Tables, name: &str) -> String {
    if object_row(data, name).is_some() {
        return format!(
            "Объект '{name}' есть в перечне, но схем компоновки у него в индексе нет. \
             Перечислите его макеты запросом bsl_sql \
             \"SELECT full_name FROM metadata_objects WHERE meta_type='Template' \
             AND full_name LIKE '{name}.Template.%'\" — схемой компоновки будет тот, у которого \
             в attributes_json template_type='DataCompositionSchema'."
        );
    }
    if name.starts_with("CommonTemplate.") {
        return format!(
            "Общий макет '{name}' не найден среди схем компоновки. Проверьте имя либо \
             посмотрите, что вообще попало в индекс — bsl_sql \"SELECT template_full_name, \
             content_file FROM dcs_schemas\" (в таблицу идут только макеты вида \
             «Схема компоновки данных»; у общего макета владельцем записан он сам)."
        );
    }
    format!(
        "Ни макета, ни объекта-владельца '{name}' в индексе нет. Уточните имя: \
         'Report.Отчет.Template.Схема' — макет, 'Report.Отчет' — владелец. \
         Перечень владельцев отдаёт bsl_sql \"SELECT DISTINCT owner_full_name FROM dcs_schemas\"."
    )
}

// ── Урезание под предел ───────────────────────────────────────────────────

/// Ступени: тексты запросов, поля наборов, секции целиком.
#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Queries,
    Fields,
    Sections,
}

fn omit_list(value: &mut Json, key: &str) -> bool {
    let removed = match remove(value, key) {
        Some(removed) => removed,
        None => return false,
    };
    let size = match &removed {
        Json::Array(items) => items.len(),
        _ => 0,
    };
    set(value, format!("{key}_count").as_str(), count(size));
    set(value, format!("{key}_omitted").as_str(), Json::Bool(true));
    true
}

fn shorten_query(value: &mut Json) -> bool {
    // Не текстовый `query` оригинал тоже убирает, но урезанием это не считает.
    match remove(value, "query") {
        Some(Json::String(query)) => {
            set(value, "query_length", count(query.chars().count()));
            set(value, "query_truncated", Json::Bool(true));
            true
        }
        _ => false,
    }
}

fn apply(value: &mut Json, stage: Stage, depth: usize) -> bool {
    let mut changed = false;
    if let Json::Object(_) = value {
        match stage {
            Stage::Queries => changed = shorten_query(value),
            Stage::Fields => changed = omit_list(value, "fields"),
            Stage::Sections => {
                for section in ["calculated_fields", "totals", "parameters", "variants"] {
                    let omitted = omit_list(value, section);
                    changed = changed || omitted;
                }
            }
        }
    }
    if depth == 0 {
        return changed;
    }
    match value {
        Json::Object(fields) => {
            for field in fields.iter_mut() {
                let inner = apply(&mut field.1, stage, depth - 1);
                changed = changed || inner;
            }
        }
        Json::Array(items) => {
            for item in items.iter_mut() {
                let inner = apply(item, stage, depth - 1);
                changed = changed || inner;
            }
        }
        _ => {}
    }
    changed
}

/// Ужать ответ под `budget`. Опознание схем и счётчики остаются всегда.
pub fn shrink(value: &mut Json, budget: usize) -> bool {
    let mut any = false;
    if budget == 0 {
        return any;
    }
    for stage in [Stage::Queries, Stage::Fields, Stage::Sections] {
        if printed_len(value) <= budget {
            break;
        }
        let changed = apply(value, stage, MAX_DEPTH);
        any = any || changed;
    }
    any
}

fn kilobytes(bytes: usize) -> usize {
    (bytes + 512) / 1024
}

fn shrink_hint(full_bytes: usize, budget: usize) -> String {
    format!(
        "Ответ ужат под бюджет: полный ответ ≈{} КБ ({} байт) при бюджете {} КБ ({} байт). \
         Повторите тот же вызов с max_response_bytes={} — потолок сервера выше. Порядок \
         урезания: сначала тексты запросов (query_length + query_truncated), затем поля \
         наборов (fields_omitted + fields_count), затем секции целиком (<секция>_omitted + \
         <секция>_count). Опознание (template_full_name/owner/content_file) и счётчики не \
         урезаются никогда; узкую выборку даёт sections=['parameters'] и т.п.",
        kilobytes(full_bytes),
        full_bytes,
        kilobytes(budget),
        budget,
        (full_bytes / 1000 + 2) * 1000
    )
}

pub fn run(repo: &BslRepo, args: &Json, limits: &Limits) -> Json {
    let asked = match full_name_arg(args) {
        Some(asked) => asked,
        None => {
            return failure(
                "укажите 'full_name' — имя макета ('Report.Отчет.Template.Схема'), \
                 имя владельца ('Report.Отчет') или общего макета ('CommonTemplate.Схема')",
            );
        }
    };
    let sections = match args.get("sections") {
        Some(Json::Array(items)) => {
            let mut out = Vec::new();
            for item in items {
                if let Some(section) = item.as_str() {
                    out.push(section.to_string());
                }
            }
            Some(out)
        }
        _ => None,
    };
    let view = View {
        sections,
        include_query: flag(args, "include_query", true),
    };
    let budget = request_budget(args, limits);
    let name = canonical_object_name(repo.data, asked);
    let namesakes = external_namesakes(repo.data, asked);
    let mut templates = templates_of(repo.data, name.as_str());
    if short_template(name.as_str()).is_none() {
        add_namesake_templates(repo.data, &namesakes, &mut templates);
    }
    if templates.is_empty() {
        return wrap_error(object(vec![
            (
                "error",
                Json::String(format!("Схема компоновки не найдена: {asked}")),
            ),
            (
                "hint",
                Json::String(not_found_hint(repo.data, name.as_str())),
            ),
        ]));
    }
    let mut schemas = Vec::new();
    for schema in &templates {
        schemas.push(schema_json(repo.data, schema, &view));
    }
    let mut payload = object(vec![
        ("requested", text(name.as_str())),
        ("schemas_count", count(templates.len())),
        ("schemas", Json::Array(schemas)),
    ]);
    note_namesakes(&mut payload, &namesakes);
    if let Some(offset) = pages::list_offset(args) {
        let mut items = Vec::new();
        if let Some(Json::Array(schemas)) = remove(&mut payload, "schemas") {
            let mut number = 0;
            for schema in &schemas {
                let at = format!("schemas[{number}]");
                flatten_node(at.as_str(), schema, &mut items, MAX_DEPTH);
                number += 1;
            }
        }
        let answer = pages::list_page(payload, items, offset, budget.applied);
        return wrap_structural(answer, Vec::new(), false);
    }
    let full_bytes = printed_len(&payload);
    let shrunk = shrink(&mut payload, budget.applied);
    if shrunk {
        set(&mut payload, "page", pages::first(None, pages::as_list()));
        let hint = shrink_hint(full_bytes, budget.applied);
        set(&mut payload, "hint", Json::String(hint));
    }
    let mut out = wrap_structural(payload, Vec::new(), shrunk);
    if shrunk || budget.requested.is_some() {
        set(&mut out, "response_budget_applied", count(budget.applied));
    }
    out
}
