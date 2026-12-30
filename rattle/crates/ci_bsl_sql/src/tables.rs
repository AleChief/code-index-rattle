//! Таблицы index.db поверх `Index` и `BslData`. Строятся только таблицы и
//! столбцы, упомянутые в запросе. Записи файлов читаются с диска целиком, и значения
//! столбцов ссылаются на прочитанное.

use ci_base::index::{Category, Index};
use ci_base::info::FileInfo;
use ci_base::rows::{Calls, Class, Function, Rows as Records};
use ci_base::types::{ParsedImport, ParsedVariable};
use ci_bsl_base::*;
use ci_bsl_store::Tables;
use ci_json::Json;
use ci_sql::error::{NO_OFFSET, Res, unsupported};
use ci_sql::plan::TableUse;
use ci_sql::schema;
use ci_sql::tables::{Budget, Column, Table, Texts, from_rows, name};
use ci_sql::value::{Value, blob_value, text_value};
use std::cell::{Cell, OnceCell, RefCell};
use std::sync::Arc;

/// Номера столбцов в `Held::value`.
const FUNCTION_BODY: usize = 0;
const CLASS_BODY: usize = 1;
const FILE_CONTENT: usize = 2;
const TEXT_CONTENT: usize = 3;

/// Столько байт прочитанных текстов хранить до конца запроса.
const MAX_KEPT: usize = 256 << 20;

/// Прочитанное ради запроса: записи всех файлов (для файлов без записей места пусты)
/// и тексты, которые уже понадобились.
pub struct Held<'a> {
    index: &'a Index,
    records: OnceCell<Vec<Arc<Records>>>,
    calls: OnceCell<Vec<Arc<Calls>>>,
    /// Файл и номер в нём каждой строки столбцов с текстом.
    places: [OnceCell<Vec<(u32, u32)>>; 4],
    /// Прочитанные тексты по столбцам и строкам.
    kept: [RefCell<Vec<Option<Value<'static>>>>; 4],
    size: Cell<usize>,
}

impl<'a> Held<'a> {
    pub fn new(index: &'a Index) -> Held<'a> {
        Held {
            index,
            records: OnceCell::new(),
            calls: OnceCell::new(),
            places: Default::default(),
            kept: Default::default(),
            size: Cell::new(0),
        }
    }

    /// Текст с диска; номера файлов здесь с нуля.
    fn read(&self, column: usize, row: usize) -> Option<Value<'static>> {
        let (file, item) = *self.places.get(column)?.get()?.get(row)?;
        if file == u32::MAX {
            return None;
        }
        let (file, item) = (file as usize, item as usize);
        if column == FILE_CONTENT || column == TEXT_CONTENT {
            let text = self.index.text(file);
            return Some(blob_value(text.as_bytes().to_vec()));
        }
        let records = self.records.get()?.get(file)?;
        let body = if column == FUNCTION_BODY {
            &records.functions.get(item)?.body
        } else {
            &records.classes.get(item)?.body
        };
        Some(text_value(self.index.body(file, body)))
    }
}

impl Texts for Held<'_> {
    fn value(&self, column: usize, row: usize) -> Value<'static> {
        if let Some(Some(value)) = self.kept[column].borrow().get(row) {
            return value.clone();
        }
        let value = self.read(column, row).unwrap_or(Value::Null);
        let size = match &value {
            Value::Str(text) => text.len() + 100,
            Value::Blob(bytes) => bytes.len() + 100,
            _ => 0,
        };
        if self.size.get() + size <= MAX_KEPT {
            self.size.set(self.size.get() + size);
            let mut kept = self.kept[column].borrow_mut();
            if kept.len() <= row {
                kept.resize(row + 1, None);
            }
            kept[row] = Some(value.clone());
        }
        value
    }
}

/// Данные, из которых строятся таблицы.
#[derive(Clone, Copy)]
pub struct Data<'a> {
    pub index: &'a Index,
    pub held: &'a Held<'a>,
    pub bsl: &'a Tables,
}

