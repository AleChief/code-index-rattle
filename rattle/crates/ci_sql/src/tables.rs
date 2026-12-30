//! Таблицы, из которых читает запрос: столбцы значений. Наполняет их вызывающий.

use crate::error::{Res, check_time};
use crate::exec::{MAX_MEMORY, no_memory};
use crate::plan::ROWID;
use crate::value::Value;
use std::time::Instant;

/// Таблицы index.db, данные которых есть в моделях порта.
const NAMES: [&str; 35] = [
    "sqlite_master",
    "files",
    "sqlite_sequence",
    "functions",
    "classes",
    "imports",
    "calls",
    "variables",
    "file_contents",
    "text_contents",
    "file_parse_issues",
    "file_marks",
    "metadata_objects",
    "config_manifest",
    "metadata_forms",
    "event_subscriptions",
    "subscription_defined_types",
    "proc_call_graph",
    "metadata_modules",
    "exported_procs",
    "procedure_enrichment",
    "embedding_meta",
    "data_links",
    "direct_edge_files",
    "module_variable_users",
    "role_rights",
    "role_rights_flags",
    "role_rights_details",
    "metadata_parse_issues",
    "metadata_code_usages",
    "dcs_schemas",
    "dcs_datasets",
    "sqlite_schema",
    "sqlite_temp_master",
    "sqlite_temp_schema",
];

/// `None` — таблица есть у оригинала, но её данных нет в моделях порта.
pub fn number(name: &str) -> Option<usize> {
    NAMES
        .iter()
        .position(|known| known.eq_ignore_ascii_case(name))
}

/// Имя таблицы по номеру из `TableUse`.
pub fn name(number: usize) -> &'static str {
    NAMES.get(number).copied().unwrap_or("")
}

/// Тексты, которые хранятся на диске: целиком в память они могут и не поместиться,
/// поэтому запрос берёт их по одному.
pub trait Texts {
    /// Значение строки `row` столбца, который источник знает под номером `column`.
    fn value(&self, column: usize, row: usize) -> Value<'static>;
}

/// Учёт памяти под столбцы таблиц и срок их загрузки.
pub struct Budget {
    used: usize,
    steps: usize,
    deadline: Option<Instant>,
}

impl Budget {
    pub fn new(deadline: Option<Instant>) -> Budget {
        Budget {
            used: 0,
            steps: 0,
            deadline,
        }
    }

    fn add(&mut self, size: usize) -> Res<()> {
        self.used = self.used.saturating_add(size);
        if self.used > MAX_MEMORY {
            return no_memory();
        }
        Ok(())
    }

    /// Место под столбец из `rows` строк.
    pub fn column(&mut self, rows: usize) -> Res<()> {
        self.add(rows.saturating_mul(std::mem::size_of::<Value>()))
    }

    /// Очередное значение столбца: место уже учтено, а построенный текст — нет.
    pub fn value(&mut self, value: &Value) -> Res<()> {
        self.tick()?;
        match value {
            Value::Str(text) | Value::Json(text) => self.add(text.len() + 40),
            Value::Blob(bytes) => self.add(bytes.len() + 40),
            _ => Ok(()),
        }
    }

    pub fn tick(&mut self) -> Res<()> {
        self.steps += 1;
        if self.steps % 512 == 0 {
            return self.check_time();
        }
        Ok(())
    }

    pub fn check_time(&self) -> Res<()> {
        check_time(self.deadline)
    }
}

#[derive(Clone, Default)]
pub enum Column<'a> {
    /// Столбец в запросе не упомянут.
    #[default]
    Absent,
    /// Номер строки с единицы.
    Number,
    Same(Value<'a>),
    Values(Vec<Value<'a>>),
    /// Источник текстов и номер столбца в нём.
    Texts(&'a dyn Texts, usize),
}

#[derive(Clone, Default)]
pub struct Table<'a> {
    pub rows: usize,
    pub columns: Vec<Column<'a>>,
}

impl<'a> Table<'a> {
    pub fn value(&self, row: usize, col: usize) -> Value<'a> {
        if col == ROWID {
            return Value::Int(row as i64 + 1);
        }
        match self.columns.get(col) {
            Some(Column::Number) => Value::Int(row as i64 + 1),
            Some(Column::Same(value)) => value.clone(),
            Some(Column::Values(values)) => values.get(row).cloned().unwrap_or(Value::Null),
            Some(Column::Texts(source, column)) => source.value(*column, row),
            _ => Value::Null,
        }
    }
}

/// Готовые строки — в столбцы.
pub fn from_rows<'a>(width: usize, rows: Vec<Vec<Value<'a>>>) -> Table<'a> {
    let mut columns: Vec<Vec<Value<'a>>> = vec![Vec::with_capacity(rows.len()); width];
    let count = rows.len();
    for row in rows {
        let mut col = 0;
        for value in row {
            if col < width {
                columns[col].push(value);
            }
            col += 1;
        }
    }
    Table {
        rows: count,
        columns: columns.into_iter().map(Column::Values).collect(),
    }
}
