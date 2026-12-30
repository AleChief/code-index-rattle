//! Значения TOML вместе с их местами в тексте.

use ci_json::Json;
use std::collections::BTreeMap;

/// До стольких ключей таблица просматривается подряд, дальше заводится указатель.
const SMALL_TABLE: usize = 16;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Text(String),
    Int(i64),
    /// Может быть бесконечностью или `nan`.
    Float(f64),
    Bool(bool),
    /// Дата и время в единой записи: `1979-05-27T07:32:00Z`.
    Time(String),
    Array(Vec<Item>),
    /// `{ a = 1 }`
    Inline(Table),
    /// `[a]` или таблица из точечного ключа.
    Table(Table),
    /// `[[a]]`
    Tables(Vec<Table>),
}

/// Значение и его место: байты `start..end`.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub value: Value,
    pub start: usize,
    pub end: usize,
}

/// Ключ с местом (вместе с кавычками, если они есть) и значением.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub key: String,
    pub start: usize,
    pub end: usize,
    pub item: Item,
}

/// Таблица. Поля стоят в порядке появления в тексте.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub fields: Vec<Field>,
    /// Место от заголовка до конца последнего значения.
    pub start: usize,
    pub end: usize,
    /// Место сразу за последней строкой таблицы: сюда дописывают новый ключ.
    pub body_end: usize,
    /// Создана попутно, а не своим заголовком.
    pub(crate) is_implicit: bool,
    /// Создана точечным ключом.
    pub(crate) is_dotted: bool,
    /// Номер поля по ключу; пуст, пока таблица мала.
    places: BTreeMap<String, usize>,
}

impl Value {
    /// Название типа, как в сообщениях крейта `toml`.
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Text(_) => "string",
            Value::Int(_) => "integer",
            Value::Float(_) => "float",
            Value::Bool(_) => "boolean",
            Value::Time(_) => "datetime",
            Value::Array(_) => "array",
            Value::Inline(_) => "inline table",
            Value::Table(_) => "table",
            Value::Tables(_) => "array of tables",
        }
    }

    /// Дата, бесконечность и `nan` становятся строками: в JSON их нет.
    pub fn into_json(self) -> Json {
        match self {
            Value::Text(text) => Json::String(text),
            Value::Int(number) => Json::Int(number),
            Value::Float(number) => float_json(number),
            Value::Bool(flag) => Json::Bool(flag),
            Value::Time(text) => Json::String(text),
            Value::Array(items) => {
                let mut list = Vec::with_capacity(items.len());
                for item in items {
                    list.push(item.value.into_json());
                }
                Json::Array(list)
            }
            Value::Inline(table) => table.into_json(),
            Value::Table(table) => table.into_json(),
            Value::Tables(tables) => {
                let mut list = Vec::with_capacity(tables.len());
                for table in tables {
                    list.push(table.into_json());
                }
                Json::Array(list)
            }
        }
    }
}

fn float_json(number: f64) -> Json {
    if number.is_finite() {
        Json::Float(number)
    } else if number.is_nan() {
        Json::text("nan")
    } else if number > 0.0 {
        Json::text("inf")
    } else {
        Json::text("-inf")
    }
}

impl Table {
    // Другим крейтам — эти методы: доступ к полям рекурсивной структуры с закрытыми
    // полями Rattle снаружи её крейта пока не доказывает.
    pub fn all(&self) -> &[Field] {
        self.fields.as_slice()
    }

    /// Начало и конец таблицы в тексте.
    pub fn span(&self) -> (usize, usize) {
        (self.start, self.end)
    }

    pub(crate) fn new() -> Table {
        Table {
            fields: Vec::new(),
            start: 0,
            end: 0,
            body_end: 0,
            is_implicit: false,
            is_dotted: false,
            places: BTreeMap::new(),
        }
    }

    pub(crate) fn implicit(is_dotted: bool) -> Table {
        let mut table = Table::new();
        table.is_implicit = true;
        table.is_dotted = is_dotted;
        table
    }

    pub fn into_json(self) -> Json {
        let mut list = Vec::with_capacity(self.fields.len());
        for field in self.fields {
            list.push((field.key, field.item.value.into_json()));
        }
        Json::Object(list)
    }

    /// Номер поля с таким ключом.
    pub fn position(&self, key: &str) -> Option<usize> {
        if self.fields.len() > SMALL_TABLE {
            return self.places.get(key).copied();
        }
        let mut i = 0;
        while i < self.fields.len() {
            if self.fields[i].key.as_str() == key {
                return Some(i);
            }
            i += 1;
        }
        None
    }

    pub fn get(&self, key: &str) -> Option<&Field> {
        let place = self.position(key)?;
        self.fields.get(place)
    }

    /// Добавляет поле, ключа которого в таблице ещё нет, и возвращает его номер.
    pub(crate) fn push(&mut self, field: Field) -> usize {
        let place = self.fields.len();
        if place == SMALL_TABLE {
            let mut i = 0;
            while i < place {
                self.places.insert(self.fields[i].key.clone(), i);
                i += 1;
            }
        }
        if place >= SMALL_TABLE {
            self.places.insert(field.key.clone(), place);
        }
        self.fields.push(field);
        place
    }
}
