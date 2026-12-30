//! Из дерева разбора — план: имена заменены номерами, проверки SQLite пройдены.
//! Порядок шагов тот же, что у SQLite: от него зависит, какая ошибка первая.

use crate::ast::{Compound, Core, Expr, FromItem, Node as Ast, Order, ResultColumn, Select};
use crate::build_expr::wrong_columns;
use crate::error::{NO_OFFSET, Res, SqlError, check_time, prepare, unsupported};
use crate::from::{Frame, From, Working};
use crate::names::{Alias, Item, Names, Scope, column_index};
use crate::plan::{
    Col, Cond, CorePlan, GroupPlan, Key, Node, Program, SelectPlan, TableUse, core_slots,
    has_random, same_node,
};
use crate::value::{Affinity, Collation, Value};
use std::rc::Rc;
use std::time::Instant;

/// Столько SELECT может быть в запросе с учётом повторов `WITH`.
const MAX_SELECTS: usize = 20_000;
/// Глубже вложенные SELECT требуют слишком большого стека.
const MAX_DEPTH: usize = 200;
const MAX_COLUMNS: usize = 2000;

pub struct Builder<'q, 'a> {
    /// Значения параметров; недостающие — NULL.
    pub params: Vec<Value<'a>>,
    pub program: Program<'a>,
    /// Таблица или SELECT, который стоит за номером: нужные столбцы.
    pub owners: Vec<Owner>,
    pub scopes: Vec<Scope<'q, 'a>>,
    pub frames: Vec<Frame<'q>>,
    pub frame: Option<usize>,
    /// Рекурсивная таблица, на которую может ссылаться ближайший FROM.
    pub working: Option<Working>,
    pub depth: usize,
    /// Ошибка возникла внутри вложенного SELECT.
    pub inner_error: bool,
    /// Следующий SELECT стоит в EXISTS: его столбцы и порядок SQLite не вычисляет, и
    /// неуместного в них агрегата не замечает.
    pub exists: bool,
    /// Уровень такого SELECT, пока разбираются его столбцы и порядок.
    pub unread: Option<usize>,
    /// Разобранные выражения: по ним проверяется срок.
    steps: usize,
    deadline: Option<Instant>,
}

/// Чьи столбцы читают через номер.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    None,
    /// Номер в `Program::tables`.
    Table(usize),
}

/// Столбец результата.
#[derive(Clone)]
struct Output<'a> {
    /// Имя из `AS` или из раскрытой `*`: другие части SELECT его видят.
    given: Option<String>,
    /// Имя столбца таблицы, если это просто столбец.
    column: Option<String>,
    /// Имя, под которым столбец виден снаружи подзапроса.
    inner: String,
    span: String,
    nodes: Vec<Node<'a>>,
}

/// Столбец до разбора: выражение или уже найденный столбец из `*`.
enum Wanted<'q, 'a> {
    Expr(&'q Expr, Option<&'q str>, &'q str),
    Column(Node<'a>, String),
}

/// Части простого SELECT; у строки `VALUES` есть только столбцы.
#[derive(Clone, Copy)]
struct Spec<'q> {
    core: Option<&'q Core>,
    row: &'q [Expr],
    /// Строки сразу уходят в ответ: их никто не сравнивает и не сортирует.
    last: bool,
}

/// Один SELECT после разбора имён.
#[derive(Clone)]
pub struct Built<'q, 'a> {
    pub plan: CorePlan<'a>,
    outputs: Vec<Output<'a>>,
    scope: Scope<'q, 'a>,
    /// Это строка `VALUES`.
    values: bool,
}

fn ordinal(n: usize) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

/// `sqlite3ExprSkipCollateAndLikely` до разбора имён: `likely` она тогда ещё не узнаёт.
fn skip_collate(mut expr: &Expr) -> &Expr {
    while let Ast::Collate(inner, _) = &expr.node {
        expr = inner;
    }
    expr
}

/// То же после разбора имён.
fn skip_likely(mut expr: &Expr) -> &Expr {
    loop {
        match &expr.node {
            Ast::Collate(inner, _) => expr = inner,
            Ast::Call(call) if is_likely(call.name.as_str()) && !call.args.is_empty() => {
                expr = &call.args[0];
            }
            _ => return expr,
        }
    }
}

fn is_likely(name: &str) -> bool {
    ["likely", "unlikely", "likelihood"]
        .iter()
        .any(|n| n.eq_ignore_ascii_case(name))
}

/// Целое число вместо выражения: `ORDER BY 2`. Отрицательным само число бывает только
/// в записи `0xff…`, а её SQLite номером столбца не считает.
fn integer(expr: &Expr) -> Option<i64> {
    match &expr.node {
        Ast::Int(n) if (0..=i64::from(i32::MAX)).contains(n) => Some(*n),
        Ast::Unary(crate::ast::UnaryOp::Plus, x) => integer(x),
        Ast::Unary(crate::ast::UnaryOp::Minus, x) => integer(x).map(|n| -n),
        _ => None,
    }
}

/// Место для ошибки о выражении: самая левая лексема с известным местом.
pub fn error_at(mut expr: &Expr) -> usize {
    loop {
        match &expr.node {
            Ast::Unary(_, x) | Ast::Collate(x, _) | Ast::Cast(x, _) => expr = x,
            Ast::Binary(_, x, _) | Ast::Is { left: x, .. } => expr = x,
            Ast::IsNull { value, .. } | Ast::Between { value, .. } | Ast::In { value, .. } => {
                expr = value;
            }
            Ast::Case {
                base: Some(base), ..
            } => expr = base,
            Ast::Case { .. } | Ast::Row(_) | Ast::Query(_) | Ast::Exists(_) | Ast::Bool(_) => {
                return NO_OFFSET;
            }
            _ => return if expr.at == 0 { NO_OFFSET } else { expr.at },
        }
    }
}

/// Под EXISTS важно лишь, есть ли строки: столбцы, порядок и DISTINCT SQLite отбрасывает.
fn only_rows(core: &mut CorePlan) {
    core.outputs.fill(Node::Const(Value::Null));
    core.order.clear();
    core.distinct = false;
}

pub fn compound_name(op: Compound) -> &'static str {
    match op {
        Compound::Union => "UNION",
        Compound::UnionAll => "UNION ALL",
        Compound::Except => "EXCEPT",
        Compound::Intersect => "INTERSECT",
    }
}

