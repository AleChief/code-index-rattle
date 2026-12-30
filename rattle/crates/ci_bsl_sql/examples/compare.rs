//! Сверка `bsl_sql` с оригиналом поверх одного и того же index.db.
//!
//! `compare ДАМП ЗАПРОСЫ ЭТАЛОН [all] [cap]`: ДАМП — от `compare/ci_sql/reference.py dump`
//! (`-` — со стандартного ввода), ЗАПРОСЫ — аргументы JSON по строке, ЭТАЛОН — от
//! `reference.py run`. `all` печатает и совпавшие строки, `cap` включает предел ответа.

use ci_base::index::{Category, FileEntry, Index};
use ci_base::types::*;
use ci_bsl_base::*;
use ci_bsl_graph::terms::ProcedureTerms;
use ci_bsl_tools::BslRepo;
use ci_json::Json;
use ci_tools::Limits;
use std::io::{BufRead, BufReader};
use std::time::Instant;

#[derive(Clone)]
enum Cell {
    Null,
    Int(i64),
    Real,
    Text(Vec<u8>),
}

struct Row {
    names: Vec<String>,
    cells: Vec<Cell>,
}

impl Row {
    fn cell(&self, name: &str) -> &Cell {
        match self.names.iter().position(|known| known == name) {
            Some(at) => &self.cells[at],
            None => panic!("в дампе нет столбца {name}"),
        }
    }

    fn opt(&self, name: &str) -> Option<String> {
        match self.cell(name) {
            Cell::Text(text) => Some(String::from_utf8_lossy(text).to_string()),
            Cell::Null => None,
            _ => panic!("столбец {name} — не текст"),
        }
    }

    fn text(&self, name: &str) -> String {
        self.opt(name).unwrap_or_default()
    }

    fn int(&self, name: &str) -> i64 {
        match self.cell(name) {
            Cell::Int(i) => *i,
            _ => panic!("столбец {name} — не целое"),
        }
    }

    fn num(&self, name: &str) -> usize {
        self.int(name) as usize
    }

    fn flag(&self, name: &str) -> bool {
        self.int(name) != 0
    }
}

fn line(input: &mut dyn BufRead) -> String {
    let mut out = String::new();
    input.read_line(&mut out).unwrap();
    out.truncate(out.trim_end_matches('\n').len());
    out
}

fn read_cell(input: &mut dyn BufRead) -> Cell {
    let mut kind = [0];
    input.read_exact(&mut kind).unwrap();
    if kind[0] == b'n' {
        return Cell::Null;
    }
    let number = line(input);
    match kind[0] {
        b'i' => Cell::Int(number.parse().unwrap()),
        b'r' => Cell::Real,
        _ => {
            let mut bytes = vec![0; number.parse().unwrap()];
            input.read_exact(&mut bytes).unwrap();
            Cell::Text(bytes)
        }
    }
}

#[derive(Default)]
struct Loaded {
    files: Vec<FileEntry>,
    data: BslData,
    terms: Vec<ProcedureTerms>,
}

fn core_row(files: &mut [FileEntry], table: &str, r: &Row) {
    let entry = &mut files[r.num("file_id") - 1];
    let parsed = &mut entry.parsed;
    match table {
        "functions" => parsed.functions.push(ParsedFunction {
            name: r.text("name"),
            qualified_name: r.opt("qualified_name"),
            line_start: r.num("line_start"),
            line_end: r.num("line_end"),
            args: r.opt("args"),
            return_type: r.opt("return_type"),
            docstring: r.opt("docstring"),
            body: r.text("body"),
            is_async: r.flag("is_async"),
            node_hash: r.text("node_hash"),
            override_type: r.opt("override_type"),
            override_target: r.opt("override_target"),
        }),
        "classes" => parsed.classes.push(ParsedClass {
            name: r.text("name"),
            line_start: r.num("line_start"),
            line_end: r.num("line_end"),
            bases: r.opt("bases"),
            docstring: r.opt("docstring"),
            body: r.text("body"),
            node_hash: r.text("node_hash"),
        }),
        "imports" => parsed.imports.push(ParsedImport {
            module: r.opt("module"),
            name: r.opt("name"),
            alias: r.opt("alias"),
            line: r.num("line"),
            kind: r.text("kind"),
        }),
        "calls" => parsed.calls.push(ParsedCall {
            caller: r.text("caller"),
            callee: r.text("callee"),
            line: r.num("line"),
        }),
        "variables" => parsed.variables.push(ParsedVariable {
            name: r.text("name"),
            value: r.opt("value"),
            line: r.num("line"),
        }),
        "file_contents" => {
            entry.category = Category::Code;
            entry.oversize = r.flag("oversize");
            entry.content = r.text("content_blob");
        }
        "text_contents" => {
            entry.also_text = entry.category == Category::Code;
            entry.content = r.text("content_blob");
        }
        _ => {
            let missing = Json::parse(&r.text("missing")).unwrap();
            let missing = missing.as_array().unwrap().iter();
            parsed.incomplete = Some(ParseIncomplete {
                reason: r.text("reason"),
                line: matches!(r.cell("line"), Cell::Int(_)).then(|| r.num("line")),
                missing: missing
                    .map(|name| name.as_str().unwrap().to_string())
                    .collect(),
            });
        }
    }
}

