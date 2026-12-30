//! Множество строк с поиском по хешу: DISTINCT, UNION, группы, `IN`.

use crate::error::{Res, check_time};
use crate::value::{Collation, Value, hash_value, same};
use std::time::Instant;

const NONE: u32 = u32::MAX;

/// Строки одинаковой ширины. NULL равен NULL, 1 равна 1.0.
#[derive(Debug, Clone, Default)]
pub struct RowTable<'a> {
    collations: Vec<Collation>,
    cells: Vec<Value<'a>>,
    hashes: Vec<u64>,
    /// Начала цепочек; длина — степень двойки.
    heads: Vec<u32>,
    next: Vec<u32>,
}

pub fn hash_row(row: &[Value], collations: &[Collation]) -> u64 {
    let mut hash = 0;
    let mut i = 0;
    while i < row.len() {
        hash = hash_value(
            &row[i],
            collations.get(i).copied().unwrap_or_default(),
            hash,
        );
        i += 1;
    }
    hash
}

fn equal_rows(a: &[Value], b: &[Value], collations: &[Collation]) -> bool {
    let mut i = 0;
    while i < a.len() {
        if !same(&a[i], &b[i], collations[i]) {
            return false;
        }
        i += 1;
    }
    true
}

impl<'a> RowTable<'a> {
    pub fn new(collations: Vec<Collation>) -> RowTable<'a> {
        RowTable {
            collations,
            ..RowTable::default()
        }
    }

    pub fn len(&self) -> usize {
        self.hashes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.hashes.is_empty()
    }

    pub fn row(&self, at: usize) -> &[Value<'a>] {
        let width = self.collations.len();
        &self.cells[at * width..(at + 1) * width]
    }

    fn position(&self, row: &[Value], hash: u64) -> Option<usize> {
        if self.heads.is_empty() {
            return None;
        }
        let mut at = self.heads[hash as usize & (self.heads.len() - 1)];
        while at != NONE {
            let found = at as usize;
            if self.hashes[found] == hash && equal_rows(self.row(found), row, &self.collations) {
                return Some(found);
            }
            at = self.next[found];
        }
        None
    }

    pub fn find(&self, row: &[Value]) -> Option<usize> {
        self.position(row, hash_row(row, &self.collations))
    }

    fn grow(&mut self) {
        let size = (self.heads.len() * 2).max(16);
        self.heads = vec![NONE; size];
        let mut at = 0;
        while at < self.hashes.len() {
            let head = self.hashes[at] as usize & (size - 1);
            self.next[at] = self.heads[head];
            self.heads[head] = at as u32;
            at += 1;
        }
    }

    /// Номер строки и признак того, что её раньше не было.
    pub fn insert(&mut self, row: &[Value<'a>]) -> (usize, bool) {
        let hash = hash_row(row, &self.collations);
        if let Some(at) = self.position(row, hash) {
            return (at, false);
        }
        if self.hashes.len() >= self.heads.len() {
            self.grow();
        }
        let at = self.hashes.len();
        let head = hash as usize & (self.heads.len() - 1);
        self.hashes.push(hash);
        self.next.push(self.heads[head]);
        self.heads[head] = at as u32;
        for value in row {
            self.cells.push(value.clone());
        }
        (at, true)
    }
}

/// Строки, разложенные по местам, где стоит NULL.
#[derive(Debug, Clone, Default)]
struct Groups<'a> {
    /// Наборы пустых мест: 1 — NULL, 0 — значение.
    places: RowTable<'a>,
    /// Строки каждого набора.
    tables: Vec<RowTable<'a>>,
    size: usize,
}

