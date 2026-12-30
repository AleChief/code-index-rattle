//! Таблицы `dcs_schemas` и `dcs_datasets` и связи `dcs_query`
//! (`index_extras/dcs.rs`).

use crate::dcs::{self, DataSet, Field, NestedSchema, Schema};
use crate::paths;
use crate::query;
use crate::refs;
use crate::scan::Scan;
use crate::store::Links;
use crate::templates;
use ci_bsl_base::{BslData, DcsDataset, DcsSchema};
use ci_bsl_meta::common::sub_config_roots;
use ci_json::Json;
use std::collections::BTreeSet;

/// Крупный макет может быть печатной формой, а не схемой.
pub const MAX_SCHEMA_BYTES: u64 = 16 * 1024 * 1024;

/// Макет со схемой, который надо разобрать.
struct Target {
    template: String,
    /// У общего макета владелец — он сам.
    owner: String,
    path: String,
    /// Путь от корня репозитория.
    source: String,
}

/// Владелец и имя макета по его полному имени.
pub fn split_template_name(full_name: &str) -> (String, String) {
    if let Some(name) = full_name.strip_prefix("CommonTemplate.") {
        return (full_name.to_string(), name.to_string());
    }
    let parts = match full_name.split_once(".Template.") {
        Some(parts) => Some(parts),
        None => full_name.rsplit_once('.'),
    };
    match parts {
        Some((owner, name)) => (owner.to_string(), name.to_string()),
        None => (full_name.to_string(), full_name.to_string()),
    }
}

fn field(name: &str, value: Json) -> (String, Json) {
    (name.to_string(), value)
}

/// Поле пишется, только если значение есть: так сериализует оригинал.
fn put(fields: &mut Vec<(String, Json)>, name: &str, value: &Option<String>) {
    if let Some(text) = value {
        fields.push(field(name, Json::text(text.as_str())));
    }
}

fn put_list(fields: &mut Vec<(String, Json)>, name: &str, items: Vec<Json>) {
    if !items.is_empty() {
        fields.push(field(name, Json::Array(items)));
    }
}

fn put_flag(fields: &mut Vec<(String, Json)>, name: &str, value: bool) {
    if value {
        fields.push(field(name, Json::Bool(true)));
    }
}

fn fields_json(list: &[Field]) -> Vec<Json> {
    let mut items: Vec<Json> = Vec::new();
    for row in list {
        let mut fields = vec![field("name", Json::text(row.name.as_str()))];
        put(&mut fields, "title", &row.title);
        put(&mut fields, "value_type", &row.value_type);
        put(&mut fields, "role", &row.role);
        put_flag(&mut fields, "is_folder", row.is_folder);
        items.push(Json::Object(fields));
    }
    items
}

/// Наборы без текстов запросов: тексты живут только в `dcs_datasets`.
fn data_sets_json(list: &[DataSet]) -> Vec<Json> {
    let mut items: Vec<Json> = Vec::new();
    for row in list {
        let mut fields = vec![
            field("name", Json::text(row.name.as_str())),
            field("kind", Json::text(row.kind.as_str())),
        ];
        put(&mut fields, "data_source", &row.data_source);
        put(&mut fields, "object_name", &row.object_name);
        put_list(&mut fields, "fields", fields_json(&row.fields));
        put_list(&mut fields, "items", data_sets_json(&row.items));
        items.push(Json::Object(fields));
    }
    items
}

fn links_json(schema: &Schema) -> Vec<Json> {
    let mut items: Vec<Json> = Vec::new();
    for row in &schema.links {
        let mut fields = vec![
            field("source", Json::text(row.source.as_str())),
            field("destination", Json::text(row.destination.as_str())),
        ];
        put(&mut fields, "source_expression", &row.source_expression);
        put(
            &mut fields,
            "destination_expression",
            &row.destination_expression,
        );
        put(&mut fields, "parameter", &row.parameter);
        items.push(Json::Object(fields));
    }
    items
}

fn calculated_json(schema: &Schema) -> Vec<Json> {
    let mut items: Vec<Json> = Vec::new();
    for row in &schema.calculated_fields {
        let mut fields = vec![field("name", Json::text(row.name.as_str()))];
        put(&mut fields, "expression", &row.expression);
        put(&mut fields, "title", &row.title);
        put(&mut fields, "value_type", &row.value_type);
        items.push(Json::Object(fields));
    }
    items
}

fn totals_json(schema: &Schema) -> Vec<Json> {
    let mut items: Vec<Json> = Vec::new();
    for row in &schema.totals {
        let mut fields = vec![field("name", Json::text(row.name.as_str()))];
        put(&mut fields, "expression", &row.expression);
        items.push(Json::Object(fields));
    }
    items
}

