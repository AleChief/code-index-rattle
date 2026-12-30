//! `Index` и `BslData` из строк таблиц SQLite оригинала.
#![allow(dead_code)]

use ci_base::index::{Category, FileEntry, Index, Ref};
use ci_base::types::{ParsedCall, ParsedClass, ParsedFunction, ParsedImport, ParsedVariable};
use ci_bsl_base::*;
use ci_bsl_graph::terms::ProcedureTerms;
use ci_bsl_tools::{BslRepo, declarative_bindings, form_bindings};
use ci_json::Json;
use ci_tools::bindings::Bindings;
use std::collections::HashMap;

/// Строка таблицы: значения по именам колонок. Колонки, которой нет, — `NULL`.
pub struct Row<'a> {
    columns: &'a [String],
    cells: &'a [Json],
}

impl Row<'_> {
    fn cell(&self, name: &str) -> &Json {
        let at = self.columns.iter().position(|column| column == name);
        at.and_then(|at| self.cells.get(at)).unwrap_or(&Json::Null)
    }

    fn text(&self, name: &str) -> String {
        self.maybe(name).unwrap_or_default()
    }

    fn maybe(&self, name: &str) -> Option<String> {
        self.cell(name).as_str().map(|text| text.to_string())
    }

    fn int(&self, name: &str) -> i64 {
        self.cell(name).as_i64().unwrap_or(0)
    }

    fn size(&self, name: &str) -> usize {
        self.int(name).max(0) as usize
    }

    fn flag(&self, name: &str) -> bool {
        self.int(name) != 0
    }
}

#[derive(Default)]
pub struct Loader {
    files: Vec<FileEntry>,
    by_id: HashMap<i64, usize>,
    dataset_ids: HashMap<i64, usize>,
    pub data: BslData,
    pub terms: Vec<ProcedureTerms>,
}

impl Loader {
    fn file(&mut self, row: &Row) -> Option<&mut FileEntry> {
        let at = *self.by_id.get(&row.int("file_id"))?;
        self.files.get_mut(at)
    }

    /// Строки таблицы в JSON, имена колонок через пробел.
    pub fn rows(&mut self, table: &str, columns: &str, rows: &str) {
        let columns: Vec<String> = columns.split(' ').map(|name| name.to_string()).collect();
        for row in Json::parse(rows).unwrap().as_array().unwrap() {
            self.add(table, &columns, row.as_array().unwrap());
        }
    }

    pub fn add(&mut self, table: &str, columns: &[String], cells: &[Json]) {
        let row = Row { columns, cells };
        match table {
            "files" => {
                self.by_id.insert(row.int("id"), self.files.len());
                self.files.push(FileEntry {
                    path: row.text("path"),
                    language: row.text("language"),
                    content_hash: row.text("content_hash"),
                    size: row.int("file_size"),
                    mtime: row.int("mtime"),
                    indexed_at: row.text("indexed_at"),
                    lines_total: row.size("lines_total"),
                    ..FileEntry::default()
                });
            }
            "file_contents" | "text_contents" => {
                let code = table == "file_contents";
                if let Some(file) = self.file(&row) {
                    if code {
                        file.category = Category::Code;
                        file.oversize = row.flag("oversize");
                    } else if file.category == Category::Code {
                        file.also_text = true;
                    }
                    if let Some(content) = row.maybe("content_blob") {
                        file.content = content;
                    }
                }
            }
            "functions" => {
                if let Some(file) = self.file(&row) {
                    file.parsed.functions.push(ParsedFunction {
                        name: row.text("name"),
                        qualified_name: row.maybe("qualified_name"),
                        line_start: row.size("line_start"),
                        line_end: row.size("line_end"),
                        args: row.maybe("args"),
                        return_type: row.maybe("return_type"),
                        docstring: row.maybe("docstring"),
                        body: row.text("body"),
                        is_async: row.flag("is_async"),
                        node_hash: row.text("node_hash"),
                        override_type: row.maybe("override_type"),
                        override_target: row.maybe("override_target"),
                    });
                }
            }
            "classes" => {
                if let Some(file) = self.file(&row) {
                    file.parsed.classes.push(ParsedClass {
                        name: row.text("name"),
                        line_start: row.size("line_start"),
                        line_end: row.size("line_end"),
                        ..ParsedClass::default()
                    });
                }
            }
            "imports" => {
                if let Some(file) = self.file(&row) {
                    file.parsed.imports.push(ParsedImport {
                        module: row.maybe("module"),
                        name: row.maybe("name"),
                        alias: row.maybe("alias"),
                        line: row.size("line"),
                        kind: row.text("kind"),
                    });
                }
            }
            "calls" => {
                if let Some(file) = self.file(&row) {
                    file.parsed.calls.push(ParsedCall {
                        caller: row.text("caller"),
                        callee: row.text("callee"),
                        line: row.size("line"),
                    });
                }
            }
            "variables" => {
                if let Some(file) = self.file(&row) {
                    file.parsed.variables.push(ParsedVariable {
                        name: row.text("name"),
                        value: row.maybe("value"),
                        line: row.size("line"),
                    });
                }
            }
            "procedure_enrichment" => {
                // Чужие строки таблицы инструмент не показывает.
                if row.text("repo") == "default" {
                    self.terms.push(ProcedureTerms {
                        proc_key: row.text("proc_key").into(),
                        terms: row.text("terms").into(),
                        signature: row.text("signature").into(),
                    });
                }
            }
            _ => self.add_bsl(table, &row),
        }
    }

