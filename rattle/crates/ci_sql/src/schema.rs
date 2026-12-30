//! Таблицы index.db: столбцы, ключи и указатели, прочитанные из объявлений.

use crate::lexer::{Kind, Token, tokenize, unquote};
use crate::schema_sql::ENTRIES;
use crate::value::{Affinity, Value, blob_value, text_value};

/// `pragma_*` как таблица.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pragma {
    TableInfo,
    TableXInfo,
    TableList,
    IndexList,
    IndexInfo,
    IndexXInfo,
    ForeignKeyList,
    DatabaseList,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ColumnDef {
    pub name: String,
    pub decl: String,
    pub not_null: bool,
    /// Текст значения по умолчанию.
    pub default: Option<String>,
    /// Место в первичном ключе, с единицы; 0 — не входит.
    pub key: usize,
    /// Столбец объявлен `UNIQUE` или `PRIMARY KEY` сам по себе.
    unique: bool,
    /// Таблица, столбец и действие из `REFERENCES`.
    reference: Option<(String, String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableDef {
    pub name: String,
    pub columns: Vec<ColumnDef>,
    /// Столбец `INTEGER PRIMARY KEY`: он же `rowid`.
    pub key: Option<usize>,
    pub without_rowid: bool,
    pub is_virtual: bool,
    /// Столбцы ограничений: true — первичный ключ, false — `UNIQUE`.
    uniques: Vec<(bool, Vec<String>)>,
}

/// Имена `sqlite_master`; у временной схемы строк нет.
pub const MASTER_NAMES: [&str; 4] = [
    "sqlite_master",
    "sqlite_schema",
    "sqlite_temp_master",
    "sqlite_temp_schema",
];

const MASTER_SQL: &str =
    "CREATE TABLE sqlite_master(type text, name text, tbl_name text, rootpage int, sql text)";

/// Слова, которые кончают имя типа столбца.
const CONSTRAINTS: [&str; 10] = [
    "PRIMARY",
    "NOT",
    "NULL",
    "UNIQUE",
    "CHECK",
    "DEFAULT",
    "COLLATE",
    "REFERENCES",
    "CONSTRAINT",
    "GENERATED",
];

pub fn is_master(name: &str) -> bool {
    MASTER_NAMES.iter().any(|m| m.eq_ignore_ascii_case(name))
}

/// Номер объявления таблицы в `ENTRIES`.
pub fn entry(name: &str) -> Option<usize> {
    let mut at = 0;
    while at < ENTRIES.len() {
        if ENTRIES[at].0 == "table" && ENTRIES[at].1.eq_ignore_ascii_case(name) {
            return Some(at);
        }
        at += 1;
    }
    None
}

pub fn table(name: &str) -> Option<TableDef> {
    if is_master(name) {
        return Some(parse_table("sqlite_master", MASTER_SQL));
    }
    let at = entry(name)?;
    Some(parse_table(ENTRIES[at].1, ENTRIES[at].3))
}

struct Reader<'s> {
    sql: &'s str,
    tokens: Vec<Token>,
    pos: usize,
}

impl<'s> Reader<'s> {
    fn token(&self) -> Token {
        match self.tokens.get(self.pos) {
            Some(token) => *token,
            None => Token {
                kind: Kind::End,
                start: 0,
                end: 0,
            },
        }
    }

    fn text(&self) -> &'s str {
        let token = self.token();
        self.sql.get(token.start..token.end).unwrap_or("")
    }

    fn done(&self) -> bool {
        self.token().kind == Kind::End
    }

    fn is(&self, word: &str) -> bool {
        self.token().kind != Kind::Str && self.text().eq_ignore_ascii_case(word)
    }

    fn eat(&mut self, word: &str) -> bool {
        let found = !self.done() && self.is(word);
        if found {
            self.pos += 1;
        }
        found
    }

    fn name(&mut self) -> String {
        let name = unquote(self.text());
        self.pos += 1;
        name
    }

    /// Пропустить до запятой или скобки, закрывающей текущую.
    fn skip_part(&mut self) {
        let mut depth = 0;
        while !self.done() {
            if self.is("(") {
                depth += 1;
            } else if self.is(")") {
                if depth == 0 {
                    return;
                }
                depth -= 1;
            } else if self.is(",") && depth == 0 {
                return;
            }
            self.pos += 1;
        }
    }

    /// Имена в скобках: `(repo, name)`. Выражение даёт пустое имя.
    fn names(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        self.eat("(");
        while !self.done() && !self.is(")") {
            let name = self.name();
            let simple = self.is(",") || self.is(")");
            self.skip_part();
            out.push(if simple { name } else { String::new() });
            self.eat(",");
        }
        self.eat(")");
        out
    }

    /// Текст значения по умолчанию: слово, строка или скобки без самих скобок.
    fn default(&mut self) -> String {
        let start = self.token();
        if !self.eat("(") {
            self.pos += 1;
            return self
                .sql
                .get(start.start..start.end)
                .unwrap_or("")
                .to_string();
        }
        self.skip_nested();
        let end = self.token().start;
        self.eat(")");
        self.sql.get(start.end..end).unwrap_or("").to_string()
    }

    fn skip_nested(&mut self) {
        while !self.done() && !self.is(")") {
            self.skip_part();
            self.eat(",");
        }
    }

    fn reference(&mut self) -> (String, String, String) {
        let table = self.name();
        let column = match self.names().into_iter().next() {
            Some(name) => name,
            None => String::new(),
        };
        let mut action = "NO ACTION".to_string();
        if self.eat("ON") && self.eat("DELETE") {
            action = self.name().to_ascii_uppercase();
        }
        (table, column, action)
    }
}