fn parameters_json(schema: &Schema) -> Vec<Json> {
    let mut items: Vec<Json> = Vec::new();
    for row in &schema.parameters {
        let mut fields = vec![field("name", Json::text(row.name.as_str()))];
        put(&mut fields, "title", &row.title);
        put(&mut fields, "value_type", &row.value_type);
        put(&mut fields, "value", &row.value);
        put_flag(&mut fields, "use_restriction", row.use_restriction);
        put(&mut fields, "expression", &row.expression);
        fields.push(field(
            "available_as_field",
            Json::Bool(row.available_as_field),
        ));
        items.push(Json::Object(fields));
    }
    items
}

fn variants_json(schema: &Schema) -> Vec<Json> {
    let mut items: Vec<Json> = Vec::new();
    for row in &schema.variants {
        let mut fields = vec![field("name", Json::text(row.name.as_str()))];
        put(&mut fields, "presentation", &row.presentation);
        items.push(Json::Object(fields));
    }
    items
}

fn schema_json(schema: &Schema) -> Json {
    let mut fields: Vec<(String, Json)> = Vec::new();
    put(&mut fields, "title", &schema.title);
    put_list(&mut fields, "data_sets", data_sets_json(&schema.data_sets));
    put_list(&mut fields, "links", links_json(schema));
    put_list(&mut fields, "calculated_fields", calculated_json(schema));
    put_list(&mut fields, "totals", totals_json(schema));
    put_list(&mut fields, "parameters", parameters_json(schema));
    put_list(&mut fields, "variants", variants_json(schema));
    let count = i64::try_from(schema.templates_count).unwrap_or(i64::MAX);
    fields.push(field("templates_count", Json::Int(count)));
    put_list(
        &mut fields,
        "nested_schemas",
        nested_json(&schema.nested_schemas),
    );
    Json::Object(fields)
}

fn nested_json(list: &[NestedSchema]) -> Vec<Json> {
    let mut items: Vec<Json> = Vec::new();
    for row in list {
        let mut fields = vec![field("name", Json::text(row.name.as_str()))];
        put(&mut fields, "title", &row.title);
        fields.push(field("schema", schema_json(&row.schema)));
        items.push(Json::Object(fields));
    }
    items
}

fn text_of(items: Vec<Json>) -> Option<String> {
    Some(Json::Array(items).to_text())
}

/// Место наборов: полное имя макета и путь вложенной схемы.
struct Place<'a> {
    template: &'a str,
    nested: &'a str,
}

/// Записывает наборы, части объединения — сразу за ним. Возвращает число
/// наборов и полей.
fn push_sets(
    list: &[DataSet],
    place: &Place,
    parent: Option<(usize, &str)>,
    data: &mut BslData,
) -> (usize, usize) {
    let mut sets = 0usize;
    let mut fields = 0usize;
    for row in list {
        let at = data.dcs_datasets.len();
        data.dcs_datasets.push(DcsDataset {
            template_full_name: place.template.to_string(),
            data_set_name: row.name.clone(),
            kind: row.kind.clone(),
            data_source: row.data_source.clone(),
            object_name: row.object_name.clone(),
            query_text: row.query.clone(),
            fields_json: text_of(fields_json(&row.fields)),
            parent_set: match parent {
                Some((_, name)) => name.to_string(),
                None => String::new(),
            },
            parent: match parent {
                Some((at, _)) => Some(at),
                None => None,
            },
            nested_schema: place.nested.to_string(),
        });
        let inner = push_sets(&row.items, place, Some((at, row.name.as_str())), data);
        sets += 1 + inner.0;
        fields += row.fields.len() + inner.1;
    }
    (sets, fields)
}

/// Имена вложенных схем от корня через точку.
fn nested_path(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.to_string()
    } else {
        format!("{parent}.{name}")
    }
}

fn push_nested_sets(list: &[NestedSchema], template: &str, parent: &str, data: &mut BslData) {
    for row in list {
        let nested = nested_path(parent, row.name.as_str());
        let place = Place {
            template,
            nested: nested.as_str(),
        };
        push_sets(&row.schema.data_sets, &place, None, data);
        push_nested_sets(&row.schema.nested_schemas, template, nested.as_str(), data);
    }
}

fn add_edges(list: &[DataSet], prefix: &str, edges: &mut BTreeSet<(String, String)>) {
    for row in list {
        if let Some(text) = &row.query {
            for object in query::objects_in(text.as_str()) {
                edges.insert((format!("{}.{}", prefix, row.name), object));
            }
        }
        add_edges(&row.items, prefix, edges);
    }
}

fn add_nested_edges(list: &[NestedSchema], prefix: &str, edges: &mut BTreeSet<(String, String)>) {
    for row in list {
        let path = nested_path(prefix, row.name.as_str());
        add_edges(&row.schema.data_sets, path.as_str(), edges);
        add_nested_edges(&row.schema.nested_schemas, path.as_str(), edges);
    }
}