impl<'q, 'a> Builder<'q, 'a> {
    pub fn new(params: Vec<Value<'a>>, deadline: Option<Instant>) -> Builder<'q, 'a> {
        Builder {
            params,
            program: Program::default(),
            owners: Vec::new(),
            scopes: Vec::new(),
            frames: Vec::new(),
            frame: None,
            working: None,
            depth: 0,
            inner_error: false,
            exists: false,
            unread: None,
            steps: 0,
            deadline,
        }
    }

    /// Проверка срока; вызывается на каждое выражение и столбец.
    pub fn tick(&mut self) -> Res<()> {
        self.steps += 1;
        if self.steps % 256 == 0 {
            return check_time(self.deadline);
        }
        Ok(())
    }

    pub fn new_slot(&mut self, owner: Owner) -> usize {
        self.owners.push(owner);
        self.program.slots += 1;
        self.program.slots - 1
    }

    pub fn use_column(&mut self, slot: usize, col: usize) {
        if let Some(Owner::Table(table)) = self.owners.get(slot) {
            if let Some(used) = self.program.tables[*table].used.get_mut(col) {
                *used = true;
            }
        }
    }

    /// Сколько бы раз запрос ни назвал таблицу, данные у неё одни.
    pub fn add_table(&mut self, table: usize, columns: usize) -> usize {
        if let Some(at) = self.program.tables.iter().position(|t| t.table == table) {
            return at;
        }
        self.program.tables.push(TableUse {
            table,
            used: vec![false; columns],
        });
        self.program.tables.len() - 1
    }

