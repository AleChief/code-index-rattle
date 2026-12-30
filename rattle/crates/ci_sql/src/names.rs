//! Поиск имени столбца по правилам `lookupName` SQLite.

use crate::ast::{Join, Window};
use crate::builder::Builder;
use crate::error::{NO_OFFSET, Res, prepare};
use crate::func::Func;
use crate::plan::{AggCall, Col, Node, ROWID, WindowCall};
use crate::schema::is_master;
use crate::value::{Affinity, Collation, Value, text_value};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Имя, под которым столбец виден сквозь скобки: `(a JOIN b)`.
#[derive(Debug, Clone, Default)]
pub struct Nested {
    /// Пусто у общего столбца USING: его имя таблицы не уточняет.
    pub table: String,
    pub name: String,
    pub rowid: bool,
    /// Общий столбец USING.
    pub using: bool,
}

/// Элемент FROM.
#[derive(Debug, Clone)]
pub struct Item {
    pub slot: usize,
    pub alias: Option<String>,
    pub table: String,
    /// Это таблица базы, а не подзапрос или функция.
    pub stored: bool,
    pub columns: Rc<Vec<Col>>,
    /// Заполнено у скобок без псевдонима.
    pub nested: Option<Rc<Vec<Nested>>>,
    /// Столбец, который заменяет rowid; `ROWID` — номер строки.
    pub rowid: Option<usize>,
    pub using: Vec<String>,
    pub join: Join,
}

/// Столбец результата, видимый другим частям SELECT.
#[derive(Debug, Clone)]
pub struct Alias<'a> {
    pub name: String,
    pub nodes: Vec<Node<'a>>,
}

/// Уровень вложенности запроса.
#[derive(Debug, Clone, Default)]
pub struct Scope<'q, 'a> {
    pub items: Vec<Item>,
    pub aliases: Vec<Alias<'a>>,
    pub use_aliases: bool,
    pub allow_agg: bool,
    pub allow_win: bool,
    /// Разбираются WHERE и ON: итогов тогда ещё нет.
    pub filtering: bool,
    pub agg_slot: usize,
    pub aggs: Vec<AggCall<'a>>,
    /// Имена и места агрегатов для сообщений.
    pub agg_names: Vec<(String, usize)>,
    /// Первый агрегат этого SELECT, записанный во вложенном: имя и место.
    pub deep: Option<(String, usize)>,
    pub win_slot: usize,
    pub wins: Vec<WindowCall<'a>>,
    pub win_defs: &'q [(String, Window)],
}

pub fn is_rowid(name: &str) -> bool {
    ["rowid", "oid", "_rowid_"]
        .iter()
        .any(|n| n.eq_ignore_ascii_case(name))
}

/// Имена столбцов подзапроса: повтор получает номер — `id`, `id:1`.
#[derive(Default)]
pub struct Names {
    seen: HashSet<String>,
    /// До какого номера заняты имена с этой основой.
    last: HashMap<String, usize>,
}

impl Names {
    pub fn add(&mut self, name: String) -> String {
        if self.seen.insert(name.to_ascii_lowercase()) {
            return name;
        }
        let digits = name.trim_end_matches(|c: char| c.is_ascii_digit());
        let stem = digits.strip_suffix(':').unwrap_or(name.as_str());
        let last = self.last.entry(stem.to_ascii_lowercase()).or_default();
        loop {
            *last += 1;
            let out = format!("{stem}:{last}");
            if self.seen.insert(out.to_ascii_lowercase()) {
                return out;
            }
        }
    }
}

fn has_name(list: &[String], name: &str) -> bool {
    list.iter().any(|n| n.eq_ignore_ascii_case(name))
}

pub fn column_index(columns: &[Col], name: &str) -> Option<usize> {
    columns
        .iter()
        .position(|c| c.name.eq_ignore_ascii_case(name))
}