impl<'a> Data<'a> {
    fn records(&self, budget: &Budget) -> Res<&'a [Arc<Records>]> {
        if self.held.records.get().is_none() {
            let mut out = Vec::with_capacity(self.index.files.len());
            for (at, info) in self.index.files.iter().enumerate() {
                budget.check_time()?;
                let count = info.functions + info.classes + info.imports + info.variables;
                out.push(if count == 0 {
                    Arc::default()
                } else {
                    self.index.rows(at)
                });
            }
            return Ok(self.held.records.get_or_init(|| out));
        }
        Ok(self.held.records.get().map_or(&[], |list| list.as_slice()))
    }

    fn calls(&self, budget: &Budget) -> Res<&'a [Arc<Calls>]> {
        if self.held.calls.get().is_none() {
            let mut out = Vec::with_capacity(self.index.files.len());
            for (at, info) in self.index.files.iter().enumerate() {
                budget.check_time()?;
                out.push(if info.calls == 0 {
                    Arc::default()
                } else {
                    self.index.calls(at)
                });
            }
            return Ok(self.held.calls.get_or_init(|| out));
        }
        Ok(self.held.calls.get().map_or(&[], |list| list.as_slice()))
    }

    /// Столбец с текстами, которые лежат в местах `places`.
    fn texts(&self, column: usize, places: Vec<(u32, u32)>) -> Column<'a> {
        self.held.places[column].get_or_init(|| places);
        Column::Texts(self.held, column)
    }
}

fn num<'a>(n: usize) -> Value<'a> {
    Value::Int(n as i64)
}

fn flag<'a>(on: bool) -> Value<'a> {
    Value::Int(on as i64)
}

fn opt(text: &Option<String>) -> Value<'_> {
    match text {
        Some(text) => Value::Text(text.as_str()),
        None => Value::Null,
    }
}

fn opt_name(name: &Option<Name>) -> Value<'_> {
    match name {
        Some(name) => Value::Text(name.as_str()),
        None => Value::Null,
    }
}

fn text(s: &str) -> Value<'_> {
    Value::Text(s)
}

/// Строки файлов: номер файла и сам объект.
type Rows<'a, T> = Vec<(usize, &'a T)>;

/// Построить нужные столбцы по функции «строка, номер столбца — значение».
fn fill<'a, T>(
    used: &[bool],
    rows: &Rows<'a, T>,
    cell: fn(&'a T, usize) -> Value<'a>,
    budget: &mut Budget,
) -> Res<Table<'a>> {
    let mut table = Table {
        rows: rows.len(),
        columns: vec![Column::Absent; used.len()],
    };
    let mut col = 0;
    while col < used.len() {
        if used[col] {
            budget.column(rows.len())?;
            let mut values = Vec::with_capacity(rows.len());
            for (_, row) in rows {
                let value = cell(row, col);
                budget.value(&value)?;
                values.push(value);
            }
            table.columns[col] = Column::Values(values);
        }
        col += 1;
    }
    Ok(table)
}

/// Добавить строки файла `at` (с нуля).
fn add_rows<'a, T>(rows: &mut Rows<'a, T>, at: usize, list: &'a [T]) {
    for item in list {
        rows.push((at + 1, item));
    }
}

/// Таблица с `id` и номером файла: функции, классы, вызовы.
fn by_file<'a, T>(
    used: &[bool],
    rows: Rows<'a, T>,
    cell: fn(&'a T, usize) -> Value<'a>,
    budget: &mut Budget,
) -> Res<Table<'a>> {
    let mut table = fill(used, &rows, cell, budget)?;
    table.columns[0] = Column::Number;
    if used[1] {
        table.columns[1] = Column::Values(rows.iter().map(|row| num(row.0)).collect());
    }
    Ok(table)
}

/// Таблица, от которой нужны только `id` и номер файла: записи не читаются.
fn counted<'a>(
    used: &[bool],
    files: &[Arc<FileInfo>],
    count: fn(&FileInfo) -> usize,
    budget: &mut Budget,
) -> Res<Table<'a>> {
    let mut table = Table {
        rows: 0,
        columns: vec![Column::Absent; used.len()],
    };
    let mut numbers = Vec::new();
    for (at, info) in files.iter().enumerate() {
        let count = count(info);
        table.rows += count;
        if used[1] {
            budget.column(count)?;
            for _ in 0..count {
                numbers.push(num(at + 1));
            }
        }
    }
    table.columns[0] = Column::Number;
    if used[1] {
        table.columns[1] = Column::Values(numbers);
    }
    Ok(table)
}