    /// Разобрать SELECT; ответ — его номер в плане.
    pub fn select(&mut self, select: &'q Select) -> Res<usize> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return unsupported("больше 200 вложенных SELECT", NO_OFFSET);
        }
        let saved = self.frame;
        if !select.with.is_empty() {
            self.push_frame(&select.with);
        }
        let built = self.select_body(select);
        self.inner_error |= built.is_err();
        self.frame = saved;
        self.depth -= 1;
        built
    }

    fn select_body(&mut self, select: &'q Select) -> Res<usize> {
        let (parts, ops) = parts_of(select);
        let base = self.program.slots;
        let whole = self.whole(select)?;
        let single = parts.len() == 1;
        let built = self.build(&parts, if single { whole.order } else { &[] }, None)?;
        self.join_parts(built, ops, whole, base)
    }

    /// `ORDER BY`, `LIMIT` и `OFFSET` всего запроса.
    pub fn whole(&mut self, select: &'q Select) -> Res<Whole<'q, 'a>> {
        if self.program.selects.len() >= MAX_SELECTS {
            return unsupported("слишком много подзапросов", NO_OFFSET);
        }
        let limit = self.limit(select.limit.as_ref())?;
        let offset = self.limit(select.offset.as_ref())?;
        Ok(Whole {
            order: &select.order,
            limit,
            offset,
            unread: self.exists,
        })
    }

    /// Разобрать части запроса. SQLite идёт с конца, поэтому и ошибки ищет с конца.
    pub fn build(
        &mut self,
        parts: &[Part<'q>],
        order: &'q [Order],
        working: Option<&Working>,
    ) -> Res<Vec<Built<'q, 'a>>> {
        let mut built = Vec::new();
        let last = self.depth == 1 && parts.len() == 1 && order.is_empty();
        let exists = std::mem::take(&mut self.exists);
        for part in parts.iter().rev() {
            self.exists = exists;
            self.working = working.cloned();
            built.push(match part {
                Part::Row(row) => self.core(
                    Spec {
                        core: None,
                        row,
                        last,
                    },
                    &[],
                )?,
                Part::Core(core) => {
                    let last = last && !core.distinct;
                    self.core(
                        Spec {
                            core: Some(core),
                            row: &[],
                            last,
                        },
                        order,
                    )?
                }
            });
        }
        built.reverse();
        Ok(built)
    }

    /// Соединить разобранные части в один план.
    pub fn join_parts(
        &mut self,
        built: Vec<Built<'q, 'a>>,
        mut ops: Vec<Compound>,
        whole: Whole<'q, 'a>,
        base: usize,
    ) -> Res<usize> {
        same_width(&built, &ops)?;
        let columns = Rc::new(self.columns_of(&built));
        let collations = compound_collations(&built);
        let mut order = Vec::new();
        if built.len() > 1 {
            order = self.compound_order(&built, &collations, whole.order)?;
        }
        let names = result_names(&built[0].outputs);
        let several = built.len() > 1;
        let mut cores = Vec::new();
        for mut part in built {
            if whole.unread && !(part.values && several) {
                only_rows(&mut part.plan);
            }
            cores.push(part.plan);
        }
        if whole.unread {
            order.clear();
            ops.fill(Compound::UnionAll);
        }
        let plan = SelectPlan {
            cores,
            ops,
            columns,
            collations,
            names,
            order,
            limit: whole.limit,
            offset: whole.offset,
            outer: Vec::new(),
            reads: None,
            stored: false,
            named: false,
            recursive: None,
            uses: 0,
        };
        Ok(self.finish_select(plan, base))
    }

    /// Записать готовый SELECT; `base` — первый его собственный номер.
    pub fn finish_select(&mut self, mut plan: SelectPlan<'a>, base: usize) -> usize {
        let mut slots = Vec::new();
        for core in &plan.cores {
            core_slots(core, &self.program.selects, &mut slots);
        }
        for node in [&plan.limit, &plan.offset].into_iter().flatten() {
            node.slots(&self.program.selects, &mut slots);
        }
        for slot in slots {
            if slot < base {
                plan.outer.push(slot);
            }
        }
        self.program.selects.push(plan);
        self.program.selects.len() - 1
    }

    /// `LIMIT` и `OFFSET` не видят никаких имён.
    fn limit(&mut self, limit: Option<&'q Expr>) -> Res<Option<Node<'a>>> {
        let limit = match limit {
            Some(limit) => limit,
            None => return Ok(None),
        };
        let scopes = std::mem::take(&mut self.scopes);
        let exists = std::mem::take(&mut self.exists);
        let node = self.node(limit);
        self.exists = exists;
        self.scopes = scopes;
        Ok(Some(node?))
    }

    fn core(&mut self, spec: Spec<'q>, order: &'q [Order]) -> Res<Built<'q, 'a>> {
        let start = self.program.slots;
        let exists = std::mem::take(&mut self.exists);
        let from = match spec.core {
            Some(core) => self.from_items(&core.from)?,
            None => From::default(),
        };
        let agg_slot = self.new_slot(Owner::None);
        let win_slot = self.new_slot(Owner::None);
        self.scopes.push(Scope {
            items: from.items,
            allow_agg: true,
            allow_win: true,
            agg_slot,
            win_slot,
            win_defs: spec.core.map_or(&[], |core| core.windows.as_slice()),
            ..Scope::default()
        });
        let level = self.scopes.len();
        let parts = self.core_parts(spec, exists, from.conds, order);
        self.scopes.truncate(level);
        let scope = self.scopes.pop().unwrap_or_default();
        let (outputs, parts) = parts?;
        let mut items = from.plans;
        let mut args = parts.args.into_iter();
        for item in &mut items {
            item.args = args.next().unwrap_or_default();
        }
        let grouped = parts.grouped;
        let mut nodes: Vec<Node<'a>> = outputs.iter().map(|o| o.nodes[0].clone()).collect();
        for (at, key) in &parts.shown {
            nodes[*at] = Node::Column {
                slot: agg_slot,
                col: scope.aggs.len() + key,
                affinity: nodes[*at].affinity(),
                collation: nodes[*at].collation(),
            };
        }
        let plan = CorePlan {
            slots: (start, self.program.slots),
            items,
            conds: parts.conds,
            early: Vec::new(),
            levels: Vec::new(),
            group: grouped.then(|| GroupPlan {
                slot: agg_slot,
                keys: parts.keys,
                aggs: scope.aggs.clone(),
                having: parts.having,
                shows_keys: !parts.shown.is_empty(),
            }),
            window_slot: win_slot,
            windows: scope.wins.clone(),
            distinct: spec.core.is_some_and(|core| core.distinct),
            plain: Vec::new(),
            outputs: nodes,
            order: parts.order,
        };
        Ok(Built {
            plan,
            outputs,
            scope,
            values: spec.core.is_none(),
        })
    }

    fn core_parts(
        &mut self,
        spec: Spec<'q>,
        exists: bool,
        mut conds: Vec<Cond<'a>>,
        order: &'q [Order],
    ) -> Res<(Vec<Output<'a>>, Parts<'a>)> {
        let level = self.scopes.len() - 1;
        let wanted = self.wanted(spec, level)?;
        if wanted.len() > MAX_COLUMNS {
            return prepare("too many columns in result set".to_string(), NO_OFFSET);
        }
        let mut outputs = Vec::new();
        let unread = self.unread;
        if exists {
            self.unread = Some(level);
        }
        for column in wanted {
            self.tick()?;
            let output = self.output(column, spec.last)?;
            outputs.push(output);
        }
        self.unread = unread;
        let group: &'q [Expr] = spec.core.map_or(&[], |core| core.group.as_slice());
        let grouped = !group.is_empty() || !self.scopes[level].aggs.is_empty();
        self.scopes[level].aliases = aliases(&outputs);
        self.scopes[level].use_aliases = true;
        self.scopes[level].allow_win = false;
        self.scopes[level].allow_agg = grouped;
        let mut parts = Parts {
            grouped,
            ..Parts::default()
        };
        if let Some(core) = spec.core {
            if let Some(having) = &core.having {
                if !grouped {
                    let message = "HAVING clause on a non-aggregate query".to_string();
                    return prepare(message, NO_OFFSET);
                }
                parts.having = Some(self.node(having)?);
            }
            self.scopes[level].filtering = true;
            self.conditions(core, level, &mut conds)?;
            for item in &core.from {
                parts.args.push(self.table_args(item)?);
            }
            self.scopes[level].filtering = false;
        }
        self.scopes[level].allow_agg = true;
        self.scopes[level].allow_win = true;
        if exists {
            self.unread = Some(level);
        }
        parts.order = self.simple_order(order, &outputs)?;
        self.unread = unread;
        if spec.core.is_none_or(|core| core.from.is_empty()) && !grouped {
            // Одну строку без FROM SQLite не сортирует и ошибок в порядке не видит.
            parts.order.clear();
        } else if !grouped {
            self.reject_aggregates(level)?;
        }
        self.scopes[level].allow_win = false;
        parts.keys = self.group_keys(group, &outputs, &mut parts.shown)?;
        parts.conds = conds;
        let scope = &self.scopes[level];
        if let (false, Some((name, at))) = (scope.wins.is_empty(), &scope.deep) {
            // При оконных функциях SQLite считает итоги отдельным SELECT, и вложенные
            // запросы их уже не видят.
            return prepare(format!("misuse of aggregate: {name}()"), *at);
        }
        for output in &outputs {
            output_node(output)?;
        }
        Ok((outputs, parts))
    }

    /// Условия WHERE и ON. Агрегатам в них места нет.
    fn conditions(&mut self, core: &'q Core, level: usize, conds: &mut Vec<Cond<'a>>) -> Res<()> {
        if let Some(filter) = &core.filter {
            let node = self.node(filter)?;
            self.add_condition(node, None, level, conds)?;
        }
        self.on_conditions(&core.from, level, conds)
    }

    pub fn on_conditions(
        &mut self,
        list: &'q [FromItem],
        level: usize,
        conds: &mut Vec<Cond<'a>>,
    ) -> Res<()> {
        let mut at = 0;
        for item in list {
            if let Some(on) = &item.on {
                self.inner_error = false;
                let node = match self.node(on) {
                    // Внутри ON место ошибки SQLite теряет, но не во вложенных SELECT.
                    Err(SqlError::Prepare { message, .. }) if !self.inner_error => {
                        return prepare(message, NO_OFFSET);
                    }
                    node => node?,
                };
                self.check_on(&node, at, level)?;
                self.add_condition(node, Some(at), level, conds)?;
            }
            at += 1;
        }
        Ok(())
    }

    fn add_condition(
        &self,
        node: Node<'a>,
        on: Option<usize>,
        level: usize,
        conds: &mut Vec<Cond<'a>>,
    ) -> Res<()> {
        let mut slots = Vec::new();
        node.slots(&self.program.selects, &mut slots);
        if slots.contains(&self.scopes[level].agg_slot) {
            return match self.misused_aggregate(level) {
                Err(SqlError::Prepare { message, .. }) if on.is_some() => {
                    prepare(message, NO_OFFSET)
                }
                error => error,
            };
        }
        split_and(node, on, conds);
        Ok(())
    }

    /// Условие внешнего соединения не может смотреть на таблицы справа.
    fn check_on(&self, node: &Node<'a>, at: usize, level: usize) -> Res<()> {
        let items = &self.scopes[level].items;
        let any_right = items.iter().any(|item| item.join.right);
        let join = items[at].join;
        if !join.left && !join.right && !any_right {
            return Ok(());
        }
        let mut slots = Vec::new();
        node.slots(&self.program.selects, &mut slots);
        for item in &items[at + 1..] {
            if slots.contains(&item.slot) {
                return prepare(
                    "ON clause references tables to its right".to_string(),
                    NO_OFFSET,
                );
            }
        }
        Ok(())
    }

    fn misused_aggregate<T>(&self, level: usize) -> Res<T> {
        match self.scopes[level].agg_names.last() {
            Some((name, at)) => prepare(format!("misuse of aggregate: {name}()"), *at),
            None => prepare("misuse of aggregate".to_string(), NO_OFFSET),
        }
    }

    /// Агрегат в ORDER BY запроса без агрегатов.
    fn reject_aggregates(&self, level: usize) -> Res<()> {
        if self.scopes[level].aggs.is_empty() {
            Ok(())
        } else {
            self.misused_aggregate(level)
        }
    }

    /// Столбцы результата с раскрытыми `*`.
    fn wanted(&mut self, spec: Spec<'q>, level: usize) -> Res<Vec<Wanted<'q, 'a>>> {
        let mut out = Vec::new();
        for expr in spec.row {
            out.push(Wanted::Expr(expr, None, ""));
        }
        let core = match spec.core {
            Some(core) => core,
            None => return Ok(out),
        };
        for column in &core.columns {
            let table = match column {
                ResultColumn::Expr { expr, alias, span } => {
                    out.push(Wanted::Expr(expr, alias.as_deref(), span.as_str()));
                    continue;
                }
                ResultColumn::Star { .. } => None,
                ResultColumn::TableStar { table, .. } => Some(table.as_str()),
            };
            let (ResultColumn::Star { at: place } | ResultColumn::TableStar { at: place, .. }) =
                column
            else {
                continue;
            };
            let items = self.scopes[level].items.clone();
            same_labels(&items, table, *place, self.deadline)?;
            let mut seen = false;
            let mut at = 0;
            while at < items.len() {
                self.tick()?;
                seen |= self.star(&items, at, table, &mut out)?;
                at += 1;
            }
            // Звёздочек бывает много, и каждая раскрывается в тысячи столбцов.
            if out.len() > MAX_COLUMNS * 50 {
                return prepare("too many columns in result set".to_string(), NO_OFFSET);
            }
            if !seen {
                let message = match table {
                    Some(table) => format!("no such table: {table}"),
                    None => "no tables specified".to_string(),
                };
                return prepare(message, NO_OFFSET);
            }
        }
        Ok(out)
    }

    /// Столбцы элемента `at` для `*` или `table.*`.
    fn star(
        &mut self,
        items: &[Item],
        at: usize,
        table: Option<&str>,
        out: &mut Vec<Wanted<'q, 'a>>,
    ) -> Res<bool> {
        let item = &items[at];
        if item.nested.is_none() && table.is_some_and(|t| !t.eq_ignore_ascii_case(item.label())) {
            return Ok(false);
        }
        let any_right = items.iter().any(|other| other.join.right);
        let mut seen = false;
        let mut col = 0;
        while col < item.columns.len() {
            let column = &item.columns[col];
            let mut skip = column.hidden || (column.no_expand && table.is_none());
            if let Some(nested) = &item.nested {
                skip |= nested[col].rowid;
                skip |= table.is_some_and(|t| !t.eq_ignore_ascii_case(nested[col].table.as_str()));
            }
            if skip {
                col += 1;
                continue;
            }
            seen = true;
            self.tick()?;
            let name = column.name.as_str();
            let shared = at > 0 && table.is_none() && in_list(&item.using, name);
            if !shared {
                // Общий столбец RIGHT и FULL JOIN ищется по имени: он может прийти
                // из любой стороны.
                let later = items[at + 1..]
                    .iter()
                    .any(|other| in_list(&other.using, name));
                let node = if any_right && table.is_none() && later {
                    self.lookup(None, None, name, false, NO_OFFSET)?
                } else {
                    self.read(item, col)
                };
                out.push(Wanted::Column(node, name.to_string()));
            }
            col += 1;
        }
        Ok(seen)
    }

    /// Столбец результата. В ответе (`last`) правило сравнения ни на что не влияет, и
    /// неизвестное имя после `COLLATE` SQLite не замечает.
    fn output(&mut self, wanted: Wanted<'q, 'a>, last: bool) -> Res<Output<'a>> {
        let (expr, alias, span) = match wanted {
            Wanted::Column(node, name) => {
                return Ok(Output {
                    given: Some(name),
                    column: None,
                    inner: String::new(),
                    span: String::new(),
                    nodes: vec![node],
                });
            }
            Wanted::Expr(expr, alias, span) => (expr, alias, span),
        };
        let nodes = match &expr.node {
            Ast::Collate(value, name)
                if last && alias.is_none() && Collation::by_name(name.as_str()).is_none() =>
            {
                self.vector(value)?
            }
            _ => self.vector(expr)?,
        };
        let mut column = None;
        if matches!(expr.node, Ast::Name { .. } | Ast::Dotted { .. }) {
            if let [Node::Column { slot, col, .. }] = nodes.as_slice() {
                column = self.column_name(*slot, *col);
            }
        }
        let inner = match &skip_likely(expr).node {
            Ast::Name { name, .. } | Ast::Dotted { name, .. } => name.clone(),
            _ => span.to_string(),
        };
        Ok(Output {
            given: alias.map(|a| a.to_string()),
            column,
            inner,
            span: span.to_string(),
            nodes,
        })
    }

    /// Имя столбца по номеру строки: им назван столбец ответа без `AS`.
    fn column_name(&self, slot: usize, col: usize) -> Option<String> {
        for scope in self.scopes.iter().rev() {
            for item in &scope.items {
                if item.slot == slot {
                    return Some(match item.columns.get(col) {
                        Some(column) => column.name.clone(),
                        None => "rowid".to_string(),
                    });
                }
            }
        }
        None
    }

    fn sort_key(&self, term: &'q Order, node: Node<'a>) -> Key<'a> {
        let collation = node.sort_collation();
        let nulls_first = term.nulls_first.unwrap_or(!term.desc);
        Key {
            node,
            output: None,
            collation,
            desc: term.desc,
            nulls_first,
        }
    }

    pub fn order_keys(&mut self, terms: &'q [Order]) -> Res<Vec<Key<'a>>> {
        let mut out = Vec::new();
        for term in terms {
            let node = self.node(&term.expr)?;
            out.push(self.sort_key(term, node));
        }
        Ok(out)
    }

    /// `ORDER BY` простого SELECT: имя из `AS`, номер столбца или выражение.
    fn simple_order(&mut self, terms: &'q [Order], outputs: &[Output<'a>]) -> Res<Vec<Key<'a>>> {
        let mut out = Vec::new();
        for term in terms {
            let inner = skip_collate(&term.expr);
            let mut found = as_name(outputs, inner);
            if found.is_none() {
                found = column_number(inner, ("ORDER", out.len() + 1), outputs.len(), false)?;
            }
            let node = match found {
                Some(at) => wrap_collate(&term.expr, output_node(&outputs[at])?)?,
                None => self.node(&term.expr)?,
            };
            let mut key = self.sort_key(term, node);
            key.output = found.or_else(|| last_same(outputs, &key.node));
            out.push(key);
        }
        Ok(out)
    }

    /// Ключи группировки. `shown` — столбцы результата с `random()`, которые нужно взять
    /// из ключа, и номер ключа: посчитанное ещё раз с группой не совпадёт.
    fn group_keys(
        &mut self,
        terms: &'q [Expr],
        outputs: &[Output<'a>],
        shown: &mut Vec<(usize, usize)>,
    ) -> Res<Vec<(Node<'a>, Collation)>> {
        let mut out = Vec::new();
        for term in terms {
            let found = column_number(
                skip_collate(term),
                ("GROUP", out.len() + 1),
                outputs.len(),
                false,
            )?;
            let node = match found {
                Some(at) => wrap_collate(term, output_node(&outputs[at])?)?,
                None => self.node(term)?,
            };
            let mut slots = Vec::new();
            node.slots(&self.program.selects, &mut slots);
            let scope = &self.scopes[self.scopes.len() - 1];
            if slots.contains(&scope.agg_slot) {
                let message = "aggregate functions are not allowed in the GROUP BY clause";
                return prepare(message.to_string(), NO_OFFSET);
            }
            if has_random(&node) {
                if let Some(at) = found.or_else(|| last_same(outputs, &node)) {
                    shown.push((at, out.len()));
                }
            }
            let collation = node.sort_collation();
            out.push((node, collation));
        }
        Ok(out)
    }

    /// `ORDER BY` составного запроса: только столбцы результата.
    fn compound_order(
        &mut self,
        built: &[Built<'q, 'a>],
        collations: &[Collation],
        terms: &'q [Order],
    ) -> Res<Vec<(usize, Collation, bool, bool)>> {
        let mut found: Vec<Option<usize>> = vec![None; terms.len()];
        for part in built {
            let mut at = 0;
            while at < terms.len() {
                self.tick()?;
                if found[at].is_none() {
                    let inner = skip_collate(&terms[at].expr);
                    let mut place =
                        column_number(inner, ("ORDER", at + 1), part.outputs.len(), true)?;
                    if place.is_none() {
                        place = as_name(&part.outputs, inner);
                    }
                    if place.is_none() {
                        place = self.same_output(part, inner);
                    }
                    found[at] = place;
                }
                at += 1;
            }
        }
        let mut out = Vec::new();
        for (term, place) in terms.iter().zip(found) {
            let place = match place {
                Some(place) => place,
                None => {
                    let message = format!(
                        "{} ORDER BY term does not match any column in the result set",
                        ordinal(out.len() + 1)
                    );
                    return prepare(message, NO_OFFSET);
                }
            };
            let node = wrap_collate(&term.expr, Node::Const(Value::Null))?;
            let collation = node.collation().unwrap_or(collations[place]);
            out.push((
                place,
                collation,
                term.desc,
                term.nulls_first.unwrap_or(!term.desc),
            ));
        }
        Ok(out)
    }

    /// Номер столбца, который вычисляет то же выражение.
    fn same_output(&mut self, part: &Built<'q, 'a>, expr: &'q Expr) -> Option<usize> {
        let scopes = std::mem::take(&mut self.scopes);
        self.scopes.push(part.scope.clone());
        let node = self.node(expr);
        self.scopes = scopes;
        match node {
            Ok(node) => part
                .outputs
                .iter()
                .position(|o| same_node(&o.nodes[0], &node)),
            Err(_) => None,
        }
    }

    /// Имена и типы столбцов подзапроса.
    pub fn columns_of(&self, built: &[Built<'q, 'a>]) -> Vec<Col> {
        let mut out: Vec<Col> = Vec::new();
        let mut names = Names::default();
        let mut at = 0;
        while at < built[0].outputs.len() {
            let output = &built[0].outputs[at];
            let mut name = match &output.given {
                Some(given) => given.clone(),
                None => output.inner.clone(),
            };
            let word = name.as_str();
            if word.is_empty()
                || word.eq_ignore_ascii_case("true")
                || word.eq_ignore_ascii_case("false")
            {
                name = format!("column{}", at + 1);
            }
            let mut nodes = Vec::new();
            for part in built {
                nodes.push(&part.outputs[at].nodes[0]);
            }
            let collation = Some(nodes[0].sort_collation());
            let affinity = column_affinity(&nodes);
            out.push(Col {
                name: names.add(name),
                affinity,
                collation,
                hidden: false,
                no_expand: false,
            });
            at += 1;
        }
        out
    }
}

