//! FROM: таблицы, подзапросы, `WITH`, табличные функции и условия USING.

use crate::ast::{self, Compound, Cte, Expr, FromItem};
use crate::builder::{Builder, Owner, Part, parts_of, same_width};
use crate::error::{NO_OFFSET, Res, prepare, unsupported};
use crate::func::Func;
use crate::names::{Item, Names, Nested, Scope};
use crate::plan::{
    CmpOp, Col, Cond, CorePlan, ItemPlan, Node, ROWID, SelectPlan, Source, compare_node,
};
use crate::schema::{self, Pragma};
use crate::value::{Affinity, Collation};
use std::rc::Rc;

const MAX_ITEMS: usize = 64;

/// Одно `WITH`: его таблицы и то, что о них уже известно.
pub struct Frame<'q> {
    ctes: &'q [Cte],
    parent: Option<usize>,
    states: Vec<CteState>,
}

#[derive(Clone, Default)]
struct CteState {
    /// Готовый SELECT, который не зависит от внешних строк.
    shared: Option<usize>,
    /// Ссылка на эту таблицу сейчас запрещена: шаблон сообщения.
    error: Option<&'static str>,
}

/// Результат разбора FROM.
#[derive(Default)]
pub struct From<'a> {
    pub items: Vec<Item>,
    pub plans: Vec<ItemPlan<'a>>,
    /// Условия USING и NATURAL.
    pub conds: Vec<Cond<'a>>,
}

/// Таблица, на которую ссылается рекурсивная часть `WITH`.
#[derive(Clone)]
pub struct Working {
    frame: usize,
    cte: usize,
    name: String,
    columns: Rc<Vec<Col>>,
    /// Место текущей строки во время выполнения.
    number: usize,
}

struct Placed {
    source: Source,
    table: String,
    columns: Rc<Vec<Col>>,
    nested: Option<Rc<Vec<Nested>>>,
    rowid: Option<usize>,
    owner: Owner,
}

fn plain(name: &str, affinity: Affinity) -> Col {
    Col {
        name: name.to_string(),
        affinity,
        collation: Some(Collation::Binary),
        hidden: false,
        no_expand: false,
    }
}

/// Столбцы `json_each` и `json_tree`; последние два — аргументы.
fn json_columns() -> Vec<Col> {
    let names = [
        "key", "value", "type", "atom", "id", "parent", "fullkey", "path", "json", "root",
    ];
    let mut out = Vec::new();
    for name in names {
        let mut column = plain(name, Affinity::Blob);
        column.hidden = out.len() >= 8;
        out.push(column);
    }
    out
}

fn pragma_columns(pragma: Pragma) -> Vec<Col> {
    let names = pragma.columns();
    let mut out = Vec::new();
    for name in names {
        let mut column = plain(name, Affinity::Blob);
        column.hidden = out.len() + 2 >= names.len();
        out.push(column);
    }
    out
}

/// Ссылается ли эта часть FROM прямо на таблицу `name` из `WITH`.
fn names_cte(item: &FromItem, name: &str) -> bool {
    match &item.source {
        ast::Source::Table {
            db: None,
            name: table,
            ..
        } => table.eq_ignore_ascii_case(name),
        _ => false,
    }
}

impl<'q, 'a> Builder<'q, 'a> {
    pub fn push_frame(&mut self, ctes: &'q [Cte]) {
        let states = vec![CteState::default(); ctes.len()];
        self.frames.push(Frame {
            ctes,
            parent: self.frame,
            states,
        });
        self.frame = Some(self.frames.len() - 1);
    }

    fn find_cte(&self, name: &str) -> Option<(usize, usize)> {
        let mut frame = self.frame;
        while let Some(at) = frame {
            let found = self.frames[at]
                .ctes
                .iter()
                .position(|c| c.name.eq_ignore_ascii_case(name));
            if let Some(cte) = found {
                return Some((at, cte));
            }
            frame = self.frames[at].parent;
        }
        None
    }