/// Число записей таблицы в файле.
fn counter(name: &str) -> Option<fn(&FileInfo) -> usize> {
    Some(match name {
        "functions" => |info| info.functions,
        "classes" => |info| info.classes,
        "imports" => |info| info.imports,
        "calls" => |info| info.calls,
        "variables" => |info| info.variables,
        _ => return None,
    })
}

/// Таблица 1С: `id` (если есть) и `repo`, затем поля структуры.
fn plain<'a, T>(
    used: &[bool],
    list: &'a [T],
    has_id: bool,
    cell: fn(&'a T, usize) -> Value<'a>,
    budget: &mut Budget,
) -> Res<Table<'a>> {
    let mut rows: Rows<'a, T> = Vec::with_capacity(list.len());
    for item in list {
        rows.push((0, item));
    }
    let mut table = fill(used, &rows, cell, budget)?;
    if has_id {
        table.columns[0] = Column::Number;
    }
    table.columns[has_id as usize] = Column::Same(Value::Text("default"));
    Ok(table)
}

fn file<'a>(f: &'a FileInfo, col: usize) -> Value<'a> {
    match col {
        1 => text(&f.path),
        2 => text(&f.content_hash),
        3 => text(&f.language),
        4 => num(f.lines_total),
        5 => text(&f.indexed_at),
        6 => Value::Int(f.mtime),
        _ => Value::Int(f.size),
    }
}

/// Тело (столбец 9) ставит `load`.
fn function<'a>(f: &'a Function, col: usize) -> Value<'a> {
    match col {
        2 => text(&f.name),
        3 => opt(&f.qualified_name),
        4 => num(f.line_start),
        5 => num(f.line_end),
        6 => opt(&f.args),
        7 => opt(&f.return_type),
        8 => opt(&f.docstring),
        9 => Value::Null,
        10 => flag(f.is_async),
        11 => text(&f.node_hash),
        12 => opt(&f.override_type),
        _ => opt(&f.override_target),
    }
}

/// Тело (столбец 7) ставит `load`.
fn class<'a>(c: &'a Class, col: usize) -> Value<'a> {
    match col {
        2 => text(&c.name),
        3 => num(c.line_start),
        4 => num(c.line_end),
        5 => opt(&c.bases),
        6 => opt(&c.docstring),
        7 => Value::Null,
        _ => text(&c.node_hash),
    }
}

fn import<'a>(i: &'a ParsedImport, col: usize) -> Value<'a> {
    match col {
        2 => opt(&i.module),
        3 => opt(&i.name),
        4 => opt(&i.alias),
        5 => num(i.line),
        _ => text(&i.kind),
    }
}

/// Вызовы: номер файла, вызывающая, вызываемая, строка.
fn call_table<'a>(used: &[bool], files: &'a [Arc<Calls>], budget: &mut Budget) -> Res<Table<'a>> {
    let mut table = Table {
        rows: 0,
        columns: vec![Column::Absent; used.len()],
    };
    for calls in files {
        table.rows += calls.len();
    }
    let mut col = 1;
    while col < used.len() {
        if used[col] {
            budget.column(table.rows)?;
            let mut values = Vec::with_capacity(table.rows);
            for (at, calls) in files.iter().enumerate() {
                budget.tick()?;
                let mut item = 0;
                while let Some(call) = calls.get(item) {
                    values.push(match col {
                        1 => num(at + 1),
                        2 => text(call.caller),
                        3 => text(call.callee),
                        _ => num(call.line),
                    });
                    item += 1;
                }
            }
            table.columns[col] = Column::Values(values);
        }
        col += 1;
    }
    table.columns[0] = Column::Number;
    Ok(table)
}

fn variable<'a>(v: &'a ParsedVariable, col: usize) -> Value<'a> {
    match col {
        2 => text(&v.name),
        3 => opt(&v.value),
        _ => num(v.line),
    }
}