/// Части SELECT, которые разбираются после столбцов.
#[derive(Default)]
struct Parts<'a> {
    grouped: bool,
    conds: Vec<Cond<'a>>,
    having: Option<Node<'a>>,
    args: Vec<Vec<Node<'a>>>,
    order: Vec<Key<'a>>,
    keys: Vec<(Node<'a>, Collation)>,
    /// Столбец результата и ключ группы, из которого он берётся.
    shown: Vec<(usize, usize)>,
}

/// У таблиц с одним именем не должно быть общих столбцов, иначе `*` неоднозначна.
fn same_labels(
    items: &[Item],
    table: Option<&str>,
    place: usize,
    deadline: Option<Instant>,
) -> Res<()> {
    let mut at = 0;
    while at < items.len() {
        let (item, label) = (&items[at], items[at].label());
        let wanted = table.is_none_or(|table| table.eq_ignore_ascii_case(label));
        for other in &items[at + 1..] {
            let same = other.label().eq_ignore_ascii_case(label) && other.stored == item.stored;
            if label.is_empty() || !wanted || !same {
                continue;
            }
            check_time(deadline)?;
            for column in item.columns.iter() {
                let name = column.name.as_str();
                let shared =
                    !in_list(&other.using, name) && column_index(&other.columns, name).is_some();
                if shared && !column.hidden && !(column.no_expand && table.is_none()) {
                    let db = if item.stored { "main" } else { "*" };
                    return prepare(format!("ambiguous column name: {db}.{label}.{name}"), place);
                }
            }
        }
        at += 1;
    }
    Ok(())
}