fn reader(sql: &str) -> Reader<'_> {
    Reader {
        sql,
        tokens: tokenize(sql),
        pos: 0,
    }
}

fn parse_column(r: &mut Reader) -> ColumnDef {
    let mut column = ColumnDef {
        name: r.name(),
        ..ColumnDef::default()
    };
    let mut decl: Vec<&str> = Vec::new();
    while r.token().kind == Kind::Word && !CONSTRAINTS.iter().any(|c| r.is(c)) {
        decl.push(r.text());
        r.pos += 1;
    }
    column.decl = decl.join(" ");
    while !r.done() && !r.is(",") && !r.is(")") {
        if r.eat("NOT") {
            column.not_null = r.eat("NULL");
        } else if r.eat("DEFAULT") {
            column.default = Some(r.default());
        } else if r.eat("PRIMARY") {
            column.key = 1;
        } else if r.eat("UNIQUE") {
            column.unique = true;
        } else if r.eat("REFERENCES") {
            column.reference = Some(r.reference());
        } else {
            r.pos += 1;
        }
    }
    column
}

fn parse_table(name: &str, sql: &str) -> TableDef {
    let mut r = reader(sql);
    let mut table = TableDef {
        name: name.to_string(),
        ..TableDef::default()
    };
    while !r.done() && !r.is("(") {
        table.is_virtual = table.is_virtual || r.is("VIRTUAL");
        r.pos += 1;
    }
    r.eat("(");
    while !r.done() && !r.is(")") {
        if r.eat("PRIMARY") {
            r.eat("KEY");
            let names = r.names();
            let mut place = 1;
            for name in &names {
                for column in &mut table.columns {
                    if column.name.eq_ignore_ascii_case(name.as_str()) {
                        column.key = place;
                    }
                }
                place += 1;
            }
            table.uniques.push((true, names));
        } else if r.eat("UNIQUE") {
            let names = r.names();
            table.uniques.push((false, names));
        } else if table.is_virtual {
            // Столбцы без типов и параметры вида `content='functions'`.
            let name = r.name();
            if !r.is("=") {
                table.columns.push(ColumnDef {
                    name,
                    ..ColumnDef::default()
                });
            }
        } else {
            let column = parse_column(&mut r);
            add_column(&mut table, column);
        }
        r.skip_part();
        r.eat(",");
    }
    r.eat(")");
    table.without_rowid = r.eat("WITHOUT");
    table
}

fn add_column(table: &mut TableDef, column: ColumnDef) {
    if column.key == 1 {
        if column.decl.eq_ignore_ascii_case("INTEGER") {
            table.key = Some(table.columns.len());
        } else {
            table.uniques.push((true, vec![column.name.clone()]));
        }
    } else if column.unique {
        table.uniques.push((false, vec![column.name.clone()]));
    }
    table.columns.push(column);
}

impl TableDef {
    pub fn column(&self, name: &str) -> Option<usize> {
        self.columns
            .iter()
            .position(|c| c.name.eq_ignore_ascii_case(name))
    }

