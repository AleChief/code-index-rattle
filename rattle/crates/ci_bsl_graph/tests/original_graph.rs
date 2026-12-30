//! Графы из собственных тестов оригинала: каждая база, которую они собирали, записана вместе
//! с итоговыми таблицами. Как получены — в `DIFFERENCES.md`.

use ci_base::index::{Category, FileEntry, Index};
use ci_base::types::{ParsedCall, ParsedFunction, ParsedVariable};
use ci_bsl_base::{
    BslData, EventSubscription, MetadataForm, MetadataModule, MetadataObject, text_of,
};
use ci_json::Json;
use std::collections::BTreeMap;

const CASES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/graphs.jsonl");

type Row = Vec<Option<String>>;

fn rows(case: &Json, table: &str) -> Vec<Row> {
    let mut out = Vec::new();
    let Some(found) = case.get(table).and_then(|rows| rows.as_array()) else {
        return out;
    };
    for row in found {
        let mut cells = Vec::new();
        for cell in row.as_array().unwrap() {
            cells.push(match cell {
                Json::Null => None,
                Json::String(text) => Some(text.clone()),
                other => Some(other.to_text()),
            });
        }
        out.push(cells);
    }
    out
}

fn text(row: &Row, at: usize) -> String {
    row[at].clone().unwrap()
}

fn index(case: &Json) -> Index {
    let mut files: BTreeMap<String, FileEntry> = BTreeMap::new();
    for row in rows(case, "files") {
        let (path, language) = (text(&row, 1), text(&row, 2));
        let category = Category::Code;
        files.insert(
            text(&row, 0),
            FileEntry {
                path,
                language,
                category,
                ..FileEntry::default()
            },
        );
    }
    for row in rows(case, "functions") {
        let function = ParsedFunction {
            name: text(&row, 1),
            line_start: text(&row, 2).parse().unwrap(),
            args: row[3].clone(),
            docstring: row[4].clone(),
            body: text(&row, 5),
            override_type: row[6].clone(),
            override_target: row[7].clone(),
            ..ParsedFunction::default()
        };
        files
            .get_mut(&text(&row, 0))
            .unwrap()
            .parsed
            .functions
            .push(function);
    }
    for row in rows(case, "calls") {
        let line = text(&row, 3).parse().unwrap();
        let call = ParsedCall {
            caller: text(&row, 1),
            callee: text(&row, 2),
            line,
        };
        files
            .get_mut(&text(&row, 0))
            .unwrap()
            .parsed
            .calls
            .push(call);
    }
    for row in rows(case, "variables") {
        let variable = ParsedVariable {
            name: text(&row, 1),
            value: row[2].clone(),
            line: 0,
        };
        files
            .get_mut(&text(&row, 0))
            .unwrap()
            .parsed
            .variables
            .push(variable);
    }
    Index::build(String::new(), files.into_values().collect())
}

fn metadata(case: &Json) -> BslData {
    let mut data = BslData::default();
    for row in rows(case, "modules") {
        data.modules.push(MetadataModule {
            full_name: text(&row, 0),
            object_name: text(&row, 1),
            module_type: text(&row, 2),
            code_path: row[3].clone(),
            extension_name: row[4].clone(),
            ..MetadataModule::default()
        });
    }
    for row in rows(case, "objects") {
        let (full_name, synonym) = (text(&row, 0), row[1].clone());
        data.objects.push(MetadataObject {
            full_name,
            synonym,
            ..MetadataObject::default()
        });
    }
    for row in rows(case, "forms") {
        data.forms.push(MetadataForm {
            owner_full_name: text(&row, 0),
            form_name: text(&row, 1),
            handlers_json: row[2].clone(),
            source_paths_json: text(&row, 3),
            ..MetadataForm::default()
        });
    }
    for row in rows(case, "subscriptions") {
        data.subscriptions.push(EventSubscription {
            event: text(&row, 0),
            handler_module: text(&row, 1),
            handler_proc: text(&row, 2),
            ..EventSubscription::default()
        });
    }
    data
}

fn cells(values: &[&str]) -> Row {
    values.iter().map(|value| Some(value.to_string())).collect()
}

fn built(data: &BslData, table: &str) -> Vec<Row> {
    let mut out = Vec::new();
    match table {
        "call_graph" => {
            for r in &data.call_graph {
                let mut row = cells(&[&r.caller_proc_key, &r.callee_proc_name]);
                row.push(text_of(&r.callee_proc_key).map(str::to_string));
                row.push(Some(r.call_type.to_string()));
                out.push(row);
            }
        }
        "exported_procs" => {
            for r in &data.exported_procs {
                let mut row = cells(&[&r.path, &r.name, &r.kind]);
                row.push(text_of(&r.owner).map(str::to_string));
                row.push(text_of(&r.folder).map(str::to_string));
                out.push(row);
            }
        }
        "direct_edge_files" => {
            for r in &data.direct_edge_files {
                out.push(cells(&[&r.caller, &r.callee, &r.source_file]));
            }
        }
        _ => {
            for r in &data.module_variable_users {
                out.push(cells(&[
                    &r.file,
                    &r.caller,
                    &r.qualifier,
                    &r.literal,
                    &r.variable,
                ]));
            }
        }
    }
    out
}

/// Строки одной стороны, которых нет у другой.
fn only_in(one: &[Row], other: &[Row]) -> Vec<Row> {
    one.iter()
        .filter(|row| !other.contains(row))
        .cloned()
        .collect()
}

#[test]
fn graphs_match_the_original() {
    let only = std::env::var("CASE_TEST").unwrap_or_default();
    let mut failures = Vec::new();
    let mut count = 0;
    let mut compared: BTreeMap<&str, usize> = BTreeMap::new();
    for line in std::fs::read_to_string(CASES).unwrap().lines() {
        let case = Json::parse(line).unwrap();
        let name = case.get("test").unwrap().as_str().unwrap().to_string();
        if !name.contains(&only) {
            continue;
        }
        count += 1;
        let mut data = metadata(&case);
        ci_bsl_graph::collect(&index(&case), &mut data);
        for table in [
            "call_graph",
            "exported_procs",
            "direct_edge_files",
            "module_variable_users",
        ] {
            let (mut ours, mut theirs) = (built(&data, table), rows(&case, table));
            ours.sort();
            theirs.sort();
            *compared.entry(table).or_default() += theirs.len();
            if ours != theirs {
                let (extra, lost) = (only_in(&ours, &theirs), only_in(&theirs, &ours));
                failures.push(format!(
                    "{name} #{count} {table}\n  лишние {extra:?}\n  нет {lost:?}"
                ));
            }
        }
    }
    println!(
        "графов {count}, строк {compared:?}, расхождений {}",
        failures.len()
    );
    assert!(count > 0 && failures.is_empty(), "{}", failures.join("\n"));
}