fn in_list(list: &[String], name: &str) -> bool {
    list.iter().any(|n| n.eq_ignore_ascii_case(name))
}

fn output_node<'a>(output: &Output<'a>) -> Res<Node<'a>> {
    match output.nodes.as_slice() {
        [node] => Ok(node.clone()),
        [Node::Query { .. }, ..] => wrong_columns(output.nodes.len(), 1),
        _ => prepare("row value misused".to_string(), NO_OFFSET),
    }
}

fn aliases<'a>(outputs: &[Output<'a>]) -> Vec<Alias<'a>> {
    let mut out = Vec::new();
    for output in outputs {
        if let Some(name) = &output.given {
            out.push(Alias {
                name: name.clone(),
                nodes: output.nodes.clone(),
            });
        }
    }
    out
}

/// Последний столбец результата с тем же выражением.
fn last_same(outputs: &[Output], node: &Node) -> Option<usize> {
    outputs.iter().rposition(|o| match o.nodes.as_slice() {
        [own] => same_node(own, node),
        _ => false,
    })
}

/// Имя из `AS`, если выражение — одно имя.
fn as_name(outputs: &[Output], expr: &Expr) -> Option<usize> {
    match &expr.node {
        Ast::Name { name, .. } => outputs.iter().position(|o| {
            o.given
                .as_ref()
                .is_some_and(|g| g.eq_ignore_ascii_case(name.as_str()))
        }),
        _ => None,
    }
}