    pub fn affinity(&self, column: usize) -> Affinity {
        match self.columns.get(column) {
            Some(c) if !c.decl.is_empty() => Affinity::of_type(c.decl.as_str()),
            _ => Affinity::Blob,
        }
    }

    /// Автоматические указатели: имя, вид (`pk` или `u`), столбцы.
    fn auto_indexes(&self) -> Vec<(String, &'static str, Vec<String>)> {
        let mut out = Vec::new();
        for (primary, names) in &self.uniques {
            let name = format!("sqlite_autoindex_{}_{}", self.name, out.len() + 1);
            out.push((name, if *primary { "pk" } else { "u" }, names.clone()));
        }
        out
    }
}

fn is_shadow(name: &str) -> bool {
    let suffixes = ["_data", "_idx", "_docsize", "_config", "_content"];
    name.starts_with("fts_") && suffixes.iter().any(|s| name.ends_with(s))
}

fn text<'a>(s: &str) -> Value<'a> {
    text_value(s.to_string())
}

fn number<'a>(n: usize) -> Value<'a> {
    Value::Int(n as i64)
}

fn flag<'a>(on: bool) -> Value<'a> {
    Value::Int(on as i64)
}

fn optional<'a>(s: &str) -> Value<'a> {
    if s.is_empty() { Value::Null } else { text(s) }
}

/// Строки `sqlite_master`. Номера страниц условные: файла базы нет.
pub fn master_rows() -> Vec<Vec<Value<'static>>> {
    let mut out = Vec::new();
    let mut page = 2;
    for (kind, name, table, sql) in ENTRIES {
        let paged = *kind != "trigger" && !sql.starts_with("CREATE VIRTUAL");
        let root = if paged { page } else { 0 };
        if paged {
            page += 1;
        }
        out.push(vec![
            Value::Text(kind),
            Value::Text(name),
            Value::Text(table),
            number(root),
            optional(sql),
        ]);
    }
    out
}

/// Остальные `pragma_*` оригинала: это настройки файла и соединения SQLite.
const FOREIGN_PRAGMAS: &[&str] = &[
    "analysis_limit",
    "application_id",
    "auto_vacuum",
    "automatic_index",
    "busy_timeout",
    "cache_size",
    "cache_spill",
    "cell_size_check",
    "checkpoint_fullfsync",
    "collation_list",
    "compile_options",
    "count_changes",
    "data_version",
    "default_cache_size",
    "defer_foreign_keys",
    "empty_result_callbacks",
    "encoding",
    "foreign_key_check",
    "foreign_keys",
    "freelist_count",
    "full_column_names",
    "fullfsync",
    "function_list",
    "hard_heap_limit",
    "ignore_check_constraints",
    "integrity_check",
    "journal_mode",
    "journal_size_limit",
    "legacy_alter_table",
    "locking_mode",
    "max_page_count",
    "module_list",
    "optimize",
    "page_count",
    "page_size",
    "pragma_list",
    "query_only",
    "quick_check",
    "read_uncommitted",
    "recursive_triggers",
    "reverse_unordered_selects",
    "schema_version",
    "secure_delete",
    "short_column_names",
    "soft_heap_limit",
    "synchronous",
    "temp_store",
    "threads",
    "trusted_schema",
    "user_version",
    "writable_schema",
];

/// Есть ли такая таблица у SQLite, хотя порт её не повторяет.
pub fn is_foreign_pragma(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.strip_prefix("pragma_")
        .is_some_and(|name| FOREIGN_PRAGMAS.contains(&name))
}

impl Pragma {
    pub fn by_name(name: &str) -> Option<Pragma> {
        let name = name.to_ascii_lowercase();
        Some(match name.strip_prefix("pragma_")? {
            "table_info" => Pragma::TableInfo,
            "table_xinfo" => Pragma::TableXInfo,
            "table_list" => Pragma::TableList,
            "index_list" => Pragma::IndexList,
            "index_info" => Pragma::IndexInfo,
            "index_xinfo" => Pragma::IndexXInfo,
            "foreign_key_list" => Pragma::ForeignKeyList,
            "database_list" => Pragma::DatabaseList,
            _ => return None,
        })
    }

