//! Данные конфигурации 1С: по одной структуре на таблицу SQLite оригинала
//! (`crates/bsl-extension/src/schema.rs`), имена полей — как у колонок.
//!
//! Колонки `*_json` хранят тот же текст JSON, что и оригинал: так таблицы
//! сравниваются с эталоном построчно. Колонок `id` и `repo` нет.

mod name;
pub mod nfc;
mod nfc_tables;

pub use name::{Name, Pool, text_of};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct EventSubscription {
    pub name: String,
    pub event: String,
    pub handler_module: String,
    pub handler_proc: String,
    pub sources_json: Option<String>,
    pub owner: String,
    pub source_path: String,
    pub type_sets_json: String,
    pub warnings_json: String,
    pub adopted: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SubscriptionDefinedType {
    pub owner: String,
    pub name: String,
    pub types_json: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MetadataModule {
    pub full_name: String,
    pub object_name: String,
    pub module_type: String,
    pub object_id: String,
    pub property_id: String,
    pub config_version: Option<String>,
    pub code_path: Option<String>,
    pub extension_name: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MetadataObject {
    pub full_name: String,
    pub meta_type: String,
    pub name: String,
    pub synonym: Option<String>,
    pub attributes_json: Option<String>,
    pub synonyms_json: Option<String>,
    /// `''` — базовая конфигурация, `Extensions/<EF_X>` — собственный объект расширения.
    pub sub_config: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ConfigManifest {
    pub area: String,
    pub full_name: String,
    pub config_version: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MetadataForm {
    pub owner_full_name: String,
    pub form_name: String,
    pub handlers_json: Option<String>,
    pub source_paths_json: String,
    pub parse_errors_json: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CallGraphEdge {
    pub caller_proc_key: Name,
    pub callee_proc_name: Name,
    pub callee_proc_key: Option<Name>,
    pub call_type: Name,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExportedProc {
    pub path: Name,
    pub name: Name,
    pub kind: Name,
    pub owner: Option<Name>,
    pub folder: Option<Name>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DataLink {
    pub from_object: String,
    pub from_path: String,
    pub to_object: String,
    pub link_kind: String,
    pub is_composite: bool,
    pub is_universal: bool,
    pub to_object_key: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DirectEdgeFile {
    pub caller: Name,
    pub callee: Name,
    pub source_file: Name,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModuleVariableUser {
    pub file: Name,
    pub caller: Name,
    pub qualifier: Name,
    pub literal: Name,
    pub variable: Name,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RoleRight {
    pub role_name: String,
    pub object_name: String,
    pub right_name: String,
    pub object_name_key: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RoleRightsFlags {
    pub role_name: String,
    pub set_for_new_objects: bool,
    pub set_for_attributes_by_default: bool,
    pub independent_rights_of_child_objects: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RoleRightsDetail {
    pub role_name: String,
    pub object_name: String,
    pub object_name_key: String,
    pub right_name: String,
    pub granted: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MetadataParseIssue {
    pub path: String,
    pub layer: String,
    pub owner: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CodeUsage {
    pub object_ref: Name,
    pub object_ref_key: Name,
    pub member_path: Option<Name>,
    pub usage_kind: Name,
    pub file_path: Name,
    pub line: usize,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DcsSchema {
    pub template_full_name: String,
    pub owner_full_name: String,
    pub title: Option<String>,
    pub content_file: Option<String>,
    pub data_sets_json: Option<String>,
    pub links_json: Option<String>,
    pub calculated_fields_json: Option<String>,
    pub totals_json: Option<String>,
    pub parameters_json: Option<String>,
    pub variants_json: Option<String>,
    pub templates_count: usize,
    pub data_sets_count: usize,
    pub fields_count: usize,
    pub links_count: usize,
    pub calculated_fields_count: usize,
    pub totals_count: usize,
    pub parameters_count: usize,
    pub variants_count: usize,
    pub nested_schemas_json: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DcsDataset {
    pub template_full_name: String,
    pub data_set_name: String,
    pub kind: String,
    pub data_source: Option<String>,
    pub object_name: Option<String>,
    pub query_text: Option<String>,
    pub fields_json: Option<String>,
    pub parent_set: String,
    /// Номер родителя в `BslData::dcs_datasets`.
    pub parent: Option<usize>,
    pub nested_schema: String,
}

/// Строка таблицы `procedure_enrichment`: поисковые слова процедуры.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProcedureTerms {
    /// `<путь>::<имя>`.
    pub proc_key: Name,
    pub terms: Name,
    /// `mech:…` у слов, посчитанных по имени и комментарию, иначе — имя модели.
    pub signature: Name,
}

impl ProcedureTerms {
    /// Слова получены от модели.
    pub fn is_enriched(&self) -> bool {
        !self.signature.starts_with("mech:")
    }
}

/// Файл репозитория, от которого зависят данные, и сколько в других таблицах строк от него.
/// Строки одного файла идут подряд, файлы — по путям.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SourceFile {
    pub path: Name,
    pub content_hash: Name,
    pub language: Name,
    /// Признаки файла и версия разбора кода.
    pub marks: usize,
    /// Что, кроме процедур, видят из файла все модули: фабрики модулей общего модуля или
    /// экспортные переменные модуля приложения.
    pub shared: Option<Name>,
    pub procedures: usize,
    pub exports: usize,
    pub direct: usize,
    pub users: usize,
    /// Прямые вызовы в графе. Перед ними в `call_graph` рёбра подписок, форм и расширений.
    pub edges: usize,
    /// После обращений всех модулей в `code_usages` идут обращения из XML.
    pub usages: usize,
    /// После слов всех файлов идут слова от модели для пропавших процедур.
    pub terms: usize,
}

/// Процедура файла: то, что о ней нужно вызовам из других файлов.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Procedure {
    pub name: Name,
    pub is_exported: bool,
    /// Перехватчик расширения.
    pub is_override: bool,
}

/// Всё, что известно о конфигурации. Порядок строк в списках — порядок вставки оригинала.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BslData {
    // Заполняет ci_bsl_meta.
    pub modules: Vec<MetadataModule>,
    pub objects: Vec<MetadataObject>,
    pub manifest: Vec<ConfigManifest>,
    /// Пишут и ci_bsl_meta (реквизиты), и ci_bsl_parts (подсистемы, планы обмена, опции).
    pub data_links: Vec<DataLink>,
    pub parse_issues: Vec<MetadataParseIssue>,
    // Заполняет ci_bsl_parts.
    pub forms: Vec<MetadataForm>,
    pub subscriptions: Vec<EventSubscription>,
    pub subscription_types: Vec<SubscriptionDefinedType>,
    pub role_rights: Vec<RoleRight>,
    pub role_flags: Vec<RoleRightsFlags>,
    pub role_details: Vec<RoleRightsDetail>,
    pub dcs_schemas: Vec<DcsSchema>,
    pub dcs_datasets: Vec<DcsDataset>,
    // Заполняет ci_bsl_graph.
    pub call_graph: Vec<CallGraphEdge>,
    pub exported_procs: Vec<ExportedProc>,
    pub direct_edge_files: Vec<DirectEdgeFile>,
    pub module_variable_users: Vec<ModuleVariableUser>,
    pub code_usages: Vec<CodeUsage>,
    pub files: Vec<SourceFile>,
    pub procedures: Vec<Procedure>,
}

/// Регистронезависимый ключ (кириллица тоже).
pub fn key(name: &str) -> String {
    name.to_lowercase()
}