    fn add_bsl(&mut self, table: &str, row: &Row) {
        let data = &mut self.data;
        match table {
            "metadata_objects" => data.objects.push(MetadataObject {
                full_name: row.text("full_name"),
                meta_type: row.text("meta_type"),
                name: row.text("name"),
                synonym: row.maybe("synonym"),
                attributes_json: row.maybe("attributes_json"),
                synonyms_json: row.maybe("synonyms_json"),
                sub_config: row.text("sub_config"),
            }),
            "metadata_modules" => data.modules.push(MetadataModule {
                full_name: row.text("full_name"),
                object_name: row.text("object_name"),
                module_type: row.text("module_type"),
                object_id: row.text("object_id"),
                property_id: row.text("property_id"),
                config_version: row.maybe("config_version"),
                code_path: row.maybe("code_path"),
                extension_name: row.maybe("extension_name"),
            }),
            "config_manifest" => data.manifest.push(ConfigManifest {
                area: row.text("area"),
                full_name: row.text("full_name"),
                config_version: row.text("config_version"),
            }),
            "metadata_forms" => data.forms.push(MetadataForm {
                owner_full_name: row.text("owner_full_name"),
                form_name: row.text("form_name"),
                handlers_json: row.maybe("handlers_json"),
                source_paths_json: row.text("source_paths_json"),
                parse_errors_json: row.maybe("parse_errors_json"),
            }),
            "event_subscriptions" => data.subscriptions.push(EventSubscription {
                name: row.text("name"),
                event: row.text("event"),
                handler_module: row.text("handler_module"),
                handler_proc: row.text("handler_proc"),
                sources_json: row.maybe("sources_json"),
                owner: row.text("owner"),
                source_path: row.text("source_path"),
                type_sets_json: row.text("type_sets_json"),
                warnings_json: row.text("warnings_json"),
                adopted: row.flag("adopted"),
            }),
            "subscription_defined_types" => data.subscription_types.push(SubscriptionDefinedType {
                owner: row.text("owner"),
                name: row.text("name"),
                types_json: row.text("types_json"),
            }),
            "proc_call_graph" => data.call_graph.push(CallGraphEdge {
                caller_proc_key: row.text("caller_proc_key").into(),
                callee_proc_name: row.text("callee_proc_name").into(),
                callee_proc_key: row.maybe("callee_proc_key").map(Into::into),
                call_type: row.text("call_type").into(),
            }),
            "exported_procs" => data.exported_procs.push(ExportedProc {
                path: row.text("path").into(),
                name: row.text("name").into(),
                kind: row.text("kind").into(),
                owner: row.maybe("owner").map(Into::into),
                folder: row.maybe("folder").map(Into::into),
            }),
            "data_links" => data.data_links.push(DataLink {
                from_object: row.text("from_object"),
                from_path: row.text("from_path"),
                to_object: row.text("to_object"),
                link_kind: row.text("link_kind"),
                is_composite: row.flag("is_composite"),
                is_universal: row.flag("is_universal"),
                to_object_key: row.text("to_object_key"),
            }),
            "direct_edge_files" => data.direct_edge_files.push(DirectEdgeFile {
                caller: row.text("caller").into(),
                callee: row.text("callee").into(),
                source_file: row.text("source_file").into(),
            }),
            "module_variable_users" => data.module_variable_users.push(ModuleVariableUser {
                file: row.text("file").into(),
                caller: row.text("caller").into(),
                qualifier: row.text("qualifier").into(),
                literal: row.text("literal").into(),
                variable: row.text("variable").into(),
            }),
            "role_rights" => data.role_rights.push(RoleRight {
                role_name: row.text("role_name"),
                object_name: row.text("object_name"),
                right_name: row.text("right_name"),
                object_name_key: row.text("object_name_key"),
            }),
            "role_rights_flags" => data.role_flags.push(RoleRightsFlags {
                role_name: row.text("role_name"),
                set_for_new_objects: row.flag("set_for_new_objects"),
                set_for_attributes_by_default: row.flag("set_for_attributes_by_default"),
                independent_rights_of_child_objects: row
                    .flag("independent_rights_of_child_objects"),
            }),
            "role_rights_details" => data.role_details.push(RoleRightsDetail {
                role_name: row.text("role_name"),
                object_name: row.text("object_name"),
                object_name_key: row.text("object_name_key"),
                right_name: row.text("right_name"),
                granted: row.flag("granted"),
            }),
            "metadata_parse_issues" => data.parse_issues.push(MetadataParseIssue {
                path: row.text("path"),
                layer: row.text("layer"),
                owner: row.text("owner"),
                message: row.text("message"),
            }),
            "metadata_code_usages" => data.code_usages.push(CodeUsage {
                object_ref: row.text("object_ref").into(),
                object_ref_key: row.text("object_ref_key").into(),
                member_path: row.maybe("member_path").map(Into::into),
                usage_kind: row.text("usage_kind").into(),
                file_path: row.text("file_path").into(),
                line: row.size("line"),
            }),
            "dcs_schemas" => data.dcs_schemas.push(DcsSchema {
                template_full_name: row.text("template_full_name"),
                owner_full_name: row.text("owner_full_name"),
                title: row.maybe("title"),
                content_file: row.maybe("content_file"),
                data_sets_json: row.maybe("data_sets_json"),
                links_json: row.maybe("links_json"),
                calculated_fields_json: row.maybe("calculated_fields_json"),
                totals_json: row.maybe("totals_json"),
                parameters_json: row.maybe("parameters_json"),
                variants_json: row.maybe("variants_json"),
                templates_count: row.size("templates_count"),
                data_sets_count: row.size("data_sets_count"),
                fields_count: row.size("fields_count"),
                links_count: row.size("links_count"),
                calculated_fields_count: row.size("calculated_fields_count"),
                totals_count: row.size("totals_count"),
                parameters_count: row.size("parameters_count"),
                variants_count: row.size("variants_count"),
                nested_schemas_json: row.maybe("nested_schemas_json"),
            }),
            "dcs_datasets" => {
                let parent = row.cell("parent_id").as_i64();
                let parent = parent.and_then(|id| self.dataset_ids.get(&id).copied());
                self.dataset_ids
                    .insert(row.int("id"), data.dcs_datasets.len());
                data.dcs_datasets.push(DcsDataset {
                    template_full_name: row.text("template_full_name"),
                    data_set_name: row.text("data_set_name"),
                    kind: row.text("kind"),
                    data_source: row.maybe("data_source"),
                    object_name: row.maybe("object_name"),
                    query_text: row.maybe("query_text"),
                    fields_json: row.maybe("fields_json"),
                    parent_set: row.text("parent_set"),
                    parent,
                    nested_schema: row.text("nested_schema"),
                });
            }
            _ => {}
        }
    }