fn metadata_row(data: &mut BslData, table: &str, r: &Row) -> bool {
    match table {
        "metadata_objects" => data.objects.push(MetadataObject {
            full_name: r.text("full_name"),
            meta_type: r.text("meta_type"),
            name: r.text("name"),
            synonym: r.opt("synonym"),
            attributes_json: r.opt("attributes_json"),
            synonyms_json: r.opt("synonyms_json"),
            sub_config: r.text("sub_config"),
        }),
        "config_manifest" => data.manifest.push(ConfigManifest {
            area: r.text("area"),
            full_name: r.text("full_name"),
            config_version: r.text("config_version"),
        }),
        "metadata_forms" => data.forms.push(MetadataForm {
            owner_full_name: r.text("owner_full_name"),
            form_name: r.text("form_name"),
            handlers_json: r.opt("handlers_json"),
            source_paths_json: r.text("source_paths_json"),
            parse_errors_json: r.opt("parse_errors_json"),
        }),
        "event_subscriptions" => data.subscriptions.push(EventSubscription {
            name: r.text("name"),
            event: r.text("event"),
            handler_module: r.text("handler_module"),
            handler_proc: r.text("handler_proc"),
            sources_json: r.opt("sources_json"),
            owner: r.text("owner"),
            source_path: r.text("source_path"),
            type_sets_json: r.text("type_sets_json"),
            warnings_json: r.text("warnings_json"),
            adopted: r.flag("adopted"),
        }),
        "subscription_defined_types" => data.subscription_types.push(SubscriptionDefinedType {
            owner: r.text("owner"),
            name: r.text("name"),
            types_json: r.text("types_json"),
        }),
        "metadata_modules" => data.modules.push(MetadataModule {
            full_name: r.text("full_name"),
            object_name: r.text("object_name"),
            module_type: r.text("module_type"),
            object_id: r.text("object_id"),
            property_id: r.text("property_id"),
            config_version: r.opt("config_version"),
            code_path: r.opt("code_path"),
            extension_name: r.opt("extension_name"),
        }),
        "data_links" => data.data_links.push(DataLink {
            from_object: r.text("from_object"),
            from_path: r.text("from_path"),
            to_object: r.text("to_object"),
            link_kind: r.text("link_kind"),
            is_composite: r.flag("is_composite"),
            is_universal: r.flag("is_universal"),
            to_object_key: r.text("to_object_key"),
        }),
        "role_rights" => data.role_rights.push(RoleRight {
            role_name: r.text("role_name"),
            object_name: r.text("object_name"),
            right_name: r.text("right_name"),
            object_name_key: r.text("object_name_key"),
        }),
        "role_rights_flags" => data.role_flags.push(RoleRightsFlags {
            role_name: r.text("role_name"),
            set_for_new_objects: r.flag("set_for_new_objects"),
            set_for_attributes_by_default: r.flag("set_for_attributes_by_default"),
            independent_rights_of_child_objects: r.flag("independent_rights_of_child_objects"),
        }),
        "role_rights_details" => data.role_details.push(RoleRightsDetail {
            role_name: r.text("role_name"),
            object_name: r.text("object_name"),
            object_name_key: r.text("object_name_key"),
            right_name: r.text("right_name"),
            granted: r.flag("granted"),
        }),
        "metadata_parse_issues" => data.parse_issues.push(MetadataParseIssue {
            path: r.text("path"),
            layer: r.text("layer"),
            owner: r.text("owner"),
            message: r.text("message"),
        }),
        _ => return false,
    }
    true
}