impl Item {
    pub fn column(&self, col: usize) -> Node<'static> {
        if self.rowid == Some(col) {
            let affinity = Affinity::Integer;
            return Node::Column {
                slot: self.slot,
                col,
                affinity,
                collation: None,
            };
        }
        let (affinity, collation) = match self.columns.get(col) {
            Some(column) => (column.affinity, column.collation),
            None => (Affinity::None, None),
        };
        let collation = Some(collation.unwrap_or(Collation::Binary));
        Node::Column {
            slot: self.slot,
            col,
            affinity,
            collation,
        }
    }

    /// Подходит ли имя таблицы перед точкой.
    fn is_called(&self, name: &str) -> bool {
        match &self.alias {
            Some(alias) => alias.eq_ignore_ascii_case(name),
            None => {
                self.table.eq_ignore_ascii_case(name)
                    || (is_master(self.table.as_str()) && is_master(name))
            }
        }
    }

    /// Имя, под которым элемент раскрывает `*`.
    pub fn label(&self) -> &str {
        match &self.alias {
            Some(alias) => alias.as_str(),
            None => self.table.as_str(),
        }
    }
}

/// Найденные столбцы одного уровня: номер элемента и столбца.
#[derive(Default)]
struct Matches {
    count: usize,
    /// Последнее совпадение.
    found: Option<(usize, usize)>,
    /// Прежние совпадения для `FULL JOIN … USING`.
    full: Vec<(usize, usize)>,
    ambiguous: bool,
    /// Сколько таблиц могли бы дать rowid.
    rowids: usize,
    rowid_item: usize,
}

impl Matches {
    /// Учесть совпадение. Общий столбец USING берётся слева, у RIGHT — справа,
    /// у FULL — из обеих сторон.
    fn add(&mut self, items: &[Item], item: usize, col: usize, name: &str) -> bool {
        if self.count > 0 {
            let same_item = self.found.is_some_and(|f| f.0 == item);
            let join = items[item].join;
            if !has_name(&items[item].using, name) || same_item {
                self.full.clear();
                self.ambiguous = true;
            } else if !join.right {
                return false;
            } else if !join.left {
                self.count = 0;
                self.full.clear();
            } else if let Some(found) = self.found {
                self.full.push(found);
            }
        }
        self.count += 1;
        self.found = Some((item, col));
        true
    }
}

fn scan(items: &[Item], table: Option<&str>, name: &str) -> Matches {
    let mut out = Matches::default();
    let mut at = 0;
    while at < items.len() {
        let item = &items[at];
        if let Some(nested) = &item.nested {
            let mut hit = false;
            let mut col = 0;
            for entry in nested.iter() {
                let same_table = table.is_none_or(|t| t.eq_ignore_ascii_case(entry.table.as_str()));
                if same_table && !entry.rowid && entry.name.eq_ignore_ascii_case(name) {
                    if out.add(items, at, col, name) {
                        hit = true;
                        out.rowids += 1;
                        if entry.using {
                            break;
                        }
                    }
                } else if same_table && entry.rowid && is_rowid(name) && out.count == 0 {
                    out.rowids += 1;
                    out.found = Some((at, col));
                    out.rowid_item = at;
                }
                col += 1;
            }
            if hit || table.is_none() {
                at += 1;
                continue;
            }
        }
        if table.is_none_or(|t| item.is_called(t)) {
            if let Some(col) = column_index(&item.columns, name) {
                out.add(items, at, col, name);
            }
            if out.count == 0 {
                if let Some(rowid) = item.rowid {
                    out.rowids += 1;
                    out.rowid_item = at;
                    out.found = Some((at, rowid));
                }
            }
        }
        at += 1;
    }
    out
}