    /// Столбцы; последние два — аргументы, их `*` не показывает.
    pub fn columns(self) -> &'static [&'static str] {
        match self {
            Pragma::TableInfo => &[
                "cid",
                "name",
                "type",
                "notnull",
                "dflt_value",
                "pk",
                "arg",
                "schema",
            ],
            Pragma::TableXInfo => &[
                "cid",
                "name",
                "type",
                "notnull",
                "dflt_value",
                "pk",
                "hidden",
                "arg",
                "schema",
            ],
            Pragma::TableList => &[
                "schema", "name", "type", "ncol", "wr", "strict", "arg", "schema",
            ],
            Pragma::IndexList => &[
                "seq", "name", "unique", "origin", "partial", "arg", "schema",
            ],
            Pragma::IndexInfo => &["seqno", "cid", "name", "arg", "schema"],
            Pragma::IndexXInfo => &[
                "seqno", "cid", "name", "desc", "coll", "key", "arg", "schema",
            ],
            Pragma::ForeignKeyList => &[
                "id",
                "seq",
                "table",
                "from",
                "to",
                "on_update",
                "on_delete",
                "match",
                "arg",
                "schema",
            ],
            Pragma::DatabaseList => &["seq", "name", "file", "arg", "schema"],
        }
    }

    /// Строки без столбцов-аргументов.
    pub fn rows(self, arg: Option<&str>) -> Vec<Vec<Value<'static>>> {
        let name = arg.unwrap_or("");
        match self {
            Pragma::TableInfo | Pragma::TableXInfo => match table(name) {
                Some(table) => table_info(&table, self == Pragma::TableXInfo),
                None => Vec::new(),
            },
            Pragma::TableList => table_list(name),
            Pragma::IndexList => index_list(name),
            Pragma::IndexInfo => index_info(name, false),
            Pragma::IndexXInfo => index_info(name, true),
            Pragma::ForeignKeyList => foreign_keys(name),
            Pragma::DatabaseList => vec![vec![number(0), text("main"), text("")]],
        }
    }
}

fn table_info(table: &TableDef, extended: bool) -> Vec<Vec<Value<'static>>> {
    let mut out = Vec::new();
    for column in &table.columns {
        let default = match &column.default {
            Some(default) => text(default.as_str()),
            None => Value::Null,
        };
        let not_null = column.not_null || (table.without_rowid && column.key > 0);
        let mut row = vec![
            number(out.len()),
            text(column.name.as_str()),
            text(column.decl.as_str()),
            flag(not_null),
            default,
            number(column.key),
        ];
        if extended {
            row.push(number(0));
        }
        out.push(row);
    }
    if table.is_virtual && extended {
        for name in [table.name.as_str(), "rank"] {
            let cid = number(out.len());
            out.push(vec![
                cid,
                text(name),
                text(""),
                number(0),
                Value::Null,
                number(0),
                number(1),
            ]);
        }
    }
    out
}

fn table_list(filter: &str) -> Vec<Vec<Value<'static>>> {
    let mut out = Vec::new();
    let mut add = |name: &str, kind: &str, columns: usize, plain: bool| {
        if filter.is_empty() || filter.eq_ignore_ascii_case(name) {
            let row = vec![
                text("main"),
                text(name),
                text(kind),
                number(columns),
                flag(plain),
                number(0),
            ];
            out.push(row);
        }
    };
    for (kind, name, _, sql) in ENTRIES {
        if *kind != "table" {
            continue;
        }
        let table = parse_table(name, sql);
        if table.is_virtual {
            add(name, "virtual", table.columns.len() + 2, false);
        } else {
            let kind = if is_shadow(name) { "shadow" } else { "table" };
            add(name, kind, table.columns.len(), table.without_rowid);
        }
    }
    add("sqlite_schema", "table", 5, false);
    out
}

struct IndexDef {
    name: String,
    table: String,
    columns: Vec<String>,
    origin: &'static str,
    unique: bool,
    partial: bool,
}

/// Указатели таблицы в порядке создания.
fn indexes(table: &TableDef) -> Vec<IndexDef> {
    let mut auto = table.auto_indexes().into_iter();
    let mut out = Vec::new();
    for (kind, name, owner, sql) in ENTRIES {
        if *kind != "index" || !owner.eq_ignore_ascii_case(table.name.as_str()) {
            continue;
        }
        if sql.is_empty() {
            if let Some((name, origin, columns)) = auto.next() {
                let table = table.name.clone();
                out.push(IndexDef {
                    name,
                    table,
                    columns,
                    origin,
                    unique: true,
                    partial: false,
                });
            }
            continue;
        }
        let mut r = reader(sql);
        while !r.done() && !r.is("(") {
            r.pos += 1;
        }
        let columns = r.names();
        out.push(IndexDef {
            name: name.to_string(),
            table: table.name.clone(),
            columns,
            origin: "c",
            unique: false,
            partial: r.is("WHERE"),
        });
    }
    if table.without_rowid {
        // Первичный ключ и есть таблица, но в списке он назван.
        for (name, origin, columns) in auto {
            let table = table.name.clone();
            out.insert(
                0,
                IndexDef {
                    name,
                    table,
                    columns,
                    origin,
                    unique: true,
                    partial: false,
                },
            );
        }
    }
    out
}