fn code_row(data: &mut BslData, table: &str, r: &Row) -> bool {
    match table {
        "proc_call_graph" => data.call_graph.push(CallGraphEdge {
            caller_proc_key: r.text("caller_proc_key").into(),
            callee_proc_name: r.text("callee_proc_name").into(),
            callee_proc_key: r.opt("callee_proc_key").map(Into::into),
            call_type: r.text("call_type").into(),
        }),
        "exported_procs" => data.exported_procs.push(ExportedProc {
            path: r.text("path").into(),
            name: r.text("name").into(),
            kind: r.text("kind").into(),
            owner: r.opt("owner").map(Into::into),
            folder: r.opt("folder").map(Into::into),
        }),
        "direct_edge_files" => data.direct_edge_files.push(DirectEdgeFile {
            caller: r.text("caller").into(),
            callee: r.text("callee").into(),
            source_file: r.text("source_file").into(),
        }),
        "module_variable_users" => data.module_variable_users.push(ModuleVariableUser {
            file: r.text("file").into(),
            caller: r.text("caller").into(),
            qualifier: r.text("qualifier").into(),
            literal: r.text("literal").into(),
            variable: r.text("variable").into(),
        }),
        "metadata_code_usages" => data.code_usages.push(CodeUsage {
            object_ref: r.text("object_ref").into(),
            object_ref_key: r.text("object_ref_key").into(),
            member_path: r.opt("member_path").map(Into::into),
            usage_kind: r.text("usage_kind").into(),
            file_path: r.text("file_path").into(),
            line: r.num("line"),
        }),
        "dcs_schemas" => data.dcs_schemas.push(DcsSchema {
            template_full_name: r.text("template_full_name"),
            owner_full_name: r.text("owner_full_name"),
            title: r.opt("title"),
            content_file: r.opt("content_file"),
            data_sets_json: r.opt("data_sets_json"),
            links_json: r.opt("links_json"),
            calculated_fields_json: r.opt("calculated_fields_json"),
            totals_json: r.opt("totals_json"),
            parameters_json: r.opt("parameters_json"),
            variants_json: r.opt("variants_json"),
            templates_count: r.num("templates_count"),
            data_sets_count: r.num("data_sets_count"),
            fields_count: r.num("fields_count"),
            links_count: r.num("links_count"),
            calculated_fields_count: r.num("calculated_fields_count"),
            totals_count: r.num("totals_count"),
            parameters_count: r.num("parameters_count"),
            variants_count: r.num("variants_count"),
            nested_schemas_json: r.opt("nested_schemas_json"),
        }),
        "dcs_datasets" => data.dcs_datasets.push(DcsDataset {
            template_full_name: r.text("template_full_name"),
            data_set_name: r.text("data_set_name"),
            kind: r.text("kind"),
            data_source: r.opt("data_source"),
            object_name: r.opt("object_name"),
            query_text: r.opt("query_text"),
            fields_json: r.opt("fields_json"),
            parent_set: r.text("parent_set"),
            parent: matches!(r.cell("parent_id"), Cell::Int(_)).then(|| r.num("parent_id") - 1),
            nested_schema: r.text("nested_schema"),
        }),
        _ => return false,
    }
    true
}