fn object<'a>(o: &'a MetadataObject, col: usize) -> Value<'a> {
    match col {
        2 => text(&o.full_name),
        3 => text(&o.meta_type),
        4 => text(&o.name),
        5 => opt(&o.synonym),
        6 => opt(&o.attributes_json),
        7 => opt(&o.synonyms_json),
        8 => text(&o.sub_config),
        _ => text_value(o.full_name.to_lowercase()),
    }
}

fn manifest<'a>(m: &'a ConfigManifest, col: usize) -> Value<'a> {
    match col {
        1 => text(&m.area),
        2 => text(&m.full_name),
        _ => text(&m.config_version),
    }
}

fn form<'a>(f: &'a MetadataForm, col: usize) -> Value<'a> {
    match col {
        2 => text(&f.owner_full_name),
        3 => text(&f.form_name),
        4 => opt(&f.handlers_json),
        5 => text(&f.source_paths_json),
        _ => opt(&f.parse_errors_json),
    }
}

fn subscription<'a>(s: &'a EventSubscription, col: usize) -> Value<'a> {
    match col {
        2 => text(&s.name),
        3 => text(&s.event),
        4 => text(&s.handler_module),
        5 => text(&s.handler_proc),
        6 => opt(&s.sources_json),
        7 => text(&s.owner),
        8 => text(&s.source_path),
        9 => text(&s.type_sets_json),
        10 => text(&s.warnings_json),
        _ => flag(s.adopted),
    }
}

fn defined_type<'a>(t: &'a SubscriptionDefinedType, col: usize) -> Value<'a> {
    match col {
        1 => text(&t.owner),
        2 => text(&t.name),
        _ => text(&t.types_json),
    }
}

fn edge<'a>(e: &'a CallGraphEdge, col: usize) -> Value<'a> {
    match col {
        2 => text(&e.caller_proc_key),
        3 => text(&e.callee_proc_name),
        4 => opt_name(&e.callee_proc_key),
        _ => text(&e.call_type),
    }
}

fn module<'a>(m: &'a MetadataModule, col: usize) -> Value<'a> {
    match col {
        2 => text(&m.full_name),
        3 => text(&m.object_name),
        4 => text(&m.module_type),
        5 => text(&m.object_id),
        6 => text(&m.property_id),
        7 => opt(&m.config_version),
        8 => opt(&m.code_path),
        _ => opt(&m.extension_name),
    }
}

fn exported<'a>(p: &'a ExportedProc, col: usize) -> Value<'a> {
    match col {
        1 => text(&p.path),
        2 => text(&p.name),
        3 => text(&p.kind),
        4 => opt_name(&p.owner),
        _ => opt_name(&p.folder),
    }
}

fn procedure<'a>(p: &'a ProcedureTerms, col: usize) -> Value<'a> {
    match col {
        2 => text(&p.proc_key),
        3 => text(&p.terms),
        _ => text(&p.signature),
    }
}

fn link<'a>(l: &'a DataLink, col: usize) -> Value<'a> {
    match col {
        2 => text(&l.from_object),
        3 => text(&l.from_path),
        4 => text(&l.to_object),
        5 => text(&l.link_kind),
        6 => flag(l.is_composite),
        7 => flag(l.is_universal),
        _ => text(&l.to_object_key),
    }
}

fn direct_edge<'a>(e: &'a DirectEdgeFile, col: usize) -> Value<'a> {
    match col {
        2 => text(&e.caller),
        3 => text(&e.callee),
        _ => text(&e.source_file),
    }
}

fn variable_user<'a>(u: &'a ModuleVariableUser, col: usize) -> Value<'a> {
    match col {
        1 => text(&u.file),
        2 => text(&u.caller),
        3 => text(&u.qualifier),
        4 => text(&u.literal),
        _ => text(&u.variable),
    }
}

fn right<'a>(r: &'a RoleRight, col: usize) -> Value<'a> {
    match col {
        2 => text(&r.role_name),
        3 => text(&r.object_name),
        4 => text(&r.right_name),
        _ => text(&r.object_name_key),
    }
}