fn push_schema(target: &Target, schema: &Schema, links: &mut Links, data: &mut BslData) {
    let place = Place {
        template: target.template.as_str(),
        nested: "",
    };
    let (data_sets_count, fields_count) = push_sets(&schema.data_sets, &place, None, data);
    push_nested_sets(&schema.nested_schemas, target.template.as_str(), "", data);
    data.dcs_schemas.push(DcsSchema {
        template_full_name: target.template.clone(),
        owner_full_name: target.owner.clone(),
        title: schema.title.clone(),
        content_file: Some(target.source.clone()),
        data_sets_json: text_of(data_sets_json(&schema.data_sets)),
        links_json: text_of(links_json(schema)),
        calculated_fields_json: text_of(calculated_json(schema)),
        totals_json: text_of(totals_json(schema)),
        parameters_json: text_of(parameters_json(schema)),
        variants_json: text_of(variants_json(schema)),
        templates_count: schema.templates_count,
        data_sets_count,
        fields_count,
        links_count: schema.links.len(),
        calculated_fields_count: schema.calculated_fields.len(),
        totals_count: schema.totals.len(),
        parameters_count: schema.parameters.len(),
        variants_count: schema.variants.len(),
        nested_schemas_json: text_of(nested_json(&schema.nested_schemas)),
    });
    let (_, name) = split_template_name(target.template.as_str());
    let mut edges: BTreeSet<(String, String)> = BTreeSet::new();
    add_edges(&schema.data_sets, name.as_str(), &mut edges);
    add_nested_edges(&schema.nested_schemas, name.as_str(), &mut edges);
    for (path, object) in edges {
        let row = refs::link(
            target.owner.as_str(),
            path.as_str(),
            object.as_str(),
            "dcs_query",
        );
        links.push(row, data);
    }
}

/// Макет объекта: вид и файл содержимого записаны в его паспорте.
fn object_target(root: &str, full_name: &str, passport: &str) -> Option<Target> {
    let passport = match Json::parse(passport) {
        Ok(passport) => passport,
        Err(_) => return None,
    };
    if passport.get("template_type")?.as_str()? != "DataCompositionSchema" {
        return None;
    }
    let source = passport.get("content_file")?.as_str()?;
    let (owner, _) = split_template_name(full_name);
    Some(Target {
        template: full_name.to_string(),
        owner,
        path: paths::join(root, source),
        source: source.to_string(),
    })
}

/// Общий макет: паспорта нет, файл узнаётся по корневому тегу. `areas` — корни областей, как
/// у `Scan`, но без вложенных в папки другой выгрузки.
fn common_target(
    full_name: &str,
    name: &str,
    sources: &[String],
    areas: &[String],
    scan: &Scan,
) -> Option<Target> {
    let mut dirs: Vec<String> = Vec::new();
    for src in sources {
        dirs.push(paths::join(
            src.as_str(),
            format!("CommonTemplates/{name}").as_str(),
        ));
    }
    for area in areas {
        dirs.push(paths::join(
            area.as_str(),
            format!("CommonTemplates/{name}/Ext").as_str(),
        ));
    }
    for dir in dirs {
        if let Some(path) =
            templates::content_in_dir(scan, dir.as_str(), Some("DataCompositionSchema"))
        {
            return match scan.read_text(path.as_str()) {
                Ok(content) if dcs::is_schema(content.as_str()) => Some(Target {
                    template: full_name.to_string(),
                    owner: full_name.to_string(),
                    source: paths::relative(scan.root.as_str(), path.as_str()),
                    path,
                }),
                _ => None,
            };
        }
    }
    None
}

fn read_schema(path: &str, scan: &Scan) -> Option<Schema> {
    if scan.size(path)? > MAX_SCHEMA_BYTES {
        return None;
    }
    match scan.read_text(path) {
        Ok(content) => match dcs::parse(content.as_str()) {
            Ok(schema) => Some(schema),
            Err(_) => None,
        },
        Err(_) => None,
    }
}

fn template_areas(scan: &Scan) -> Vec<String> {
    let mut areas = Vec::new();
    for area in sub_config_roots(&scan.repo) {
        areas.push(scan.repo.full(area.as_str()));
    }
    areas
}

/// Схемы всех макетов из перечня объектов. `sources` — корни проектов EDT.
pub fn collect(sources: &[String], scan: &Scan, links: &mut Links, data: &mut BslData) {
    let mut targets: Vec<Target> = Vec::new();
    for object in &data.objects {
        if object.meta_type.as_str() == "Template" {
            if let Some(passport) = &object.attributes_json {
                let name = object.full_name.as_str();
                targets.extend(object_target(scan.root.as_str(), name, passport.as_str()));
            }
        }
    }
    let mut areas: Option<Vec<String>> = None;
    for object in &data.objects {
        if object.meta_type.as_str() == "CommonTemplate" {
            let areas = areas.get_or_insert_with(|| template_areas(scan));
            targets.extend(common_target(
                object.full_name.as_str(),
                object.name.as_str(),
                sources,
                areas,
                scan,
            ));
        }
    }
    for target in &targets {
        if let Some(schema) = read_schema(target.path.as_str(), scan) {
            push_schema(target, &schema, links, data);
        }
    }
}