/// Номер столбца из целого числа. Слишком большой номер простого запроса SQLite
/// находит, когда место ошибки уже забыто; `compound` — запрос составной.
fn column_number(
    expr: &Expr,
    (clause, term): (&str, usize),
    count: usize,
    compound: bool,
) -> Res<Option<usize>> {
    let number = match integer(expr) {
        Some(number) => number,
        None => return Ok(None),
    };
    if number < 1 || number > count as i64 {
        let message = format!(
            "{} {clause} BY term out of range - should be between 1 and {count}",
            ordinal(term)
        );
        let late = number > count as i64 && number <= 0xffff && !compound;
        return prepare(message, if late { NO_OFFSET } else { error_at(expr) });
    }
    Ok(Some(number as usize - 1))
}

/// Вернуть выражению `COLLATE`, снятый с исходного.
fn wrap_collate<'a>(expr: &Expr, node: Node<'a>) -> Res<Node<'a>> {
    match &expr.node {
        Ast::Collate(_, name) => match Collation::by_name(name.as_str()) {
            Some(collation) => Ok(Node::Collate(Box::new(node), collation)),
            None => prepare(format!("no such collation sequence: {name}"), NO_OFFSET),
        },
        _ => Ok(node),
    }
}

/// Разбить условие на части, соединённые AND.
fn split_and<'a>(node: Node<'a>, on: Option<usize>, out: &mut Vec<Cond<'a>>) {
    let mut stack = vec![node];
    while let Some(node) = stack.pop() {
        match node {
            Node::And(left, right) => {
                stack.push(*right);
                stack.push(*left);
            }
            node => out.push(Cond { node, on }),
        }
    }
}