fn right_flags<'a>(r: &'a RoleRightsFlags, col: usize) -> Value<'a> {
    match col {
        1 => text(&r.role_name),
        2 => flag(r.set_for_new_objects),
        3 => flag(r.set_for_attributes_by_default),
        _ => flag(r.independent_rights_of_child_objects),
    }
}

fn right_detail<'a>(r: &'a RoleRightsDetail, col: usize) -> Value<'a> {
    match col {
        1 => text(&r.role_name),
        2 => text(&r.object_name),
        3 => text(&r.object_name_key),
        4 => text(&r.right_name),
        _ => flag(r.granted),
    }
}

fn parse_issue<'a>(p: &'a MetadataParseIssue, col: usize) -> Value<'a> {
    match col {
        1 => text(&p.path),
        2 => text(&p.layer),
        3 => text(&p.owner),
        _ => text(&p.message),
    }
}

fn usage<'a>(u: &'a CodeUsage, col: usize) -> Value<'a> {
    match col {
        2 => text(&u.object_ref),
        3 => text(&u.object_ref_key),
        4 => opt_name(&u.member_path),
        5 => text(&u.usage_kind),
        6 => text(&u.file_path),
        _ => num(u.line),
    }
}

fn dcs_schema<'a>(s: &'a DcsSchema, col: usize) -> Value<'a> {
    match col {
        2 => text(&s.template_full_name),
        3 => text(&s.owner_full_name),
        4 => opt(&s.title),
        5 => opt(&s.content_file),
        6 => opt(&s.data_sets_json),
        7 => opt(&s.links_json),
        8 => opt(&s.calculated_fields_json),
        9 => opt(&s.totals_json),
        10 => opt(&s.parameters_json),
        11 => opt(&s.variants_json),
        12 => num(s.templates_count),
        13 => num(s.data_sets_count),
        14 => num(s.fields_count),
        15 => num(s.links_count),
        16 => num(s.calculated_fields_count),
        17 => num(s.totals_count),
        18 => num(s.parameters_count),
        19 => num(s.variants_count),
        _ => opt(&s.nested_schemas_json),
    }
}

fn dcs_dataset<'a>(d: &'a DcsDataset, col: usize) -> Value<'a> {
    match col {
        2 => text(&d.template_full_name),
        3 => text(&d.data_set_name),
        4 => text(&d.kind),
        5 => opt(&d.data_source),
        6 => opt(&d.object_name),
        7 => opt(&d.query_text),
        8 => opt(&d.fields_json),
        9 => text(&d.parent_set),
        10 => d.parent.map_or(Value::Null, |parent| num(parent + 1)),
        _ => text(&d.nested_schema),
    }
}

/// `file_contents` и `text_contents`: номер файла, текст, признак большого файла.
/// Порт хранит текст несжатым, поэтому длина blob другая, чем у оригинала.
fn contents<'a>(used: &[bool], data: &Data<'a>, as_text: bool) -> Table<'a> {
    let mut rows: Vec<Vec<Value<'a>>> = Vec::new();
    let mut places = Vec::new();
    let mut number = 0;
    for entry in &data.index.files {
        number += 1;
        let present = match entry.category {
            Category::Text => as_text,
            Category::Code => !as_text || entry.also_text,
        };
        if !present {
            continue;
        }
        let oversize = entry.oversize && !as_text;
        // Текста большого файла в индексе нет: такого места тоже.
        places.push((
            if oversize {
                u32::MAX
            } else {
                number as u32 - 1
            },
            0,
        ));
        rows.push(vec![num(number), Value::Null, flag(oversize)]);
    }
    let mut table = from_rows(3, rows);
    if used[1] {
        let column = if as_text { TEXT_CONTENT } else { FILE_CONTENT };
        table.columns[1] = data.texts(column, places);
    }
    table
}

fn issues<'a>(index: &Index, budget: &mut Budget) -> Res<Table<'a>> {
    let mut rows = Vec::new();
    let mut number = 0;
    for entry in &index.files {
        number += 1;
        if !entry.is_incomplete {
            continue;
        }
        budget.check_time()?;
        if let Some(issue) = &index.rows(number - 1).incomplete {
            let line = issue.line.map_or(Value::Null, num);
            let mut missing = Vec::new();
            for name in &issue.missing {
                missing.push(Json::text(name.as_str()));
            }
            let missing = text_value(Json::Array(missing).to_text());
            let reason = text_value(issue.reason.clone());
            rows.push(vec![num(number), reason, line, missing]);
        }
    }
    Ok(from_rows(4, rows))
}

