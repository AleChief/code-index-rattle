//! Выгрузка индекса порта для карты `tools/map`.
//!
//! `map_dump ПАПКА [--no-check]` читает `.code-index` теми же крейтами, что и сервер, и печатает по строке
//! JSON на часть таблицы под именами таблиц index.db оригинала. По ним `cimap/dbdump.py` собирает
//! временную базу SQLite, и проверки карты читают порт теми же запросами, что и оригинал.
//!
//! Поиск по словам и именам порт хранит не таблицами, поэтому их SQLite проверить не может.
//! Это делает `check`: каждое слово и каждое имя из записей ищется в словарях индекса, и
//! найденное сверяется с самими записями в обе стороны. На большом репозитории это долго, поэтому
//! сверка отключается ключом `--no-check`.
//!
//! Код возврата: 0 — выгружено, 3 — индекса нет или он не читается.

mod check;

use ci_base::index::Index;
use ci_bsl::Bsl;
use ci_bsl_base::BslData;
use ci_bsl_sql::tables::{Data, Held, load};
use ci_bsl_store::Tables;
use ci_json::Json;
use ci_sql::plan::TableUse;
use ci_sql::schema;
use ci_sql::tables::{Budget, number};
use ci_sql::value::Value;
use std::io::{self, BufWriter, Write};

/// Таблицы, которые есть у любого репозитория; остальные добавляет расширение 1С.
const CORE: [&str; 10] = [
    "files",
    "functions",
    "classes",
    "imports",
    "calls",
    "variables",
    "file_contents",
    "text_contents",
    "file_parse_issues",
    "file_marks",
];

const BSL: [&str; 18] = [
    "metadata_objects",
    "config_manifest",
    "metadata_forms",
    "event_subscriptions",
    "subscription_defined_types",
    "proc_call_graph",
    "metadata_modules",
    "exported_procs",
    "procedure_enrichment",
    "data_links",
    "direct_edge_files",
    "module_variable_users",
    "role_rights",
    "role_rights_flags",
    "role_rights_details",
    "metadata_parse_issues",
    "metadata_code_usages",
    "dcs_schemas",
];

/// Столько записей таблицы попадает в одну строку выгрузки: большие таблицы идут частями.
const PORTION: usize = 5000;

/// Времени этих записей порт не хранит.
const ABSENT: [(&str, &str); 1] = [("procedure_enrichment", "updated_at")];

pub fn object(fields: Vec<(&str, Json)>) -> Json {
    let mut out = Vec::new();
    for (name, value) in fields {
        out.push((name.to_string(), value));
    }
    Json::Object(out)
}

fn cell(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Int(number) => Json::Int(*number),
        Value::Real(number) => Json::Float(*number),
        Value::Blob(bytes) => Json::String(String::from_utf8_lossy(bytes).to_string()),
        value => Json::String(value.to_owned_text()),
    }
}

fn put_table(out: &mut dyn Write, data: &Data, name: &str) -> io::Result<()> {
    let (Some(at), Some(about)) = (number(name), schema::table(name)) else {
        return Err(io::Error::other(format!("порт не знает таблицу {name}")));
    };
    let mut used = Vec::new();
    let mut columns = Vec::new();
    let mut kept = Vec::new();
    for column in &about.columns {
        let is_absent = ABSENT.contains(&(name, column.name.as_str()));
        if !is_absent {
            kept.push(used.len());
            columns.push(Json::text(column.name.as_str()));
        }
        used.push(!is_absent);
    }
    let table = load(data, &TableUse { table: at, used }, &mut Budget::new(None));
    let table = match table {
        Ok(table) => table,
        Err(error) => return Err(io::Error::other(format!("{name}: {error:?}"))),
    };
    let mut rows = Vec::new();
    for row in 0..table.rows {
        let mut cells = Vec::with_capacity(kept.len());
        for column in &kept {
            cells.push(cell(&table.value(row, *column)));
        }
        rows.push(Json::Array(cells));
        if rows.len() == PORTION {
            put_rows(out, name, &columns, std::mem::take(&mut rows))?;
        }
    }
    put_rows(out, name, &columns, rows)
}

fn put_rows(out: &mut dyn Write, name: &str, columns: &[Json], rows: Vec<Json>) -> io::Result<()> {
    let line = object(vec![
        ("table", Json::text(name)),
        ("columns", Json::Array(columns.to_vec())),
        ("rows", Json::Array(rows)),
    ]);
    writeln!(out, "{}", line.to_text())
}

/// Объявления таблиц `names` и их указателей, как у оригинала.
fn put_schema(out: &mut dyn Write, names: &[&str]) -> io::Result<()> {
    let mut list = Vec::new();
    for row in schema::master_rows() {
        let (kind, table) = (row[0].to_owned_text(), row[2].to_owned_text());
        let is_wanted = (kind == "table" || kind == "index") && names.contains(&table.as_str());
        if is_wanted && !row[4].is_null() {
            list.push(Json::String(row[4].to_owned_text()));
        }
    }
    writeln!(
        out,
        "{}",
        object(vec![("schema", Json::Array(list))]).to_text()
    )
}

/// `None` — репозиторий не 1С, `Some(None)` — данные ещё не достроены или построены по
/// другому состоянию индекса.
fn bsl_of(index: &Index, root: &str) -> Option<Option<Bsl>> {
    let file = ci_base::paths::data_file(root, ci_base::paths::BSL_FILE);
    if !ci_bsl::applies(index, None) && !std::path::Path::new(file.as_str()).exists() {
        return None;
    }
    Some(ci_bsl::read(index, root))
}

fn run(root: &str, is_checked: bool) -> io::Result<()> {
    let index = ci_daemon::changes::load(root)?.index;
    let bsl = bsl_of(&index, root);
    let empty = ci_bsl_store::build(&BslData::default(), &Vec::new(), &[0; 32], &[])?;
    let tables: &Tables = match &bsl {
        Some(Some(bsl)) => bsl.data(),
        _ => &empty,
    };
    let held = Held::new(&index);
    let data = Data {
        index: &index,
        held: &held,
        bsl: tables,
    };
    let mut names = CORE.to_vec();
    if bsl.is_some() {
        names.extend(BSL);
        names.push("dcs_datasets");
    }
    let mut out = BufWriter::new(io::stdout().lock());
    let state = match &bsl {
        None => Json::Null,
        Some(bsl) => Json::Bool(bsl.is_some()),
    };
    writeln!(out, "{}", object(vec![("bsl", state)]).to_text())?;
    put_schema(&mut out, &names)?;
    for name in &names {
        put_table(&mut out, &data, name)?;
    }
    if is_checked {
        check::all(&mut out, &index, tables)?;
    }
    if let Some(problem) = index.problem() {
        return Err(io::Error::other(problem));
    }
    if let Some(problem) = tables.problem() {
        return Err(io::Error::other(problem.to_string()));
    }
    out.flush()
}

fn main() {
    let Some(root) = std::env::args().nth(1) else {
        eprintln!("map_dump ПАПКА [--no-check]");
        std::process::exit(2);
    };
    let is_checked = std::env::args().nth(2).as_deref() != Some("--no-check");
    if let Err(error) = run(root.as_str(), is_checked) {
        eprintln!("{error}");
        std::process::exit(3);
    }
}
