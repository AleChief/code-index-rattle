//! ci_bsl_meta_reference КОРЕНЬ СПИСОК_ФАЙЛОВ: таблицы ci_bsl_meta строками JSON.
use ci_base::index::{FileEntry, Index};
use ci_bsl_base::BslData;
use ci_json::Json;

fn opt(v: &Option<String>) -> Json {
    match v {
        Some(s) => Json::text(s),
        None => Json::Null,
    }
}
fn b(v: bool) -> Json {
    Json::Int(v as i64)
}
fn t(v: &str) -> Json {
    Json::text(v)
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let list = std::fs::read_to_string(&a[2]).unwrap();
    let files = list
        .lines()
        .filter(|l| !l.is_empty())
        .map(|p| FileEntry {
            path: p.to_string(),
            ..FileEntry::default()
        })
        .collect();
    let index = Index::build(a[1].clone(), files);
    let mut d = BslData::default();
    let started = std::time::Instant::now();
    ci_bsl_meta::collect(&index, &mut d);
    eprintln!("collect: {:?}", started.elapsed());
    let out = |table: &str, row: Vec<Json>| {
        println!(
            "{}",
            Json::Array(vec![t(table), Json::Array(row)]).to_text()
        );
    };
    for r in &d.objects {
        out(
            "metadata_objects",
            vec![
                t(&r.full_name),
                t(&r.meta_type),
                t(&r.name),
                opt(&r.synonym),
                opt(&r.attributes_json),
                opt(&r.synonyms_json),
                t(&r.sub_config),
            ],
        );
    }
    for r in &d.data_links {
        out(
            "data_links",
            vec![
                t(&r.from_object),
                t(&r.from_path),
                t(&r.to_object),
                t(&r.link_kind),
                b(r.is_composite),
                b(r.is_universal),
                t(&r.to_object_key),
            ],
        );
    }
    for r in &d.modules {
        out(
            "metadata_modules",
            vec![
                t(&r.full_name),
                t(&r.object_name),
                t(&r.module_type),
                t(&r.object_id),
                t(&r.property_id),
                opt(&r.config_version),
                opt(&r.code_path),
                opt(&r.extension_name),
            ],
        );
    }
    for r in &d.manifest {
        out(
            "config_manifest",
            vec![t(&r.area), t(&r.full_name), t(&r.config_version)],
        );
    }
    for r in &d.parse_issues {
        out(
            "metadata_parse_issues",
            vec![t(&r.path), t(&r.layer), t(&r.owner), t(&r.message)],
        );
    }
}