fn load(input: &mut dyn BufRead) -> Loaded {
    let mut out = Loaded::default();
    loop {
        let head = line(input);
        let words: Vec<&str> = head.split(' ').collect();
        if words.len() != 4 {
            return out;
        }
        let table = words[1];
        let count: usize = words[2].parse().unwrap();
        let mut names = Vec::new();
        for _ in 0..count {
            names.push(line(input));
        }
        let mut row = Row {
            names,
            cells: Vec::new(),
        };
        for _ in 0..words[3].parse().unwrap() {
            row.cells.clear();
            for _ in 0..count {
                row.cells.push(read_cell(input));
            }
            let r = &row;
            match table {
                "files" => out.files.push(FileEntry {
                    path: r.text("path"),
                    language: r.text("language"),
                    category: Category::Text,
                    also_text: false,
                    content_hash: r.text("content_hash"),
                    size: r.int("file_size"),
                    mtime: r.int("mtime"),
                    indexed_at: r.text("indexed_at"),
                    lines_total: r.num("lines_total"),
                    oversize: false,
                    content: String::new(),
                    marks: Default::default(),
                    parsed: ParseResult::default(),
                }),
                "functions" | "classes" | "imports" | "calls" | "variables" | "file_contents"
                | "text_contents" | "file_parse_issues" => core_row(&mut out.files, table, r),
                "procedure_enrichment" => out.terms.push(ProcedureTerms {
                    proc_key: r.text("proc_key").into(),
                    terms: r.text("terms").into(),
                    signature: r.text("signature").into(),
                }),
                _ if metadata_row(&mut out.data, table, r) => {}
                _ => {
                    code_row(&mut out.data, table, r);
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Verdict {
    /// Ответы равны побайтно.
    Same,
    /// Равны как множества строк.
    AsSet,
    /// Дробные отличаются последним знаком: оригинал разбирает свой ответ через
    /// `serde_json`, а тот читает дробные неточно.
    LastDigit,
    /// Порт отказал, оригинал ответил.
    Unsupported,
    /// Ошибка у обоих, тексты разные.
    OtherError,
    Different,
}

const VERDICTS: [(Verdict, &str); 6] = [
    (Verdict::Same, "совпали"),
    (Verdict::AsSet, "совпали как множества"),
    (Verdict::LastDigit, "дробные отличаются последним знаком"),
    (Verdict::Unsupported, "не поддержано"),
    (Verdict::OtherError, "другой текст ошибки"),
    (Verdict::Different, "РАСХОЖДЕНИЕ"),
];

fn sorted_rows(answer: &Json) -> Option<Json> {
    let mut answer = answer.clone();
    if let Json::Object(fields) = &mut answer {
        for (_, result) in fields {
            if let Json::Object(fields) = result {
                for (key, value) in fields {
                    if let ("rows", Json::Array(rows)) = (key.as_str(), value) {
                        rows.sort_by_key(|row| row.to_text());
                    }
                }
            }
        }
    }
    Some(answer)
}

fn verdict(own: &str, wanted: &str) -> Verdict {
    if own == wanted {
        return Verdict::Same;
    }
    if own.contains("не поддержано в порте") {
        return Verdict::Unsupported;
    }
    let own = Json::parse(own).unwrap();
    let wanted = Json::parse(wanted).unwrap();
    let error = |answer: &Json| {
        answer
            .get("result")
            .is_some_and(|r| r.get("error").is_some())
    };
    if error(&own) && error(&wanted) {
        return Verdict::OtherError;
    }
    if near(&own, &wanted) {
        return Verdict::LastDigit;
    }
    if sorted_rows(&own) == sorted_rows(&wanted) {
        Verdict::AsSet
    } else {
        Verdict::Different
    }
}

fn near(own: &Json, wanted: &Json) -> bool {
    match (own, wanted) {
        (Json::Float(a), Json::Float(b)) => (a - b).abs() <= a.abs() * 5e-16,
        (Json::Array(a), Json::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| near(a, b))
        }
        (Json::Object(a), Json::Object(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.0 == b.0 && near(&a.1, &b.1))
        }
        _ => own == wanted,
    }
}

fn head(text: &str) -> String {
    let mut out: String = text
        .chars()
        .take(if std::env::var("FULL").is_ok() {
            1000000
        } else {
            700
        })
        .collect();
    if out.len() < text.len() {
        out.push('…');
    }
    out
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let start = Instant::now();
    let mut loaded = if args[1] == "-" {
        load(&mut BufReader::new(std::io::stdin()))
    } else {
        load(&mut BufReader::new(std::fs::File::open(&args[1]).unwrap()))
    };
    for file in &mut loaded.files {
        file.parsed.lines_total = file.lines_total;
    }
    let index = Index::build(String::new(), loaded.files);
    let tables = ci_bsl_store::build(&loaded.data, &loaded.terms, &[0; 32], &[]).unwrap();
    let repo = BslRepo {
        alias: "test",
        index: &index,
        data: &tables,
    };
    eprintln!("загружено за {:.1} с", start.elapsed().as_secs_f64());
    let all = args.iter().any(|arg| arg == "all");
    let mut limits = Limits::standard();
    if !args.iter().any(|arg| arg == "cap") {
        limits.response_bytes = 0;
    }
    let queries = std::fs::read_to_string(&args[2]).unwrap();
    let wanted = std::fs::read_to_string(&args[3]).unwrap();
    let mut counts = [0; VERDICTS.len()];
    let mut times = (0.0, 0.0);
    let mut slow = Vec::new();
    let mut number = 0;
    for (query, wanted) in queries.lines().zip(wanted.lines()) {
        number += 1;
        let (theirs, wanted) = wanted.split_once('\t').unwrap();
        let theirs: f64 = theirs.parse().unwrap();
        let arguments = Json::parse(query).unwrap();
        let start = Instant::now();
        let own = ci_bsl_sql::call(&repo, &arguments, &limits).text;
        let ours = start.elapsed().as_secs_f64() * 1000.0;
        times.0 += ours;
        times.1 += theirs;
        slow.push((ours, theirs, number));
        let found = verdict(own.as_str(), wanted);
        let at = VERDICTS.iter().position(|known| known.0 == found).unwrap();
        counts[at] += 1;
        if all || !matches!(found, Verdict::Same | Verdict::AsSet | Verdict::LastDigit) {
            let sql = arguments
                .get("sql")
                .and_then(|sql| sql.as_str())
                .unwrap_or(query);
            println!("{number}. {}: {sql}", VERDICTS[at].1);
            println!(
                "   порт:     {}\n   оригинал: {}",
                head(own.as_str()),
                head(wanted)
            );
        }
    }
    println!("всего {number}");
    for (at, count) in counts.iter().enumerate() {
        println!("{}: {count}", VERDICTS[at].1);
    }
    println!("время: порт {:.0} мс, оригинал {:.0} мс", times.0, times.1);
    slow.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (ours, theirs, number) in slow.iter().take(5) {
        println!("  запрос {number}: порт {ours:.0} мс, оригинал {theirs:.0} мс");
    }
}
