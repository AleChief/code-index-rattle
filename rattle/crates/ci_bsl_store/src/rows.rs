//! Строки таблиц: поле — четыре байта. Текст записан номером, считая с единицы, ноль —
//! значения нет.

use crate::loader::Loader;
use crate::writer::Cells;
use ci_bsl_base::{
    BslData, CallGraphEdge, CodeUsage, ConfigManifest, DataLink, DcsDataset, DcsSchema,
    DirectEdgeFile, EventSubscription, ExportedProc, MetadataForm, MetadataModule, MetadataObject,
    MetadataParseIssue, ModuleVariableUser, Name, Procedure, ProcedureTerms, RoleRight,
    RoleRightsDetail, RoleRightsFlags, SourceFile, SubscriptionDefinedType,
};
use ci_words::dictionary::invalid;
use std::io;

pub trait Field: Sized {
    fn put<'a>(&'a self, out: &mut Cells<'a>);
    fn take(loader: &mut Loader, cell: u32) -> io::Result<Self>;
}

fn number(cell: u32) -> io::Result<u32> {
    match cell.checked_sub(1) {
        Some(number) => Ok(number),
        None => Err(invalid("нет обязательного значения")),
    }
}

impl Field for String {
    fn put<'a>(&'a self, out: &mut Cells<'a>) {
        out.text(self.as_str());
    }

    fn take(loader: &mut Loader, cell: u32) -> io::Result<String> {
        loader.text(number(cell)?)
    }
}

impl Field for Name {
    fn put<'a>(&'a self, out: &mut Cells<'a>) {
        out.text(self.as_str());
    }

    fn take(loader: &mut Loader, cell: u32) -> io::Result<Name> {
        loader.name(number(cell)?)
    }
}

impl Field for bool {
    fn put<'a>(&'a self, out: &mut Cells<'a>) {
        out.put(*self as u32);
    }

    fn take(_: &mut Loader, cell: u32) -> io::Result<bool> {
        match cell {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(invalid("неверный признак")),
        }
    }
}

impl Field for usize {
    fn put<'a>(&'a self, out: &mut Cells<'a>) {
        out.number(*self);
    }

    fn take(_: &mut Loader, cell: u32) -> io::Result<usize> {
        Ok(cell as usize)
    }
}

impl Field for Option<String> {
    fn put<'a>(&'a self, out: &mut Cells<'a>) {
        match self {
            Some(text) => out.text(text.as_str()),
            None => out.put(0),
        }
    }

    fn take(loader: &mut Loader, cell: u32) -> io::Result<Option<String>> {
        match cell.checked_sub(1) {
            Some(number) => Ok(Some(loader.text(number)?)),
            None => Ok(None),
        }
    }
}

impl Field for Option<Name> {
    fn put<'a>(&'a self, out: &mut Cells<'a>) {
        match self {
            Some(name) => out.text(name.as_str()),
            None => out.put(0),
        }
    }

    fn take(loader: &mut Loader, cell: u32) -> io::Result<Option<Name>> {
        match cell.checked_sub(1) {
            Some(number) => Ok(Some(loader.name(number)?)),
            None => Ok(None),
        }
    }
}

/// Номер другой строки той же таблицы. Она всегда раньше: иначе обход вверх мог бы не
/// закончиться.
impl Field for Option<usize> {
    fn put<'a>(&'a self, out: &mut Cells<'a>) {
        match self {
            Some(value) => out.number(value.saturating_add(1)),
            None => out.put(0),
        }
    }

    fn take(loader: &mut Loader, cell: u32) -> io::Result<Option<usize>> {
        match cell.checked_sub(1) {
            Some(value) if value as usize >= loader.current => {
                Err(invalid("родитель строки не раньше неё самой"))
            }
            Some(value) => Ok(Some(value as usize)),
            None => Ok(None),
        }
    }
}

/// Строки всех таблиц.
#[derive(Default)]
pub struct Rows {
    pub data: BslData,
    pub terms: Vec<ProcedureTerms>,
}

/// Строка таблицы.
pub trait Row: Sized {
    /// Номер таблицы: у каждой свой вид строк.
    fn table() -> usize;
    fn list(rows: &mut Rows) -> &mut Vec<Self>;
    /// Полей в строке.
    fn width() -> usize;
    fn put<'a>(&'a self, out: &mut Cells<'a>);
    fn take(loader: &mut Loader, cells: &[u32]) -> io::Result<Self>;
}

/// Пропущенное или лишнее поле — ошибка компиляции: `take` собирает структуру целиком.
macro_rules! rows {
    ($($row:ident = $number:literal in $($list:ident).+ { $($field:ident),+ $(,)? })+) => {
        $(impl Row for $row {
            fn table() -> usize {
                $number
            }

            fn list(rows: &mut Rows) -> &mut Vec<$row> {
                &mut rows.$($list).+
            }

            fn width() -> usize {
                [$(stringify!($field)),+].len()
            }

            fn put<'a>(&'a self, out: &mut Cells<'a>) {
                $(self.$field.put(out);)+
            }

            fn take(loader: &mut Loader, cells: &[u32]) -> io::Result<$row> {
                let mut cells = cells.iter();
                Ok($row { $($field: Field::take(loader, next(&mut cells)?)?),+ })
            }
        })+
    };
}