    pub fn finish(self, root: &str) -> Tables {
        let index = Index::build(root.to_string(), self.files);
        Tables {
            index,
            data: ci_bsl_store::build(&self.data, &self.terms, &[0; 32], &[]).unwrap(),
        }
    }
}

/// Всё, из чего складывается `BslRepo`.
pub struct Tables {
    pub index: Index,
    pub data: ci_bsl_store::Tables,
}

impl Tables {
    pub fn repo(&self) -> BslRepo<'_> {
        BslRepo {
            alias: "default",
            index: &self.index,
            data: &self.data,
        }
    }
}

/// Вызовы строками: путь, вызывающая, вызов и строка.
fn records(repo: &BslRepo, calls: Vec<Ref>) -> Json {
    let mut out = Vec::new();
    for at in calls {
        let file = &repo.index.files[at.file];
        let calls = repo.index.calls(at.file);
        let call = calls.get(at.item).unwrap();
        out.push(Json::Object(vec![
            ("callee".to_string(), Json::text(call.callee)),
            ("caller".to_string(), Json::text(call.caller)),
            ("line".to_string(), Json::Int(call.line as i64)),
            ("path".to_string(), Json::String(file.path.clone())),
        ]));
    }
    Json::Array(out)
}

/// Аргументы привязок записаны по именам в тестах оригинала и по порядку в `compare.py`.
fn argument(args: &Json, name: &str, place: usize) -> String {
    let value = match args {
        Json::Array(items) => items.get(place),
        _ => args.get(name),
    };
    value
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string()
}