fn result_names(outputs: &[Output]) -> Vec<String> {
    let mut out = Vec::new();
    for output in outputs {
        out.push(if let Some(given) = &output.given {
            given.clone()
        } else if let Some(column) = &output.column {
            column.clone()
        } else if output.span.is_empty() {
            format!("column{}", out.len() + 1)
        } else {
            output.span.clone()
        });
    }
    out
}

/// Сродство столбца подзапроса (`sqlite3SubqueryColumnTypes`).
fn column_affinity(nodes: &[&Node]) -> Affinity {
    let mut at = 0;
    let mut mask = 0;
    let mut affinity = nodes[0].affinity();
    while affinity == Affinity::None && at + 1 < nodes.len() {
        mask |= nodes[at].data_type();
        at += 1;
        affinity = nodes[at].affinity();
    }
    if affinity >= Affinity::Text && nodes.len() > 1 {
        for node in &nodes[at + 1..] {
            mask |= node.data_type();
        }
        if (affinity == Affinity::Text && mask & 1 != 0) || (affinity.is_numeric() && mask & 2 != 0)
        {
            affinity = Affinity::Blob;
        }
        if affinity.is_numeric() && matches!(nodes[0], Node::Cast(..)) {
            affinity = Affinity::FlexNum;
        }
    }
    affinity
}