fn index_list(name: &str) -> Vec<Vec<Value<'static>>> {
    let mut out = Vec::new();
    let table = match table(name) {
        Some(table) => table,
        None => return out,
    };
    // Последний созданный стоит первым.
    for index in indexes(&table).iter().rev() {
        out.push(vec![
            number(out.len()),
            text(index.name.as_str()),
            flag(index.unique),
            text(index.origin),
            flag(index.partial),
        ]);
    }
    out
}

fn find_index(name: &str) -> Option<(TableDef, IndexDef)> {
    for (kind, owner, _, sql) in ENTRIES {
        if *kind != "table" {
            continue;
        }
        let table = parse_table(owner, sql);
        for index in indexes(&table) {
            if index.name.eq_ignore_ascii_case(name) {
                return Some((table, index));
            }
        }
    }
    None
}

/// Есть ли у таблицы указатель с таким именем (`INDEXED BY`).
pub fn has_index(table: &str, index: &str) -> bool {
    match find_index(index) {
        Some((_, found)) => found.table.eq_ignore_ascii_case(table),
        None => false,
    }
}

fn index_info(name: &str, extended: bool) -> Vec<Vec<Value<'static>>> {
    let mut out: Vec<Vec<Value<'static>>> = Vec::new();
    let (table, index) = match find_index(name) {
        Some(found) => found,
        None => return out,
    };
    for column in &index.columns {
        let place = table.column(column.as_str());
        // -1 — rowid, -2 — выражение.
        let cid = match place {
            Some(at) if table.key == Some(at) => -1,
            Some(at) => at as i64,
            None => -2,
        };
        let mut row = vec![
            number(out.len()),
            Value::Int(cid),
            optional(column.as_str()),
        ];
        if extended {
            row.push(number(0));
            row.push(text("BINARY"));
            row.push(number(1));
        }
        out.push(row);
    }
    if !extended {
        return out;
    }
    let mut rest: Vec<(i64, Value)> = Vec::new();
    if table.without_rowid {
        let mut at = 0;
        for column in &table.columns {
            let listed = index
                .columns
                .iter()
                .any(|c| c.eq_ignore_ascii_case(column.name.as_str()));
            if !listed && (column.key > 0 || index.origin == "pk") {
                rest.push((at, text(column.name.as_str())));
            }
            at += 1;
        }
    } else {
        rest.push((-1, Value::Null));
    }
    for (cid, name) in rest {
        let place = number(out.len());
        out.push(vec![
            place,
            Value::Int(cid),
            name,
            number(0),
            text("BINARY"),
            number(0),
        ]);
    }
    out
}

fn foreign_keys(name: &str) -> Vec<Vec<Value<'static>>> {
    let mut out = Vec::new();
    let table = match table(name) {
        Some(table) => table,
        None => return out,
    };
    for column in table.columns.iter().rev() {
        if let Some((target, to, action)) = &column.reference {
            out.push(vec![
                number(out.len()),
                number(0),
                text(target.as_str()),
                text(column.name.as_str()),
                text(to.as_str()),
                text("NO ACTION"),
                text(action.as_str()),
                text("NONE"),
            ]);
        }
    }
    out
}

/// Имена таблиц для подсказки об ошибке: без служебных `sqlite_*` и `fts_*`.
pub fn hint_tables() -> Vec<&'static str> {
    let mut out = Vec::new();
    for (kind, name, _, _) in ENTRIES {
        if *kind == "table" && !name.starts_with("sqlite_") && !name.starts_with("fts_") {
            out.push(*name);
        }
    }
    out
}

/// Пустой blob: содержимое файла крупнее предела.
pub fn empty_blob<'a>() -> Value<'a> {
    blob_value(Vec::new())
}