fn next(cells: &mut std::slice::Iter<u32>) -> io::Result<u32> {
    match cells.next() {
        Some(cell) => Ok(*cell),
        None => Err(invalid("строка таблицы оборвана")),
    }
}

rows! {
    MetadataModule = 0 in data.modules {
        full_name, object_name, module_type, object_id, property_id, config_version, code_path,
        extension_name,
    }
    MetadataObject = 1 in data.objects {
        full_name, meta_type, name, synonym, attributes_json, synonyms_json, sub_config,
    }
    ConfigManifest = 2 in data.manifest { area, full_name, config_version }
    DataLink = 3 in data.data_links {
        from_object, from_path, to_object, link_kind, is_composite, is_universal, to_object_key,
    }
    MetadataParseIssue = 4 in data.parse_issues { path, layer, owner, message }
    MetadataForm = 5 in data.forms {
        owner_full_name, form_name, handlers_json, source_paths_json, parse_errors_json,
    }
    EventSubscription = 6 in data.subscriptions {
        name, event, handler_module, handler_proc, sources_json, owner, source_path,
        type_sets_json, warnings_json, adopted,
    }
    SubscriptionDefinedType = 7 in data.subscription_types { owner, name, types_json }
    RoleRight = 8 in data.role_rights { role_name, object_name, right_name, object_name_key }
    RoleRightsFlags = 9 in data.role_flags {
        role_name, set_for_new_objects, set_for_attributes_by_default,
        independent_rights_of_child_objects,
    }
    RoleRightsDetail = 10 in data.role_details { role_name, object_name, object_name_key, right_name, granted }
    DcsSchema = 11 in data.dcs_schemas {
        template_full_name, owner_full_name, title, content_file, data_sets_json, links_json,
        calculated_fields_json, totals_json, parameters_json, variants_json, templates_count,
        data_sets_count, fields_count, links_count, calculated_fields_count, totals_count,
        parameters_count, variants_count, nested_schemas_json,
    }
    DcsDataset = 12 in data.dcs_datasets {
        template_full_name, data_set_name, kind, data_source, object_name, query_text,
        fields_json, parent_set, parent, nested_schema,
    }
    CallGraphEdge = 13 in data.call_graph { caller_proc_key, callee_proc_name, callee_proc_key, call_type }
    ExportedProc = 14 in data.exported_procs { path, name, kind, owner, folder }
    DirectEdgeFile = 15 in data.direct_edge_files { caller, callee, source_file }
    ModuleVariableUser = 16 in data.module_variable_users { file, caller, qualifier, literal, variable }
    CodeUsage = 17 in data.code_usages { object_ref, object_ref_key, member_path, usage_kind, file_path, line }
    SourceFile = 18 in data.files {
        path, content_hash, language, marks, shared, procedures, exports, direct, users, edges,
        usages, terms,
    }
    Procedure = 19 in data.procedures { name, is_exported, is_override }
    ProcedureTerms = 20 in terms { proc_key, terms, signature }
}

/// Таблицы, кроме слов процедур, по порядку номеров.
macro_rules! tables {
    ($($name:ident: $row:ident,)+) => {
        #[derive(Default)]
        pub struct Loaded {
            $(pub $name: OnceLock<Vec<$row>>,)+
        }

        pub fn put_all<'a>(out: &mut Cells<'a>, data: &'a BslData, ends: &mut Vec<usize>) {
            $(
                for row in &data.$name {
                    row.put(out);
                }
                ends.push(out.len());
            )+
        }

        /// Полей в строке каждой таблицы.
        pub fn widths() -> [usize; TABLES] {
            [$($row::width(),)+ ProcedureTerms::width()]
        }

        impl Tables {
            $(pub fn $name(&self) -> &[$row] {
                self.loaded.$name.get_or_init(|| self.load::<$row>())
            })+

            /// Сколько строк в таблице с таким именем.
            pub fn count_of(&self, table: &str) -> usize {
                match table {
                    $(stringify!($name) => self.count::<$row>(),)+
                    _ => 0,
                }
            }

            /// Все таблицы копией.
            pub fn to_data(&self) -> BslData {
                BslData { $($name: self.load::<$row>()),+ }
            }
        }

        impl Patch<'_> {
            /// Раскладывает новые и прежние строки всех таблиц.
            pub(crate) fn settle_all(&mut self, out: &mut Settled) -> io::Result<()> {
                $(self.settle::<$row>(out)?;)+
                self.settle::<ProcedureTerms>(out)
            }
        }
    };
}

use crate::patch::{Patch, Settled};
use crate::tables::Tables;
use std::sync::OnceLock;

tables! {
    modules: MetadataModule,
    objects: MetadataObject,
    manifest: ConfigManifest,
    data_links: DataLink,
    parse_issues: MetadataParseIssue,
    forms: MetadataForm,
    subscriptions: EventSubscription,
    subscription_types: SubscriptionDefinedType,
    role_rights: RoleRight,
    role_flags: RoleRightsFlags,
    role_details: RoleRightsDetail,
    dcs_schemas: DcsSchema,
    dcs_datasets: DcsDataset,
    call_graph: CallGraphEdge,
    exported_procs: ExportedProc,
    direct_edge_files: DirectEdgeFile,
    module_variable_users: ModuleVariableUser,
    code_usages: CodeUsage,
    files: SourceFile,
    procedures: Procedure,
}

pub const TABLES: usize = 21;