fn binding(repo: &BslRepo, kind: &str, args: &Json) -> Json {
    let index = repo.index;
    let is_list = matches!(args, Json::Array(_));
    let name = argument(args, "name", 0);
    let path = argument(args, "path", 1);
    match kind {
        "declarative_callers" => {
            let mut found = repo.declarative_callers(index, &name);
            repo.add_event_xml(index, &mut found);
            Json::Array(found)
        }
        "declarative_bindings" => Json::Array(repo.declarative_callers(index, &name)),
        "form_bindings" => Json::Array(form_bindings::form_bindings(repo, &name)),
        "form_bindings_of_module" => {
            Json::Array(form_bindings::form_bindings_of_module(repo, &name, &path))
        }
        "scheduled_job_bindings" => Json::Array(declarative_bindings::scheduled_job_bindings(
            repo, &path, &name,
        )),
        "bindings_of_definition" => Json::Array(repo.bindings_of_definition(index, &name, &path)),
        "function_overrides" => Json::Array(repo.function_overrides(index, &name, &path)),
        "indexed_entry_points" => Json::Array(repo.indexed_entry_points(index, &name, &path)),
        "indirect_call_hint" => match repo.indirect_call_hint(index, &name) {
            Some(hint) => Json::String(hint),
            None => Json::Null,
        },
        "qualified_callers" => records(repo, repo.qualified_callers(index, &name)),
        "callers_of_definition" => records(repo, repo.callers_of_definition(index, &name, &path)),
        "resolved_callers" => {
            let accepted = args.get("accept").map(|paths| paths.as_array().unwrap());
            let accept = |found: &str| match &accepted {
                Some(paths) => paths.iter().any(|path| path.as_str() == Some(found)),
                None => found.contains(path.as_str()),
            };
            records(repo, repo.resolved_callers(index, &name, &accept).unwrap())
        }
        "bound_callees" => {
            let caller = argument(args, "caller", 1);
            let path = argument(args, "path", 0);
            let mut rows = Vec::new();
            let mut fields = Vec::new();
            for (callee, (path, name)) in repo.bound_callees(index, &path, &caller) {
                let address = Json::Array(vec![Json::String(path), Json::String(name)]);
                fields.push((callee.clone(), address.clone()));
                rows.push((
                    callee.clone(),
                    Json::Array(vec![Json::String(callee), address]),
                ));
            }
            rows.sort_by(|a, b| a.0.cmp(&b.0));
            match is_list {
                true => Json::Array(rows.into_iter().map(|row| row.1).collect()),
                false => Json::Object(fields),
            }
        }
        _ => Json::Null,
    }
}

/// Ответ порта на вызов инструмента (`get_data_links`) или привязки (`fn:bound_callees`).
pub fn answer(repo: &BslRepo, kind: &str, args: &Json) -> Json {
    match kind.strip_prefix("fn:") {
        Some(kind) => binding(repo, kind, args),
        None => ci_bsl_tools::execute(repo, kind, args, &ci_tools::Limits::standard())
            .unwrap_or(Json::Null),
    }
}

/// Аргументы, какими их получает инструмент: имя объекта под чужим ключом сервер переносит
/// в объявленный параметр.
pub fn adopted(tool: &str, args: &Json) -> Json {
    let mut args = args.clone();
    for spec in ci_bsl_tools::specs() {
        if spec.name == tool {
            ci_bsl_tools::adopt_object_name(tool, &spec.input_schema, &mut args);
        }
    }
    args
}