impl<'a> Groups<'a> {
    fn new(width: usize) -> Groups<'a> {
        Groups {
            places: RowTable::new(vec![Collation::Binary; width]),
            ..Groups::default()
        }
    }

    fn add(&mut self, row: &[Value<'a>], collations: &[Collation]) {
        let mut places = Vec::with_capacity(row.len());
        for value in row {
            places.push(Value::Int(value.is_null() as i64));
        }
        let (at, new) = self.places.insert(&places);
        if new {
            self.tables.push(RowTable::new(collations.to_vec()));
            self.size += 200 + row.len() * 32;
        }
        if self.tables[at].insert(row).1 {
            self.size += 16 + row.len() * 24;
        }
    }

    /// Есть ли строка, равная `row` во всех столбцах, где у обеих не NULL. Пустые
    /// места `row` должны быть пусты и у всех строк здесь.
    fn matches(&self, row: &[Value<'a>], deadline: Option<Instant>) -> Res<bool> {
        let mut at = 0;
        while at < self.tables.len() {
            if at % 256 == 255 {
                check_time(deadline)?;
            }
            if self.tables[at]
                .find(&erase(row, self.places.row(at)))
                .is_some()
            {
                return Ok(true);
            }
            at += 1;
        }
        Ok(false)
    }
}

/// Строка, в которой места, отмеченные в `places`, пусты.
fn erase<'a>(row: &[Value<'a>], places: &[Value<'a>]) -> Vec<Value<'a>> {
    let mut out = Vec::with_capacity(row.len());
    for (value, place) in row.iter().zip(places) {
        out.push(match place {
            Value::Int(0) => value.clone(),
            _ => Value::Null,
        });
    }
    out
}

/// Больше памяти под копии строк со стёртыми столбцами не держать.
const MAX_ERASED: usize = 64 << 20;

/// Правая часть `IN`. Искать среди строк с NULL нужно по тем столбцам, где NULL нет
/// ни в строке, ни в искомой, поэтому такие строки разложены по пустым местам.
#[derive(Debug, Clone, Default)]
pub struct ValueSet<'a> {
    /// Строки без NULL.
    pub table: RowTable<'a>,
    pub has_null: bool,
    /// Строки с NULL; нужны только сравнению нескольких столбцов.
    partial: Groups<'a>,
    /// Все строки, у которых стёрты столбцы, пустые у искомой: места и строки.
    erased: Vec<(Vec<Value<'a>>, Groups<'a>)>,
}

impl<'a> ValueSet<'a> {
    pub fn new(collations: Vec<Collation>) -> ValueSet<'a> {
        ValueSet {
            has_null: false,
            partial: Groups::new(collations.len()),
            erased: Vec::new(),
            table: RowTable::new(collations),
        }
    }

    pub fn add(&mut self, row: &[Value<'a>]) {
        if !row.iter().any(|v| v.is_null()) {
            self.table.insert(row);
            return;
        }
        self.has_null = true;
        if row.len() > 1 {
            self.partial.add(row, &self.table.collations);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.table.is_empty() && !self.has_null
    }

    /// `value IN (…)`: `None` — NULL.
    pub fn has(&self, value: &Value) -> Option<bool> {
        if self.is_empty() {
            return Some(false);
        }
        if value.is_null() {
            return None;
        }
        if self.table.find(std::slice::from_ref(value)).is_some() {
            return Some(true);
        }
        if self.has_null { None } else { Some(false) }
    }

    /// `row IN (…)`: `None` — NULL, то есть одна из строк отличается от `row` только на NULL.
    pub fn contains(&mut self, row: &[Value<'a>], deadline: Option<Instant>) -> Res<Option<bool>> {
        if let [value] = row {
            return Ok(self.has(value));
        }
        if self.is_empty() {
            return Ok(Some(false));
        }
        let unknown = if row.iter().any(|v| v.is_null()) {
            let at = self.erase_places(row, deadline)?;
            self.erased[at].1.matches(row, deadline)?
        } else if self.table.find(row).is_some() {
            return Ok(Some(true));
        } else {
            self.partial.matches(row, deadline)?
        };
        Ok(if unknown { None } else { Some(false) })
    }

    /// Номер в `erased` для пустых мест строки `row`.
    fn erase_places(&mut self, row: &[Value<'a>], deadline: Option<Instant>) -> Res<usize> {
        let mut places = Vec::with_capacity(row.len());
        for value in row {
            places.push(Value::Int(value.is_null() as i64));
        }
        let binary = vec![Collation::Binary; places.len()];
        let mut size = 0;
        let mut at = 0;
        while at < self.erased.len() {
            if equal_rows(&self.erased[at].0, &places, &binary) {
                return Ok(at);
            }
            size += self.erased[at].1.size;
            at += 1;
        }
        let mut groups = Groups::new(row.len());
        let mut steps = 0;
        for table in std::iter::once(&self.table).chain(&self.partial.tables) {
            let mut at = 0;
            while at < table.len() {
                steps += 1;
                if steps % 512 == 0 {
                    check_time(deadline)?;
                }
                groups.add(&erase(table.row(at), &places), &self.table.collations);
                at += 1;
            }
        }
        if size + groups.size > MAX_ERASED {
            self.erased.clear();
        }
        self.erased.push((places, groups));
        Ok(self.erased.len() - 1)
    }
}
