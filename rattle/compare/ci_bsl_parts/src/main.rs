//! ВХОД.json ВЫХОД.json — таблицы `ci_bsl_parts` в виде JSON. Вход готовит `reference.py`.
use ci_base::index::{FileEntry, Index};
use ci_bsl_base::*;
use ci_json::Json;

fn s(v: &str) -> Json {
    Json::text(v)
}
fn o(v: &Option<String>) -> Json {
    match v {
        Some(t) => Json::text(t),
        None => Json::Null,
    }
}
fn b(v: bool) -> Json {
    Json::Int(v as i64)
}
fn n(v: usize) -> Json {
    Json::Int(v as i64)
}
fn gs(row: &Json, k: &str) -> String {
    row.get(k)
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}
fn go(row: &Json, k: &str) -> Option<String> {
    row.get(k).and_then(|v| v.as_str()).map(|v| v.to_string())
}
fn gb(row: &Json, k: &str) -> bool {
    row.get(k).and_then(|v| v.as_i64()).unwrap_or(0) != 0
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let input =
        Json::parse(&std::fs::read_to_string(&args[1]).unwrap()).unwrap_or_else(|_| panic!("json"));
    let mut files = Vec::new();
    for f in input.get("files").unwrap().as_array().unwrap() {
        files.push(FileEntry {
            path: f.as_str().unwrap().to_string(),
            ..Default::default()
        });
    }
    let index = Index::build(gs(&input, "root"), files);
    let mut d = BslData::default();
    for r in input.get("objects").unwrap().as_array().unwrap() {
        d.objects.push(MetadataObject {
            full_name: gs(r, "full_name"),
            meta_type: gs(r, "meta_type"),
            name: gs(r, "name"),
            synonym: go(r, "synonym"),
            attributes_json: go(r, "attributes_json"),
            synonyms_json: go(r, "synonyms_json"),
            sub_config: gs(r, "sub_config"),
        });
    }
    for r in input.get("links").unwrap().as_array().unwrap() {
        d.data_links.push(DataLink {
            from_object: gs(r, "from_object"),
            from_path: gs(r, "from_path"),
            to_object: gs(r, "to_object"),
            link_kind: gs(r, "link_kind"),
            is_composite: gb(r, "is_composite"),
            is_universal: gb(r, "is_universal"),
            to_object_key: gs(r, "to_object_key"),
        });
    }
    let t = std::time::Instant::now();
    ci_bsl_parts::collect(&index, &mut d);
    eprintln!("collect: {:?}", t.elapsed());
    let arr = |rows: Vec<Vec<Json>>| Json::Array(rows.into_iter().map(Json::Array).collect());
    let out = Json::Object(vec![
        (
            "metadata_objects".into(),
            arr(d
                .objects
                .iter()
                .map(|r| {
                    vec![
                        s(&r.full_name),
                        s(&r.meta_type),
                        s(&r.name),
                        o(&r.synonym),
                        o(&r.attributes_json),
                        o(&r.synonyms_json),
                        s(&r.sub_config),
                    ]
                })
                .collect()),
        ),
        (
            "data_links".into(),
            arr(d
                .data_links
                .iter()
                .map(|r| {
                    vec![
                        s(&r.from_object),
                        s(&r.from_path),
                        s(&r.to_object),
                        s(&r.link_kind),
                        b(r.is_composite),
                        b(r.is_universal),
                        s(&r.to_object_key),
                    ]
                })
                .collect()),
        ),
        (
            "metadata_parse_issues".into(),
            arr(d
                .parse_issues
                .iter()
                .map(|r| vec![s(&r.path), s(&r.layer), s(&r.owner), s(&r.message)])
                .collect()),
        ),
        (
            "metadata_forms".into(),
            arr(d
                .forms
                .iter()
                .map(|r| {
                    vec![
                        s(&r.owner_full_name),
                        s(&r.form_name),
                        o(&r.handlers_json),
                        s(&r.source_paths_json),
                        o(&r.parse_errors_json),
                    ]
                })
                .collect()),
        ),
        (
            "event_subscriptions".into(),
            arr(d
                .subscriptions
                .iter()
                .map(|r| {
                    vec![
                        s(&r.name),
                        s(&r.event),
                        s(&r.handler_module),
                        s(&r.handler_proc),
                        o(&r.sources_json),
                        s(&r.owner),
                        s(&r.source_path),
                        s(&r.type_sets_json),
                        s(&r.warnings_json),
                        b(r.adopted),
                    ]
                })
                .collect()),
        ),
        (
            "subscription_defined_types".into(),
            arr(d
                .subscription_types
                .iter()
                .map(|r| vec![s(&r.owner), s(&r.name), s(&r.types_json)])
                .collect()),
        ),
        (
            "role_rights".into(),
            arr(d
                .role_rights
                .iter()
                .map(|r| {
                    vec![
                        s(&r.role_name),
                        s(&r.object_name),
                        s(&r.right_name),
                        s(&r.object_name_key),
                    ]
                })
                .collect()),
        ),
        (
            "role_rights_flags".into(),
            arr(d
                .role_flags
                .iter()
                .map(|r| {
                    vec![
                        s(&r.role_name),
                        b(r.set_for_new_objects),
                        b(r.set_for_attributes_by_default),
                        b(r.independent_rights_of_child_objects),
                    ]
                })
                .collect()),
        ),
        (
            "role_rights_details".into(),
            arr(d
                .role_details
                .iter()
                .map(|r| {
                    vec![
                        s(&r.role_name),
                        s(&r.object_name),
                        s(&r.object_name_key),
                        s(&r.right_name),
                        b(r.granted),
                    ]
                })
                .collect()),
        ),
        (
            "dcs_schemas".into(),
            arr(d
                .dcs_schemas
                .iter()
                .map(|r| {
                    vec![
                        s(&r.template_full_name),
                        s(&r.owner_full_name),
                        o(&r.title),
                        o(&r.content_file),
                        o(&r.data_sets_json),
                        o(&r.links_json),
                        o(&r.calculated_fields_json),
                        o(&r.totals_json),
                        o(&r.parameters_json),
                        o(&r.variants_json),
                        n(r.templates_count),
                        n(r.data_sets_count),
                        n(r.fields_count),
                        n(r.links_count),
                        n(r.calculated_fields_count),
                        n(r.totals_count),
                        n(r.parameters_count),
                        n(r.variants_count),
                        o(&r.nested_schemas_json),
                    ]
                })
                .collect()),
        ),
        (
            "dcs_datasets".into(),
            arr(d
                .dcs_datasets
                .iter()
                .map(|r| {
                    vec![
                        s(&r.template_full_name),
                        s(&r.data_set_name),
                        s(&r.kind),
                        o(&r.data_source),
                        o(&r.object_name),
                        o(&r.query_text),
                        o(&r.fields_json),
                        s(&r.parent_set),
                        r.parent.map(n).unwrap_or(Json::Null),
                        s(&r.nested_schema),
                    ]
                })
                .collect()),
        ),
    ]);
    std::fs::write(&args[2], out.to_text()).unwrap();
}
