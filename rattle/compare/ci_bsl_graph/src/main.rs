//! Строит таблицы графа по выгрузке `reference.py` и пишет их строками JSON.

use ci_base::index::{Category, FileEntry, Index};
use ci_base::types::{ParsedCall, ParsedFunction, ParsedVariable};
use ci_bsl_base::{BslData, EventSubscription, MetadataForm, MetadataModule, MetadataObject};
use ci_json::Json;
use std::fmt::Write;

fn optional(item: &Json, field: &str) -> Option<String> {
    item.get(field)
        .and_then(|value| value.as_str())
        .map(|text| text.to_string())
}

fn text(item: &Json, field: &str) -> String {
    optional(item, field).unwrap_or_default()
}

fn list<'a>(item: &'a Json, field: &str) -> &'a [Json] {
    item.get(field)
        .and_then(|value| value.as_array())
        .expect("список")
}

fn file_entry(item: &Json) -> FileEntry {
    let mut file = FileEntry {
        path: text(item, "path"),
        language: text(item, "language"),
        category: Category::Code,
        content: text(item, "content"),
        ..FileEntry::default()
    };
    for row in list(item, "functions") {
        file.parsed.functions.push(ParsedFunction {
            name: text(row, "name"),
            line_start: row
                .get("line_start")
                .and_then(|line| line.as_i64())
                .unwrap_or(0) as usize,
            args: optional(row, "args"),
            docstring: optional(row, "docstring"),
            body: text(row, "body"),
            override_type: optional(row, "override_type"),
            override_target: optional(row, "override_target"),
            ..ParsedFunction::default()
        });
    }
    for row in list(item, "calls") {
        let (caller, callee) = (text(row, "caller"), text(row, "callee"));
        file.parsed.calls.push(ParsedCall {
            caller,
            callee,
            line: 0,
        });
    }
    for row in list(item, "variables") {
        let (name, value) = (text(row, "name"), optional(row, "value"));
        file.parsed.variables.push(ParsedVariable {
            name,
            value,
            line: 0,
        });
    }
    file
}

fn metadata(meta: &Json) -> BslData {
    let mut data = BslData::default();
    for row in list(meta, "modules") {
        data.modules.push(MetadataModule {
            full_name: text(row, "full_name"),
            object_name: text(row, "object_name"),
            module_type: text(row, "module_type"),
            code_path: optional(row, "code_path"),
            extension_name: optional(row, "extension_name"),
            ..MetadataModule::default()
        });
    }
    for row in list(meta, "objects") {
        data.objects.push(MetadataObject {
            full_name: text(row, "full_name"),
            synonym: optional(row, "synonym"),
            ..MetadataObject::default()
        });
    }
    for row in list(meta, "forms") {
        data.forms.push(MetadataForm {
            owner_full_name: text(row, "owner_full_name"),
            form_name: text(row, "form_name"),
            handlers_json: optional(row, "handlers_json"),
            source_paths_json: text(row, "source_paths_json"),
            ..MetadataForm::default()
        });
    }
    for row in list(meta, "subscriptions") {
        data.subscriptions.push(EventSubscription {
            event: text(row, "event"),
            handler_module: text(row, "handler_module"),
            handler_proc: text(row, "handler_proc"),
            ..EventSubscription::default()
        });
    }
    data
}

fn row(out: &mut String, table: &str, values: &[Option<&str>], line: Option<usize>) {
    let mut items = vec![Json::String(table.to_string())];
    for value in values {
        items.push(match value {
            Some(text) => Json::String(text.to_string()),
            None => Json::Null,
        });
    }
    if let Some(line) = line {
        items.push(Json::Int(line as i64));
    }
    writeln!(out, "{}", Json::Array(items).to_text()).expect("запись в строку");
}

fn write_tables(data: &BslData, out: &mut String) {
    for r in &data.call_graph {
        let (caller, callee) = (r.caller_proc_key.as_str(), r.callee_proc_name.as_str());
        let key = r.callee_proc_key.as_deref();
        row(
            out,
            "call_graph",
            &[Some(caller), Some(callee), key, Some(&r.call_type)],
            None,
        );
    }
    for r in &data.exported_procs {
        let (path, name) = (Some(r.path.as_str()), Some(r.name.as_str()));
        let (owner, folder) = (r.owner.as_deref(), r.folder.as_deref());
        row(
            out,
            "exported_procs",
            &[path, name, Some(&r.kind), owner, folder],
            None,
        );
    }
    for r in &data.direct_edge_files {
        let (caller, callee) = (r.caller.as_str(), r.callee.as_str());
        row(
            out,
            "direct_edge_files",
            &[Some(caller), Some(callee), Some(&r.source_file)],
            None,
        );
    }
    for r in &data.module_variable_users {
        let (file, caller) = (Some(r.file.as_str()), Some(r.caller.as_str()));
        let (literal, variable) = (Some(r.literal.as_str()), Some(r.variable.as_str()));
        let values = [file, caller, Some(r.qualifier.as_str()), literal, variable];
        row(out, "module_variable_users", &values, None);
    }
    for r in &data.code_usages {
        let (object, key) = (Some(r.object_ref.as_str()), Some(r.object_ref_key.as_str()));
        let (kind, path) = (Some(r.usage_kind.as_str()), Some(r.file_path.as_str()));
        let values = [object, key, r.member_path.as_deref(), kind, path];
        row(out, "code_usages", &values, Some(r.line));
    }
}

/// Процессорное время процесса в секундах: на занятой машине оно устойчивее часов.
fn cpu() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let ticks = stat
        .rsplit(')')
        .next()
        .and_then(|rest| rest.split_whitespace().nth(11))
        .and_then(|ticks| ticks.parse::<f64>().ok())
        .unwrap_or_default();
    ticks / 100.0
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let source = std::fs::read_to_string(&args[1]).expect("вход");
    let mut lines = source.lines();
    let meta = Json::parse(lines.next().expect("метаданные")).expect("JSON метаданных");
    let mut data = metadata(&meta);
    let files = lines
        .map(|line| file_entry(&Json::parse(line).expect("JSON файла")))
        .collect();
    let index = Index::build(text(&meta, "root"), files);

    let start = cpu();
    ci_bsl_graph::usages::xml_usages(&index);
    eprintln!("обращения в XML: {:.2} с процессора", cpu() - start);
    let start = cpu();
    ci_bsl_graph::collect(&index, &mut data);
    eprintln!("всё вместе: {:.2} с процессора", cpu() - start);
    let start = cpu();
    let terms = ci_bsl_graph::terms::procedure_terms(&index, &mut data);
    eprintln!("термины: {:.2} с процессора", cpu() - start);

    let mut out = String::new();
    write_tables(&data, &mut out);
    for r in &terms {
        row(
            &mut out,
            "terms",
            &[Some(&r.proc_key), Some(&r.terms), Some(&r.signature)],
            None,
        );
    }
    std::fs::write(&args[2], out).expect("выход");
}