    /// Разобрать список FROM. Внешние SELECT видны подзапросам, соседи — нет.
    pub fn from_items(&mut self, list: &'q [FromItem]) -> Res<From<'a>> {
        let working = self.working.take();
        if list.len() > MAX_ITEMS {
            return prepare("at most 64 tables in a join".to_string(), NO_OFFSET);
        }
        let mut out = From::default();
        for item in list {
            let placed = match self.working_table(item, working.as_ref()) {
                Some(placed) => placed,
                None => self.source(item)?,
            };
            let slot = self.new_slot(placed.owner);
            if let Source::Derived(select) = &placed.source {
                self.program.selects[*select].uses += 1;
            }
            let join = item.join;
            out.plans.push(ItemPlan {
                slot,
                source: placed.source,
                args: Vec::new(),
                left: join.left,
                right: join.right,
                open_left: join.left,
                open_right: join.right,
                fixed: join.cross,
            });
            out.items.push(Item {
                slot,
                alias: item.alias.clone(),
                table: placed.table,
                stored: matches!(placed.owner, Owner::Table(_)),
                columns: placed.columns,
                nested: placed.nested,
                rowid: placed.rowid,
                using: item.using.clone(),
                join,
            });
        }
        let mut at = 1;
        while at < out.items.len() {
            self.using_conditions(&mut out, at, list[at].on.is_some())?;
            at += 1;
        }
        Ok(out)
    }

    /// Прямая ссылка рекурсивной части на саму таблицу.
    fn working_table(&self, item: &FromItem, working: Option<&Working>) -> Option<Placed> {
        let working = working?;
        if !names_cte(item, working.name.as_str())
            || self.find_cte(working.name.as_str()) != Some((working.frame, working.cte))
        {
            return None;
        }
        Some(Placed {
            source: Source::Working(working.number),
            table: working.name.clone(),
            columns: working.columns.clone(),
            nested: None,
            rowid: None,
            owner: Owner::None,
        })
    }

    fn source(&mut self, item: &'q FromItem) -> Res<Placed> {
        match &item.source {
            ast::Source::Query(select) => {
                let select = self.select(select)?;
                Ok(self.derived(select, String::new()))
            }
            ast::Source::Group(items) => self.group_items(items),
            ast::Source::Table { db, name, args, at } => {
                self.table(item, db.as_deref(), name.as_str(), args.is_some(), *at)
            }
        }
    }

    fn derived(&self, select: usize, table: String) -> Placed {
        Placed {
            source: Source::Derived(select),
            table,
            columns: self.program.selects[select].columns.clone(),
            nested: None,
            rowid: None,
            owner: Owner::None,
        }
    }

    fn table(
        &mut self,
        item: &'q FromItem,
        db: Option<&str>,
        name: &'q str,
        has_args: bool,
        at: usize,
    ) -> Res<Placed> {
        if db.is_none() {
            if let Some((frame, cte)) = self.find_cte(name) {
                return self.cte(item, frame, cte, has_args);
            }
        }
        let main = db.is_none_or(|db| db.eq_ignore_ascii_case("main"));
        let temp_master =
            schema::is_master(name) && db.is_none_or(|db| db.eq_ignore_ascii_case("temp"));
        if main {
            if let Some(placed) = self.function_table(name) {
                return Ok(placed);
            }
        }
        let table = if main || temp_master {
            schema::table(name)
        } else {
            None
        };
        let table = match table {
            Some(table) => table,
            None if main && schema::is_foreign_pragma(name) => {
                return unsupported(&format!("таблица {name} (настройки SQLite)"), at);
            }
            None => {
                let prefix = db.map_or(String::new(), |db| format!("{db}."));
                return prepare(format!("no such table: {prefix}{name}"), NO_OFFSET);
            }
        };
        if has_args {
            return prepare(format!("'{name}' is not a function"), NO_OFFSET);
        }
        if let Some(index) = &item.index {
            if !schema::has_index(table.name.as_str(), index.as_str()) {
                return prepare(format!("no such index: {index}"), NO_OFFSET);
            }
        }
        let number = match crate::tables::number(name) {
            Some(number) => number,
            None => {
                let words = table.name.starts_with("fts_");
                let why = if words {
                    "ищите через search_function, search_class, search_text или search_terms"
                } else {
                    "её данных нет в моделях порта"
                };
                return unsupported(&format!("таблица {} ({why})", table.name), at);
            }
        };
        let mut columns = Vec::new();
        for column in &table.columns {
            columns.push(plain(column.name.as_str(), table.affinity(columns.len())));
        }
        let rowid = if table.without_rowid {
            None
        } else {
            Some(table.key.unwrap_or(ROWID))
        };
        let used = self.add_table(number, columns.len());
        Ok(Placed {
            source: Source::Table(used),
            table: table.name,
            columns: Rc::new(columns),
            nested: None,
            rowid,
            owner: Owner::Table(used),
        })
    }

    fn function_table(&self, name: &str) -> Option<Placed> {
        let tree = name.eq_ignore_ascii_case("json_tree");
        let (source, columns) = if tree || name.eq_ignore_ascii_case("json_each") {
            (Source::Json { tree }, json_columns())
        } else {
            let pragma = Pragma::by_name(name)?;
            (Source::Pragma(pragma), pragma_columns(pragma))
        };
        Some(Placed {
            source,
            table: name.to_ascii_lowercase(),
            columns: Rc::new(columns),
            nested: None,
            rowid: Some(ROWID),
            owner: Owner::None,
        })
    }

    /// Аргументы табличной функции: видят имена всего SELECT.
    pub fn table_args(&mut self, item: &'q FromItem) -> Res<Vec<Node<'a>>> {
        let (name, args): (&str, &'q [Expr]) = match &item.source {
            ast::Source::Table {
                name,
                args: Some(args),
                ..
            } => (name.as_str(), args),
            _ => return Ok(Vec::new()),
        };
        if args.len() > 2 {
            let message = format!("too many arguments on {name}() - max 2");
            return prepare(message, NO_OFFSET);
        }
        let mut out = Vec::new();
        for arg in args {
            out.push(self.node(arg)?);
        }
        Ok(out)
    }

    /// Ссылка на таблицу из `WITH`.
    fn cte(&mut self, item: &FromItem, frame: usize, cte: usize, has_args: bool) -> Res<Placed> {
        let ctes = self.frames[frame].ctes;
        let def: &'q Cte = &ctes[cte];
        if let Some(error) = self.frames[frame].states[cte].error {
            return prepare(format!("{error}: {}", def.name), NO_OFFSET);
        }
        if has_args {
            return prepare(format!("'{}' is not a function", def.name), NO_OFFSET);
        }
        if let Some(index) = &item.index {
            return prepare(format!("no such index: \"{index}\""), NO_OFFSET);
        }
        if let Some(select) = self.frames[frame].states[cte].shared {
            return Ok(self.derived(select, def.name.clone()));
        }
        let saved = self.frame;
        self.frame = Some(frame);
        let select = self.cte_select(def, frame, cte);
        self.frame = saved;
        self.frames[frame].states[cte].error = None;
        let select = select?;
        self.program.selects[select].stored = def.materialized;
        self.program.selects[select].named = true;
        if self.program.selects[select].outer.is_empty() {
            self.frames[frame].states[cte].shared = Some(select);
        }
        Ok(self.derived(select, def.name.clone()))
    }

    fn cte_select(&mut self, def: &'q Cte, frame: usize, cte: usize) -> Res<usize> {
        self.frames[frame].states[cte].error = Some("circular reference");
        let first = match recursive_start(def)? {
            Some(first) => first,
            None => {
                let select = self.select(&def.select)?;
                let columns = named_columns(def, &self.program.selects[select].columns)?;
                self.program.selects[select].columns = columns;
                return Ok(select);
            }
        };
        self.depth += 1;
        let saved = self.frame;
        if !def.select.with.is_empty() {
            self.push_frame(&def.select.with);
        }
        let select = self.recursive(def, frame, cte, first);
        self.frame = saved;
        self.depth -= 1;
        select
    }

    /// Рекурсивный `WITH`: части, начиная с `first`, ссылаются на саму таблицу.
    fn recursive(&mut self, def: &'q Cte, frame: usize, cte: usize, first: usize) -> Res<usize> {
        let base = self.program.slots;
        let (parts, ops) = parts_of(&def.select);
        let whole = self.whole(&def.select)?;
        let start = self.build(&parts[..first], &[], None)?;
        same_width(&start, &ops[..first - 1])?;
        let columns = named_columns(def, &self.columns_of(&start))?;
        self.frames[frame].states[cte].error = Some("multiple recursive references");
        let number = self.program.workings;
        self.program.workings += 1;
        let name = def.name.clone();
        let mut working = Working {
            frame,
            cte,
            name,
            columns,
            number,
        };
        // Типы столбцов зависят и от рекурсивных частей: при расхождении те
        // разбираются ещё раз.
        let mut attempt = 0;
        let built = loop {
            let mut built = start.clone();
            built.append(&mut self.build(&parts[first..], &[], Some(&working))?);
            same_width(&built, &ops)?;
            let columns = named_columns(def, &self.columns_of(&built))?;
            let known = &working.columns;
            let same = columns
                .iter()
                .zip(known.iter())
                .all(|(a, b)| a.affinity == b.affinity);
            attempt += 1;
            if same || attempt == 3 {
                break built;
            }
            working.columns = columns;
        };
        let select = self.join_parts(built, ops, whole, base)?;
        let plan = &mut self.program.selects[select];
        plan.columns = working.columns;
        plan.recursive = Some((first, number));
        check_recursive(plan, first)?;
        Ok(select)
    }

    /// Скобки без псевдонима: соединение, имена которого видны снаружи.
    fn group_items(&mut self, list: &'q [FromItem]) -> Res<Placed> {
        let base = self.program.slots;
        let from = self.from_items(list)?;
        let win_slot = self.new_slot(Owner::None);
        self.scopes.push(Scope {
            items: from.items,
            agg_slot: win_slot,
            win_slot,
            ..Scope::default()
        });
        let built = self.group_core(list, base, from.plans, from.conds);
        self.scopes.pop();
        let (plan, nested) = built?;
        let select = self.finish_select(plan, base);
        let mut placed = self.derived(select, String::new());
        placed.nested = Some(Rc::new(nested));
        Ok(placed)
    }

    fn group_core(
        &mut self,
        list: &'q [FromItem],
        base: usize,
        mut plans: Vec<ItemPlan<'a>>,
        mut conds: Vec<Cond<'a>>,
    ) -> Res<(SelectPlan<'a>, Vec<Nested>)> {
        let level = self.scopes.len() - 1;
        let mut nested = Vec::new();
        let mut columns: Vec<Col> = Vec::new();
        let mut names = Names::default();
        let mut outputs: Vec<Node<'a>> = Vec::new();
        let items = self.scopes[level].items.clone();
        let mut at = 0;
        while at < items.len() {
            let next: &[String] = items.get(at + 1).map_or(&[], |item| item.using.as_slice());
            for name in next {
                let node = self.lookup(None, None, name.as_str(), false, NO_OFFSET)?;
                push_column(&mut columns, &mut names, name, &node, false);
                outputs.push(node);
                let name = name.clone();
                nested.push(Nested {
                    name,
                    using: true,
                    ..Nested::default()
                });
            }
            let item = &items[at];
            let mut col = 0;
            for column in item.columns.iter() {
                let entry = match &item.nested {
                    Some(inner) => inner[col].clone(),
                    None => Nested {
                        table: item.label().to_string(),
                        name: column.name.clone(),
                        ..Nested::default()
                    },
                };
                if !entry.rowid && !column.hidden {
                    let node = self.read(item, col);
                    let name = column.name.as_str();
                    let shared = [item.using.as_slice(), next]
                        .iter()
                        .any(|using| using.iter().any(|n| n.eq_ignore_ascii_case(name)));
                    push_column(
                        &mut columns,
                        &mut names,
                        name,
                        &node,
                        shared || column.no_expand,
                    );
                    outputs.push(node);
                    nested.push(entry);
                }
                col += 1;
            }
            if let (Some(rowid), None) = (item.rowid, &item.nested) {
                let node = self.read(item, rowid);
                push_column(&mut columns, &mut names, "rowid", &node, true);
                outputs.push(node);
                let table = item.label().to_string();
                nested.push(Nested {
                    table,
                    name: "rowid".to_string(),
                    rowid: true,
                    using: false,
                });
            }
            at += 1;
        }
        self.on_conditions(list, level, &mut conds)?;
        let mut at = 0;
        for item in list {
            plans[at].args = self.table_args(item)?;
            at += 1;
        }
        let core = CorePlan {
            slots: (base, self.program.slots),
            items: plans,
            conds,
            early: Vec::new(),
            levels: Vec::new(),
            group: None,
            window_slot: self.scopes[level].win_slot,
            windows: Vec::new(),
            distinct: false,
            plain: Vec::new(),
            outputs,
            order: Vec::new(),
        };
        let collations = vec![Collation::Binary; columns.len()];
        let plan = SelectPlan {
            cores: vec![core],
            ops: Vec::new(),
            columns: Rc::new(columns),
            collations,
            names: Vec::new(),
            order: Vec::new(),
            limit: None,
            offset: None,
            outer: Vec::new(),
            reads: None,
            stored: false,
            named: false,
            recursive: None,
            uses: 0,
        };
        Ok((plan, nested))
    }

    /// `NATURAL` и `USING`: равенства столбцов слева и справа.
    fn using_conditions(&mut self, from: &mut From<'a>, at: usize, has_on: bool) -> Res<()> {
        let natural = from.items[at].join.natural;
        if natural {
            if has_on || !from.items[at].using.is_empty() {
                let message = "a NATURAL join may not have an ON or USING clause".to_string();
                return prepare(message, NO_OFFSET);
            }
            let mut using = Vec::new();
            for column in from.items[at].columns.iter() {
                self.tick()?;
                let name = column.name.as_str();
                if !column.hidden && self.find_left(&from.items, 0, at - 1, name, true).is_some() {
                    using.push(column.name.clone());
                }
            }
            from.items[at].using = using;
        }
        let any_right = from.items.iter().any(|item| item.join.right);
        for name in from.items[at].using.clone() {
            self.tick()?;
            let name = name.as_str();
            let right = crate::names::column_index(&from.items[at].columns, name);
            let left = self.find_left(&from.items, 0, at - 1, name, natural);
            let (right, left) = match (right, left) {
                (Some(right), Some(left)) => (right, left),
                _ => {
                    let message = format!(
                        "cannot join using column {name} - column not present in both tables"
                    );
                    return prepare(message, NO_OFFSET);
                }
            };
            let mut node = self.read(&from.items[left.0].clone(), left.1);
            if any_right {
                node = self.all_left(&from.items, left, at, name, natural, node)?;
            }
            let other = self.read(&from.items[at].clone(), right);
            from.conds.push(Cond {
                node: compare_node(CmpOp::Eq, node, other),
                on: Some(at),
            });
        }
        Ok(())
    }

    /// При RIGHT и FULL JOIN общий столбец слева — первый не NULL из всех таблиц.
    fn all_left(
        &mut self,
        items: &[Item],
        first: (usize, usize),
        at: usize,
        name: &str,
        natural: bool,
        node: Node<'a>,
    ) -> Res<Node<'a>> {
        let mut args = vec![node];
        let mut from = first.0 + 1;
        while let Some((item, col)) = self.find_left(items, from, at - 1, name, natural) {
            if !items[item]
                .using
                .iter()
                .any(|n| n.eq_ignore_ascii_case(name))
            {
                return prepare(
                    format!("ambiguous reference to {name} in USING()"),
                    NO_OFFSET,
                );
            }
            args.push(self.read(&items[item].clone(), col));
            from = item + 1;
        }
        if args.len() == 1 {
            return Ok(args.remove(0));
        }
        let collation = Collation::Binary;
        Ok(Node::Call {
            func: Func::Coalesce,
            args,
            collation,
            deferred: true,
        })
    }
}

fn push_column(
    columns: &mut Vec<Col>,
    names: &mut Names,
    name: &str,
    node: &Node,
    no_expand: bool,
) {
    let name = names.add(name.to_string());
    let collation = Some(node.sort_collation());
    columns.push(Col {
        name,
        affinity: node.affinity(),
        collation,
        hidden: false,
        no_expand,
    });
}

/// Имена столбцов из `WITH имя(a, b)`.
fn named_columns(def: &Cte, found: &[Col]) -> Res<Rc<Vec<Col>>> {
    if def.columns.is_empty() {
        return Ok(Rc::new(found.to_vec()));
    }
    if found.len() != def.columns.len() {
        let (values, wanted) = (found.len(), def.columns.len());
        let message = format!(
            "table {} has {values} values for {wanted} columns",
            def.name
        );
        return prepare(message, NO_OFFSET);
    }
    let mut columns: Vec<Col> = Vec::new();
    let mut names = Names::default();
    for (old, name) in found.iter().zip(&def.columns) {
        columns.push(Col {
            name: names.add(name.clone()),
            ..old.clone()
        });
    }
    Ok(Rc::new(columns))
}

/// С какой части начинаются ссылки таблицы на саму себя.
fn recursive_start(def: &Cte) -> Res<Option<usize>> {
    let select = &def.select;
    let last = match select.rest.last() {
        Some((op, _)) => *op,
        None => return Ok(None),
    };
    if last != Compound::Union && last != Compound::UnionAll {
        return Ok(None);
    }
    let (parts, ops) = parts_of(select);
    let mut first = parts.len();
    while first > 1 && ops[first - 2] == last {
        let from: &[FromItem] = match parts[first - 1] {
            Part::Core(core) => &core.from,
            Part::Row(_) => &[],
        };
        let count = from
            .iter()
            .filter(|item| names_cte(item, def.name.as_str()))
            .count();
        if count > 1 {
            let message = format!("multiple references to recursive table: {}", def.name);
            return prepare(message, NO_OFFSET);
        }
        if count == 0 {
            break;
        }
        first -= 1;
    }
    Ok(if first == parts.len() {
        None
    } else {
        Some(first)
    })
}

fn check_recursive(plan: &SelectPlan, first: usize) -> Res<()> {
    for core in &plan.cores {
        if !core.windows.is_empty() {
            let message = "cannot use window functions in recursive queries".to_string();
            return prepare(message, NO_OFFSET);
        }
    }
    for core in &plan.cores[first..] {
        if core.group.is_some() {
            return prepare(
                "recursive aggregate queries not supported".to_string(),
                NO_OFFSET,
            );
        }
    }
    Ok(())
}