impl<'q, 'a> Builder<'q, 'a> {
    /// Отметить столбец нужным и вернуть чтение из него.
    pub fn read(&mut self, item: &Item, col: usize) -> Node<'a> {
        self.use_column(item.slot, col);
        item.column(col)
    }

    /// Разрешить имя `[db.][table.]name`.
    pub fn lookup(
        &mut self,
        db: Option<&str>,
        table: Option<&str>,
        name: &str,
        quoted: bool,
        at: usize,
    ) -> Res<Node<'a>> {
        let known_db = match db {
            Some(db) => db.eq_ignore_ascii_case("main") || db.eq_ignore_ascii_case("temp"),
            None => true,
        };
        let mut level = self.scopes.len();
        let mut count = 0;
        while level > 0 && known_db {
            level -= 1;
            let mut found = scan(&self.scopes[level].items, table, name);
            if found.count == 0 && found.rowids >= 1 && is_rowid(name) {
                found.count = found.rowids;
            }
            count = found.count;
            if count == 1 {
                if let Some((item, col)) = found.found {
                    let item = self.scopes[level].items[item].clone();
                    return Ok(self.read(&item, col));
                }
            }
            if count > 1 {
                if !found.ambiguous && found.full.len() + 1 == count {
                    return Ok(self.full_join_column(level, &found));
                }
                break;
            }
            if table.is_none() && self.scopes[level].use_aliases {
                if let Some(node) = self.alias(level, name)? {
                    return Ok(node);
                }
            }
        }
        if count == 0 && table.is_none() {
            if quoted {
                return Ok(Node::Const(text_value(name.to_string())));
            }
            if name.eq_ignore_ascii_case("true") || name.eq_ignore_ascii_case("false") {
                return Ok(Node::Const(Value::Int(
                    name.eq_ignore_ascii_case("true") as i64
                )));
            }
        }
        let what = if count == 0 {
            "no such column"
        } else {
            "ambiguous column name"
        };
        let mut full = String::new();
        for part in [db, table].into_iter().flatten() {
            full.push_str(part);
            full.push('.');
        }
        full.push_str(name);
        prepare(format!("{what}: {full}"), at)
    }

    fn full_join_column(&mut self, level: usize, found: &Matches) -> Node<'a> {
        let mut args = Vec::new();
        for (item, col) in found.full.iter().chain(found.found.iter()) {
            let item = self.scopes[level].items[*item].clone();
            args.push(self.read(&item, *col));
        }
        Node::Call {
            func: Func::Coalesce,
            args,
            collation: Collation::Binary,
            deferred: true,
        }
    }

    fn alias(&mut self, level: usize, name: &str) -> Res<Option<Node<'a>>> {
        let scope = &self.scopes[level];
        let alias = match scope
            .aliases
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(name))
        {
            Some(alias) => alias,
            None => return Ok(None),
        };
        let mut slots = Vec::new();
        for node in &alias.nodes {
            node.slots(&self.program.selects, &mut slots);
        }
        if !scope.allow_agg && slots.contains(&scope.agg_slot) {
            return prepare(
                format!("misuse of aliased aggregate {}", alias.name),
                NO_OFFSET,
            );
        }
        let inner = level + 1 != self.scopes.len();
        if slots.contains(&scope.win_slot) && (!scope.allow_win || inner) {
            return prepare(
                format!("misuse of aliased window function {}", alias.name),
                NO_OFFSET,
            );
        }
        if alias.nodes.len() != 1 {
            return prepare("row value misused".to_string(), NO_OFFSET);
        }
        Ok(Some(alias.nodes[0].clone()))
    }

    /// Найти столбец `name` среди элементов `from..to` (`tableAndColumnIndex`).
    /// `natural` не замечает скрытых столбцов.
    pub fn find_left(
        &self,
        items: &[Item],
        from: usize,
        to: usize,
        name: &str,
        natural: bool,
    ) -> Option<(usize, usize)> {
        let mut at = from;
        while at <= to && at < items.len() {
            if let Some(col) = column_index(&items[at].columns, name) {
                if !natural || !items[at].columns[col].hidden {
                    return Some((at, col));
                }
            }
            at += 1;
        }
        None
    }
}

/// Столбец `ROWID` не хранится: это номер строки.
pub fn is_row_number(col: usize) -> bool {
    col == ROWID
}