/// Строка есть только у файла с признаком.
fn marks<'a>(index: &Index, budget: &mut Budget) -> Res<Table<'a>> {
    let mut rows = Vec::new();
    let mut number = 0;
    for entry in &index.files {
        number += 1;
        budget.tick()?;
        let found = &entry.marks;
        let (line, phrase) = match found.derived_line {
            0 => (Value::Null, Value::Null),
            line => (num(line), Value::Text(found.derived_phrase)),
        };
        if found.is_lossy || found.derived_line > 0 {
            rows.push(vec![num(number), flag(found.is_lossy), line, phrase]);
        }
    }
    Ok(from_rows(4, rows))
}

/// `sqlite_sequence`: наибольший `id` каждой непустой таблицы с AUTOINCREMENT.
fn sequence<'a>(data: &Data<'a>) -> Table<'a> {
    let files = &data.index.files;
    let mut counts = [0usize; 5];
    for file in files {
        counts[0] += file.functions;
        counts[1] += file.classes;
        counts[2] += file.imports;
        counts[3] += file.calls;
        counts[4] += file.variables;
    }
    let bsl = data.bsl;
    let list = [
        ("files", files.len()),
        ("functions", counts[0]),
        ("classes", counts[1]),
        ("imports", counts[2]),
        ("calls", counts[3]),
        ("variables", counts[4]),
        ("metadata_objects", bsl.count_of("objects")),
        ("metadata_forms", bsl.count_of("forms")),
        ("event_subscriptions", bsl.count_of("subscriptions")),
        ("proc_call_graph", bsl.count_of("call_graph")),
        ("metadata_modules", bsl.count_of("modules")),
        ("procedure_enrichment", bsl.terms_count()),
        ("data_links", bsl.count_of("data_links")),
        ("direct_edge_files", bsl.count_of("direct_edge_files")),
        ("role_rights", bsl.count_of("role_rights")),
        ("metadata_code_usages", bsl.count_of("code_usages")),
        ("dcs_schemas", bsl.count_of("dcs_schemas")),
        ("dcs_datasets", bsl.count_of("dcs_datasets")),
    ];
    let mut rows = Vec::new();
    for (name, count) in list {
        if count > 0 {
            rows.push(vec![Value::Text(name), num(count)]);
        }
    }
    from_rows(2, rows)
}

/// Манифест хранится по порядку ключа (`WITHOUT ROWID`).
fn manifest_table<'a>(
    used: &[bool],
    list: &'a [ConfigManifest],
    budget: &mut Budget,
) -> Res<Table<'a>> {
    let mut rows: Rows<'a, ConfigManifest> = list.iter().map(|item| (0, item)).collect();
    rows.sort_by(|a, b| (&a.1.area, &a.1.full_name).cmp(&(&b.1.area, &b.1.full_name)));
    let mut table = fill(used, &rows, manifest, budget)?;
    table.columns[0] = Column::Same(Value::Text("default"));
    Ok(table)
}