/// Правила сравнения столбцов составного запроса: первое заданное слева.
fn compound_collations(built: &[Built]) -> Vec<Collation> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < built[0].outputs.len() {
        let mut found = None;
        for part in built {
            if found.is_none() {
                found = part.outputs[at].nodes[0].collation();
            }
        }
        out.push(found.unwrap_or(Collation::Binary));
        at += 1;
    }
    out
}

/// Одна часть составного запроса.
#[derive(Clone, Copy)]
pub enum Part<'q> {
    Core(&'q Core),
    /// Строка `VALUES`.
    Row(&'q [Expr]),
}

/// Что относится ко всему составному запросу.
pub struct Whole<'q, 'a> {
    pub order: &'q [Order],
    pub limit: Option<Node<'a>>,
    pub offset: Option<Node<'a>>,
    /// Запрос стоит под EXISTS, и столбцы его не нужны.
    pub unread: bool,
}

/// У всех частей должно быть поровну столбцов.
pub fn same_width(built: &[Built], ops: &[Compound]) -> Res<()> {
    let mut at = ops.len();
    while at > 0 {
        at -= 1;
        if built[at].outputs.len() != built[at + 1].outputs.len() {
            if built[at + 1].values {
                let message = "all VALUES must have the same number of terms".to_string();
                return prepare(message, NO_OFFSET);
            }
            let name = compound_name(ops[at]);
            let message = format!(
                "SELECTs to the left and right of {name} do not have the same number of result columns"
            );
            return prepare(message, NO_OFFSET);
        }
    }
    Ok(())
}

fn add_parts<'q>(core: &'q Core, out: &mut Vec<Part<'q>>) {
    if core.values.is_empty() {
        out.push(Part::Core(core));
    }
    for row in &core.values {
        out.push(Part::Row(row));
    }
}

/// Части запроса и операции между ними; строки `VALUES` соединяет `UNION ALL`.
pub fn parts_of(select: &Select) -> (Vec<Part<'_>>, Vec<Compound>) {
    let mut parts = Vec::new();
    let mut ops = Vec::new();
    add_parts(&select.first, &mut parts);
    ops.resize(parts.len() - 1, Compound::UnionAll);
    for (op, core) in &select.rest {
        ops.push(*op);
        add_parts(core, &mut parts);
        ops.resize(parts.len() - 1, Compound::UnionAll);
    }
    (parts, ops)
}