/// Построить таблицу, на которую ссылается запрос.
pub fn load<'a>(data: &Data<'a>, table: &TableUse, budget: &mut Budget) -> Res<Table<'a>> {
    let used = table.used.as_slice();
    let files = data.index.files.as_slice();
    let bsl = data.bsl;
    if let Some(counter) = counter(name(table.table))
        && !used[2..].contains(&true)
    {
        return counted(used, files, counter, budget);
    }
    Ok(match name(table.table) {
        "sqlite_master" | "sqlite_schema" => from_rows(5, schema::master_rows()),
        "sqlite_temp_master" | "sqlite_temp_schema" => from_rows(5, Vec::new()),
        "files" => {
            let mut rows: Rows<'a, FileInfo> = Vec::with_capacity(files.len());
            for entry in files {
                rows.push((0, entry));
            }
            let mut table = fill(used, &rows, file, budget)?;
            table.columns[0] = Column::Number;
            table
        }
        "sqlite_sequence" => sequence(data),
        "functions" => {
            let mut rows = Vec::new();
            let mut places = Vec::new();
            for (at, entry) in data.records(budget)?.iter().enumerate() {
                add_rows(&mut rows, at, &entry.functions);
                for item in 0..entry.functions.len() {
                    places.push((at as u32, item as u32));
                }
            }
            let mut table = by_file(used, rows, function, budget)?;
            if used[9] {
                table.columns[9] = data.texts(FUNCTION_BODY, places);
            }
            table
        }
        "classes" => {
            let mut rows = Vec::new();
            let mut places = Vec::new();
            for (at, entry) in data.records(budget)?.iter().enumerate() {
                add_rows(&mut rows, at, &entry.classes);
                for item in 0..entry.classes.len() {
                    places.push((at as u32, item as u32));
                }
            }
            let mut table = by_file(used, rows, class, budget)?;
            if used[7] {
                table.columns[7] = data.texts(CLASS_BODY, places);
            }
            table
        }
        "imports" => {
            let mut rows = Vec::new();
            for (at, entry) in data.records(budget)?.iter().enumerate() {
                add_rows(&mut rows, at, &entry.imports);
            }
            by_file(used, rows, import, budget)?
        }
        "calls" => call_table(used, data.calls(budget)?, budget)?,
        "variables" => {
            let mut rows = Vec::new();
            for (at, entry) in data.records(budget)?.iter().enumerate() {
                add_rows(&mut rows, at, &entry.variables);
            }
            by_file(used, rows, variable, budget)?
        }
        "file_contents" => contents(used, data, false),
        "text_contents" => contents(used, data, true),
        "file_parse_issues" => issues(data.index, budget)?,
        "file_marks" => marks(data.index, budget)?,
        "metadata_objects" => plain(used, bsl.objects(), true, object, budget)?,
        "config_manifest" => manifest_table(used, bsl.manifest(), budget)?,
        "metadata_forms" => plain(used, bsl.forms(), true, form, budget)?,
        "event_subscriptions" => plain(used, bsl.subscriptions(), true, subscription, budget)?,
        "subscription_defined_types" => {
            plain(used, bsl.subscription_types(), false, defined_type, budget)?
        }
        "proc_call_graph" => plain(used, bsl.call_graph(), true, edge, budget)?,
        "metadata_modules" => plain(used, bsl.modules(), true, module, budget)?,
        "exported_procs" => plain(used, bsl.exported_procs(), false, exported, budget)?,
        "procedure_enrichment" => {
            if used[5] {
                let what = "столбец procedure_enrichment.updated_at (порт не хранит это время)";
                return unsupported(what, NO_OFFSET);
            }
            plain(used, bsl.terms(), true, procedure, budget)?
        }
        // Векторов слов порт не строит, как и оригинал без отдельной настройки.
        "embedding_meta" => from_rows(3, Vec::new()),
        "data_links" => plain(used, bsl.data_links(), true, link, budget)?,
        "direct_edge_files" => plain(used, bsl.sorted_direct_edges(), true, direct_edge, budget)?,
        "module_variable_users" => plain(
            used,
            bsl.module_variable_users(),
            false,
            variable_user,
            budget,
        )?,
        "role_rights" => plain(used, bsl.role_rights(), true, right, budget)?,
        "role_rights_flags" => plain(used, bsl.role_flags(), false, right_flags, budget)?,
        "role_rights_details" => plain(used, bsl.role_details(), false, right_detail, budget)?,
        "metadata_parse_issues" => plain(used, bsl.parse_issues(), false, parse_issue, budget)?,
        "metadata_code_usages" => plain(used, bsl.code_usages(), true, usage, budget)?,
        "dcs_schemas" => plain(used, bsl.dcs_schemas(), true, dcs_schema, budget)?,
        "dcs_datasets" => plain(used, bsl.dcs_datasets(), true, dcs_dataset, budget)?,
        name => return unsupported(&format!("таблица {name}"), NO_OFFSET),
    })
}
