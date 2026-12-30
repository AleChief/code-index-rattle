//! Порядок соединений и место каждого условия.
//!
//! Меняются местами только соседи по обычному соединению: `LEFT`, `RIGHT` и `CROSS`
//! стоят там, где написаны. Порядок из запроса остаётся, если другой не дешевле в 1,7 раза.

use crate::ast::Compound;
use crate::error::{Res, check_time};
use crate::func::Func;
use crate::plan::{
    CmpOp, Cond, CorePlan, ItemPlan, Level, Lookup, LookupKey, Node, Program, SelectPlan, Source,
    has_random,
};
use crate::tables::Table;
use crate::value::{Affinity, Collation, Value, hash_value};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

/// Сколько строк смотреть, оценивая число разных значений.
const SAMPLE: usize = 2000;
/// Больше значений в `IN` искать через указатель невыгодно.
const MAX_IN: usize = 200;

struct Planner<'p, 'a> {
    selects: &'p [SelectPlan<'a>],
    tables: &'p [Table<'a>],
    /// Ожидаемое число строк уже разобранных SELECT.
    sizes: &'p [f64],
    distinct: HashMap<(usize, usize), f64>,
    lookups: usize,
    deadline: Option<Instant>,
}

/// Что даёт условие при поиске строк одного элемента.
struct Effect {
    /// Элементы, от которых условие зависит: по биту на каждый.
    refs: u64,
    /// Во сколько раз остаётся меньше строк.
    share: f64,
    /// По условию строки можно искать, а не просматривать все.
    searched: bool,
}

/// Элемент FROM при выборе порядка.
struct Candidate {
    /// Элементы, которые должны стоять раньше: от них зависят аргументы.
    needs: u64,
    rows: f64,
    effects: Vec<Effect>,
}

/// Ожидаемая работа и число строк.
#[derive(Clone, Copy)]
struct Cost {
    work: f64,
    rows: f64,
}

/// Элементы, ранние условия, циклы и ожидаемое число строк.
type Placed<'a> = (Vec<ItemPlan<'a>>, Vec<Node<'a>>, Vec<Level<'a>>, f64);

/// Выбрать порядок во всех SELECT. `tables` — по номеру из `Program::tables`.
pub fn plan<'a>(
    program: &mut Program<'a>,
    tables: &[Table<'a>],
    deadline: Option<Instant>,
) -> Res<()> {
    let mut sizes: Vec<f64> = Vec::new();
    let mut select = 0;
    while select < program.selects.len() {
        let mut total = 0.0;
        let mut core = 0;
        while core < program.selects[select].cores.len() {
            let mut planner = Planner {
                selects: &program.selects,
                tables,
                sizes: &sizes,
                distinct: HashMap::new(),
                lookups: program.lookups,
                deadline,
            };
            let found = &program.selects[select].cores[core];
            let (items, early, levels, rows) = planner.core(found)?;
            program.lookups = planner.lookups;
            let place = &mut program.selects[select].cores[core];
            place.items = items;
            place.early = early;
            place.levels = levels;
            let shrinks = core > 0 && program.selects[select].ops[core - 1] != Compound::UnionAll;
            total += if shrinks { rows * 0.5 } else { rows };
            core += 1;
        }
        let plan = &program.selects[select];
        if let Some(Node::Const(Value::Int(limit))) = &plan.limit {
            if *limit >= 0 {
                total = total.min(*limit as f64);
            }
        }
        if plan.recursive.is_some() {
            total = total.max(100.0) * 10.0;
        }
        sizes.push(total.max(1.0));
        select += 1;
    }
    Ok(())
}

/// Есть ли внутри подзапрос: такое условие проверяется последним.
fn has_select(node: &Node) -> bool {
    node.finds(|x| {
        matches!(
            x,
            Node::Query { .. } | Node::Exists(_) | Node::InSelect { .. }
        )
    })
}

/// Даёт ли выражение NULL, когда все столбцы строки `slot` — NULL. SQLite (`as_sqlite`,
/// его `sqlite3ExprImpliesNonNullRow`) не заглядывает в функции, `IS` и `IN (SELECT …)`.
fn is_strict(node: &Node, slot: usize, as_sqlite: bool) -> bool {
    match node {
        Node::Column { slot: own, .. } => *own == slot,
        Node::Not(x) | Node::Negate(x) | Node::BitNot(x) | Node::Plus(x) => {
            is_strict(x, slot, as_sqlite)
        }
        Node::Collate(x, _) | Node::Cast(x, _) => is_strict(x, slot, as_sqlite),
        Node::Arith(_, x, y) | Node::Concat(x, y) => {
            is_strict(x, slot, as_sqlite) || is_strict(y, slot, as_sqlite)
        }
        // NULL AND 0 — уже не NULL, поэтому нужны обе части.
        Node::And(x, y) | Node::Or(x, y) => {
            is_strict(x, slot, as_sqlite) && is_strict(y, slot, as_sqlite)
        }
        Node::Let {
            slot: own,
            value,
            body,
        } => {
            is_strict(body, slot, as_sqlite)
                || (is_strict(value, slot, as_sqlite) && is_strict(body, *own, as_sqlite))
        }
        Node::Compare {
            op: CmpOp::Is | CmpOp::IsNot,
            ..
        } => false,
        Node::Compare { left, right, .. } => {
            is_strict(left, slot, as_sqlite) || is_strict(right, slot, as_sqlite)
        }
        Node::InSet { value, .. } | Node::InList { value, .. } => is_strict(value, slot, as_sqlite),
        Node::Call { func, args, .. } if !as_sqlite => {
            let known = [
                Func::Abs,
                Func::Glob,
                Func::Instr,
                Func::Length,
                Func::Like,
                Func::Lower,
            ];
            let more = [Func::Round, Func::Substr, Func::Upper];
            (known.contains(func) || more.contains(func))
                && args.iter().any(|x| is_strict(x, slot, as_sqlite))
        }
        _ => false,
    }
}

/// Не бывает ли условие истинным, когда все столбцы строки `slot` — NULL.
fn rejects(node: &Node, slot: usize, as_sqlite: bool) -> bool {
    match node {
        Node::And(x, y) => rejects(x, slot, as_sqlite) || rejects(y, slot, as_sqlite),
        Node::Or(x, y) => rejects(x, slot, as_sqlite) && rejects(y, slot, as_sqlite),
        Node::IsNull { not: true, value } => is_strict(value, slot, as_sqlite),
        Node::Let {
            slot: own,
            value,
            body,
        } => {
            rejects(body, slot, as_sqlite)
                || (is_strict(value, slot, as_sqlite) && rejects(body, *own, as_sqlite))
        }
        Node::Truth {
            value, not: false, ..
        } => !as_sqlite && is_strict(value, slot, as_sqlite),
        Node::InSelect { values, .. } => {
            !as_sqlite && values.iter().any(|value| is_strict(value, slot, as_sqlite))
        }
        Node::Compare {
            op: CmpOp::Is,
            left,
            right,
            ..
        } => match right.as_ref() {
            Node::Const(value) => {
                !as_sqlite && !value.is_null() && is_strict(left, slot, as_sqlite)
            }
            _ => false,
        },
        node => is_strict(node, slot, as_sqlite),
    }
}

/// Внешнее соединение, чьи дополненные строки условие всё равно отбросит, выполняется
/// как внутреннее: так его можно переставить и искать в нём по значению.
fn drop_outer(
    items: &mut [ItemPlan],
    conds: &[Cond],
    as_sqlite: bool,
    deadline: Option<Instant>,
) -> Res<()> {
    let mut again = true;
    let mut steps = 0;
    while again {
        again = false;
        let any_right = items.iter().any(|item| item.right);
        for cond in conds {
            let filters = match cond.on {
                None => true,
                Some(on) => !any_right && !items[on].left,
            };
            if !filters {
                continue;
            }
            steps += 1;
            if steps % 256 == 0 {
                check_time(deadline)?;
            }
            let mut first = usize::MAX;
            let mut at = 0;
            for item in items.iter_mut() {
                if rejects(&cond.node, item.slot, as_sqlite) {
                    again |= item.left;
                    item.left = false;
                    first = first.min(at);
                }
                // Без пары справа все строки левее — NULL.
                if item.right && first < at {
                    item.right = false;
                    again = true;
                }
                at += 1;
            }
        }
    }
    Ok(())
}

/// Части, соединённые OR.
fn alternatives<'n, 'a>(node: &'n Node<'a>) -> Vec<&'n Node<'a>> {
    let mut out = Vec::new();
    let mut stack = vec![node];
    while let Some(node) = stack.pop() {
        match node {
            Node::Or(x, y) => {
                stack.push(y);
                stack.push(x);
            }
            node => out.push(node),
        }
    }
    out
}

fn conjuncts<'n, 'a>(node: &'n Node<'a>) -> Vec<&'n Node<'a>> {
    let mut out = Vec::new();
    let mut stack = vec![node];
    while let Some(node) = stack.pop() {
        match node {
            Node::And(x, y) => {
                stack.push(y);
                stack.push(x);
            }
            node => out.push(node),
        }
    }
    out
}

impl<'p, 'a> Planner<'p, 'a> {
    fn slots(&self, node: &Node<'a>) -> Vec<usize> {
        let mut out = Vec::new();
        node.slots(self.selects, &mut out);
        out
    }

    fn core(&mut self, core: &CorePlan<'a>) -> Res<Placed<'a>> {
        check_time(self.deadline)?;
        let mut conds: Vec<Cond<'a>> = core.conds.clone();
        let mut items = core.items.clone();
        take_arguments(self, &mut items, &mut conds);
        drop_outer(&mut items, &conds, true, self.deadline)?;
        for item in items.iter_mut() {
            item.open_left = item.left;
            item.open_right = item.right;
        }
        drop_outer(&mut items, &conds, false, self.deadline)?;
        let mut plan = core.clone();
        plan.items = items;
        let refs: Vec<Vec<usize>> = conds.iter().map(|c| self.slots(&c.node)).collect();
        let order = self.order(&plan, &conds, &refs)?;
        let (early, levels) = self.place(&plan, conds, &refs, &order)?;
        let mut rows = 1.0;
        for level in &levels {
            rows *= self.level_rows(&plan, level);
        }
        if let Some(group) = &core.group {
            rows = if group.keys.is_empty() {
                1.0
            } else {
                (rows * 0.2).max(1.0)
            };
        }
        Ok((plan.items, early, levels, rows))
    }

    /// Место элемента, до которого условия WHERE проверять рано: последний RIGHT JOIN.
    fn last_right(core: &CorePlan<'a>, order: &[usize], until: usize) -> usize {
        let mut last = 0;
        let mut at = 0;
        while at < order.len() {
            if core.items[order[at]].right && order[at] <= until {
                last = at;
            }
            at += 1;
        }
        last
    }

    fn place(
        &mut self,
        core: &CorePlan<'a>,
        conds: Vec<Cond<'a>>,
        refs: &[Vec<usize>],
        order: &[usize],
    ) -> Res<(Vec<Node<'a>>, Vec<Level<'a>>)> {
        let mut levels = Vec::new();
        for item in order {
            levels.push(Level {
                item: *item,
                on: Vec::new(),
                filter: Vec::new(),
                lookups: Vec::new(),
            });
        }
        let any_right = core.items.iter().any(|item| item.right);
        let mut early = Vec::new();
        let mut number = 0;
        for cond in conds {
            let refs = &refs[number];
            number += 1;
            let mut at = 0;
            let mut own = false;
            let mut place = 0;
            for item in order {
                if refs.contains(&core.items[*item].slot) {
                    at = place;
                    own = true;
                }
                place += 1;
            }
            let outer = cond
                .on
                .filter(|on| core.items[*on].left || core.items[*on].right);
            if let Some(on) = outer {
                if let Some(level) = levels.iter_mut().find(|level| level.item == on) {
                    level.on.push(cond.node);
                }
                continue;
            }
            if has_random(&cond.node) && !order.is_empty() {
                at = order.len() - 1;
                own = true;
            }
            if order.is_empty() || (!own && (cond.on.is_none() || !any_right)) {
                early.push(cond.node);
                continue;
            }
            let until = cond.on.unwrap_or(usize::MAX);
            if !own {
                at = order.iter().position(|item| *item == until).unwrap_or(0);
            }
            let level = at.max(Planner::last_right(core, order, until));
            levels[level].filter.push(cond.node);
        }
        let mut at = 0;
        for level in &mut levels {
            level.on.sort_by_key(has_select);
            level.filter.sort_by_key(has_select);
            check_time(self.deadline)?;
            self.find_lookups(core, level, at > 0);
            at += 1;
        }
        Ok((early, levels))
    }

    /// Элемент — таблица или подзапрос, строки которого можно искать по значению.
    fn can_search(core: &CorePlan<'a>, item: usize) -> bool {
        matches!(
            core.items[item].source,
            Source::Table(_) | Source::Derived(_)
        )
    }

    /// Зависит ли условие только от строки `slot`.
    fn is_local(&self, cond: &Node<'a>, slot: usize) -> bool {
        self.slots(cond) == [slot] && !has_random(cond) && !has_select(cond)
    }

    fn find_lookups(&mut self, core: &CorePlan<'a>, level: &mut Level<'a>, repeated: bool) {
        let item = &core.items[level.item];
        if !Planner::can_search(core, level.item) {
            return;
        }
        let conds = if item.left || item.right {
            &level.on
        } else {
            &level.filter
        };
        let mut keys = Vec::new();
        let mut local = Vec::new();
        for cond in conds {
            if self.is_local(cond, item.slot) {
                local.push(cond.clone());
            }
            if let Some(key) = self.key(cond, item.slot) {
                add_key(&mut keys, key);
            }
        }
        let local = Rc::new(local);
        if !keys.is_empty() {
            level.lookups = vec![Lookup {
                keys,
                local,
                cache: self.lookups,
            }];
            self.lookups += 1;
            return;
        }
        for cond in conds {
            let parts = alternatives(cond);
            // На каждую часть нужен свой указатель.
            if parts.len() < 2 || parts.len() > MAX_IN {
                continue;
            }
            let count = parts.len();
            let mut lookups = Vec::new();
            for part in parts {
                let mut keys = Vec::new();
                for piece in conjuncts(part) {
                    if let Some(key) = self.key(piece, item.slot) {
                        add_key(&mut keys, key);
                    }
                }
                if keys.is_empty() {
                    break;
                }
                let cache = self.lookups + lookups.len();
                lookups.push(Lookup {
                    keys,
                    local: local.clone(),
                    cache,
                });
            }
            if lookups.len() == count {
                self.lookups += lookups.len();
                level.lookups = lookups;
                return;
            }
        }
        // Без равенств — просто список строк, прошедших условия.
        if repeated && !local.is_empty() {
            level.lookups = vec![Lookup {
                keys,
                local,
                cache: self.lookups,
            }];
            self.lookups += 1;
        }
    }

    /// Равенство, по которому можно искать строки `slot`.
    fn key(&self, cond: &Node<'a>, slot: usize) -> Option<LookupKey<'a>> {
        if has_random(cond) {
            return None;
        }
        let only = |node: &Node<'a>| self.slots(node) == [slot];
        let without = |node: &Node<'a>| !self.slots(node).contains(&slot);
        match cond {
            Node::Compare {
                op: CmpOp::Eq,
                left,
                right,
                affinity,
                collation,
            } => {
                let (inner, outer) = if only(left) && without(right) {
                    (left, right)
                } else if only(right) && without(left) {
                    (right, left)
                } else {
                    return None;
                };
                Some(LookupKey {
                    inner: inner.as_ref().clone(),
                    outer: vec![outer.as_ref().clone()],
                    affinity: *affinity,
                    collation: *collation,
                })
            }
            Node::InList {
                value,
                items,
                affinity,
                collation,
            } if only(value) && items.len() <= MAX_IN && items.iter().all(without) => {
                Some(LookupKey {
                    inner: value.as_ref().clone(),
                    outer: items.clone(),
                    affinity: *affinity,
                    collation: *collation,
                })
            }
            Node::InSet {
                value,
                set,
                affinity,
            } if only(value) && set.table.len() <= MAX_IN => {
                let mut outer = Vec::new();
                let mut at = 0;
                while at < set.table.len() {
                    outer.push(Node::Const(set.table.row(at)[0].clone()));
                    at += 1;
                }
                let collation = value.sort_collation();
                let inner = value.as_ref().clone();
                Some(LookupKey {
                    inner,
                    outer,
                    affinity: *affinity,
                    collation,
                })
            }
            _ => None,
        }
    }

    // ── Оценки ────────────────────────────────────────────────────────────

    fn item_rows(&self, core: &CorePlan<'a>, item: usize) -> f64 {
        match &core.items[item].source {
            Source::Table(table) => self.tables.get(*table).map_or(1.0, |t| t.rows as f64),
            Source::Derived(select) => self.sizes.get(*select).copied().unwrap_or(100.0),
            Source::Working(_) => 1.0,
            Source::Json { .. } => 10.0,
            Source::Pragma(_) => 20.0,
        }
    }

    /// Число разных значений столбца по выборке (оценка Хааса — Стокса).
    fn distinct(&mut self, table: usize, col: usize, collation: Collation) -> f64 {
        if let Some(found) = self.distinct.get(&(table, col)) {
            return *found;
        }
        let data = &self.tables[table];
        let rows = data.rows;
        let step = (rows / SAMPLE).max(1);
        let mut seen: HashMap<u64, usize> = HashMap::new();
        let mut taken = 0;
        let mut row = 0;
        while row < rows {
            let hash = hash_value(&data.value(row, col), collation, 0);
            let count = seen.get(&hash).copied().unwrap_or(0);
            seen.insert(hash, count + 1);
            taken += 1;
            row += step;
        }
        let single = seen.values().filter(|count| **count == 1).count() as f64;
        let (found, taken, rows) = (seen.len() as f64, taken as f64, rows as f64);
        let unseen = (1.0 - taken / rows.max(1.0)) * single / taken.max(1.0);
        let out = (found / (1.0 - unseen).max(1e-6)).clamp(1.0, rows.max(1.0));
        self.distinct.insert((table, col), out);
        out
    }

    fn key_distinct(&mut self, core: &CorePlan<'a>, item: usize, key: &LookupKey<'a>) -> f64 {
        let mut inner = &key.inner;
        while let Node::Collate(x, _) | Node::Plus(x) = inner {
            inner = x;
        }
        let rows = self.item_rows(core, item);
        match (&core.items[item].source, inner) {
            (Source::Table(table), Node::Column { col, .. }) => {
                self.distinct(*table, *col, key.collation)
            }
            _ => (rows * 0.5).max(1.0),
        }
    }

    /// Какую долю строк элемента оставит условие и помогает ли оно их искать.
    fn share(&mut self, core: &CorePlan<'a>, item: usize, cond: &Node<'a>) -> (f64, bool) {
        let slot = core.items[item].slot;
        let key = if Planner::can_search(core, item) {
            self.key(cond, slot)
        } else {
            None
        };
        match key {
            Some(key) => {
                let distinct = self.key_distinct(core, item, &key);
                ((key.outer.len() as f64 / distinct).min(1.0), true)
            }
            None => (selectivity(cond), self.is_local(cond, slot)),
        }
    }

    fn level_rows(&mut self, core: &CorePlan<'a>, level: &Level<'a>) -> f64 {
        let mut rows = self.item_rows(core, level.item);
        for cond in level.on.iter().chain(&level.filter) {
            rows *= self.share(core, level.item, cond).0;
        }
        let rows = rows.max(0.01);
        if core.items[level.item].left {
            rows.max(1.0)
        } else {
            rows
        }
    }

    // ── Порядок ───────────────────────────────────────────────────────────

    /// Условия и аргументы каждого элемента. Порядков перебирается много, поэтому
    /// всё, что от порядка не зависит, посчитано заранее.
    fn candidates(
        &mut self,
        core: &CorePlan<'a>,
        conds: &[Cond<'a>],
        refs: &[Vec<usize>],
    ) -> Res<Vec<Candidate>> {
        let bits = |slots: &[usize]| {
            let mut out = 0;
            let mut at = 0;
            for item in &core.items {
                if slots.contains(&item.slot) {
                    out |= bit(at);
                }
                at += 1;
            }
            out
        };
        let mut masks = Vec::with_capacity(refs.len());
        for slots in refs {
            masks.push(bits(slots));
        }
        let mut out = Vec::with_capacity(core.items.len());
        while out.len() < core.items.len() {
            check_time(self.deadline)?;
            let item = out.len();
            let mut needs = 0;
            for arg in &core.items[item].args {
                needs |= bits(&self.slots(arg));
            }
            let mut effects = Vec::new();
            for (cond, refs) in conds.iter().zip(&masks) {
                if refs & bit(item) != 0 {
                    let (share, searched) = self.share(core, item, &cond.node);
                    effects.push(Effect {
                        refs: *refs,
                        share,
                        searched,
                    });
                }
            }
            out.push(Candidate {
                needs,
                rows: self.item_rows(core, item),
                effects,
            });
        }
        Ok(out)
    }

    fn order(
        &mut self,
        core: &CorePlan<'a>,
        conds: &[Cond<'a>],
        refs: &[Vec<usize>],
    ) -> Res<Vec<usize>> {
        let mut out: Vec<usize> = Vec::new();
        let count = core.items.len();
        if count < 2 {
            out.extend(0..count);
            return Ok(out);
        }
        let candidates = self.candidates(core, conds, refs)?;
        let mut start = 0;
        while start < count {
            let mut end = start + 1;
            let alone = |at: usize| {
                let item = &core.items[at];
                item.left || item.right || item.fixed
            };
            // Элемент перед CROSS JOIN стоит на своём месте: он левый сосед.
            while end < count && !alone(end) {
                end += 1;
            }
            if alone(start) {
                out.push(start);
                start += 1;
                continue;
            }
            let run: Vec<usize> = (start..end).collect();
            let best = order_run(&candidates, &out, &run, self.deadline)?;
            out.extend(best);
            start = end;
        }
        Ok(out)
    }
}

/// Бит элемента: в одном FROM их не больше 64.
fn bit(item: usize) -> u64 {
    1u64.checked_shl(item as u32).unwrap_or(0)
}

/// Цена добавления элемента к уже стоящим `before`.
fn step(candidates: &[Candidate], before: u64, item: usize, cost: Cost) -> Cost {
    let candidate = &candidates[item];
    let mut rows = candidate.rows;
    let mut searched = false;
    for effect in &candidate.effects {
        if effect.refs & !(before | bit(item)) == 0 {
            rows *= effect.share;
            searched = searched || effect.searched;
        }
    }
    let rows = rows.max(0.01);
    let visited = if searched && before != 0 {
        rows.max(1.0) + candidate.rows / cost.rows.max(1.0)
    } else {
        candidate.rows
    };
    Cost {
        work: cost.work + cost.rows * visited,
        rows: cost.rows * rows,
    }
}

/// Можно ли поставить элемент, когда слева стоят `before`.
fn ready(candidates: &[Candidate], before: u64, item: usize) -> bool {
    candidates[item].needs & !before == 0
}

/// Лучший порядок элементов `run` после уже стоящих `before`: с каждого первого
/// дальше берётся самый дешёвый следующий.
fn order_run(
    candidates: &[Candidate],
    before: &[usize],
    run: &[usize],
    deadline: Option<Instant>,
) -> Res<Vec<usize>> {
    if run.len() < 2 {
        return Ok(run.to_vec());
    }
    let mut left = 0;
    for item in before {
        left |= bit(*item);
    }
    let start = Cost {
        work: 0.0,
        rows: 1.0,
    };
    let written = follow(candidates, left, run, start);
    let mut best: Option<(f64, Vec<usize>)> = written.map(|cost| (cost.work * 0.6, run.to_vec()));
    for first in run {
        check_time(deadline)?;
        if !ready(candidates, left, *first) {
            continue;
        }
        let mut order = vec![*first];
        let mut placed = left | bit(*first);
        let mut cost = step(candidates, left, *first, start);
        while order.len() < run.len() {
            let mut next: Option<(usize, Cost)> = None;
            for item in run {
                if placed & bit(*item) != 0 || !ready(candidates, placed, *item) {
                    continue;
                }
                let found = step(candidates, placed, *item, cost);
                let better = match &next {
                    Some((_, old)) => found.work + found.rows < old.work + old.rows,
                    None => true,
                };
                if better {
                    next = Some((*item, found));
                }
            }
            match next {
                Some((item, found)) => {
                    order.push(item);
                    placed |= bit(item);
                    cost = found;
                }
                None => break,
            }
        }
        if order.len() < run.len() {
            continue;
        }
        if best.as_ref().is_none_or(|(work, _)| cost.work < *work) {
            best = Some((cost.work, order));
        }
    }
    Ok(match best {
        Some((_, order)) => order,
        None => run.to_vec(),
    })
}

/// Цена порядка, в котором элементы записаны; `None` — так нельзя.
fn follow(candidates: &[Candidate], before: u64, run: &[usize], start: Cost) -> Option<Cost> {
    let mut placed = before;
    let mut cost = start;
    for item in run {
        if !ready(candidates, placed, *item) {
            return None;
        }
        cost = step(candidates, placed, *item, cost);
        placed |= bit(*item);
    }
    Some(cost)
}

/// Список `IN` в ключе один: сочетания двух списков дали бы слишком много поисков.
fn add_key<'a>(keys: &mut Vec<LookupKey<'a>>, key: LookupKey<'a>) {
    if key.outer.len() == 1 || keys.iter().all(|other| other.outer.len() == 1) {
        keys.push(key);
    }
}

/// Доля строк, которую оставляет условие без указателя.
fn selectivity(cond: &Node) -> f64 {
    match cond {
        Node::Compare {
            op: CmpOp::Eq | CmpOp::Is,
            ..
        } => 0.1,
        Node::Compare {
            op: CmpOp::Ne | CmpOp::IsNot,
            ..
        } => 0.9,
        Node::Compare { .. } => 0.4,
        Node::IsNull { not: true, .. } | Node::Not(_) => 0.8,
        Node::IsNull { .. } => 0.2,
        _ => 0.3,
    }
}

/// Равенство скрытому столбцу `json_each` или `pragma_*` — это его аргумент.
fn take_arguments<'a>(
    planner: &Planner<'_, 'a>,
    items: &mut [ItemPlan<'a>],
    conds: &mut Vec<Cond<'a>>,
) {
    for item in items {
        let first = match &item.source {
            Source::Json { .. } => 8,
            Source::Pragma(pragma) => pragma.columns().len() - 2,
            _ => continue,
        };
        while item.args.len() < 2 {
            let wanted = first + item.args.len();
            let mut found = None;
            let mut at = 0;
            for cond in conds.iter() {
                if let Node::Compare {
                    op: CmpOp::Eq,
                    left,
                    right,
                    ..
                } = &cond.node
                {
                    for (column, value) in [(left, right), (right, left)] {
                        let hidden = matches!(column.as_ref(),
                            Node::Column { slot, col, .. } if *slot == item.slot && *col == wanted);
                        if hidden && !planner.slots(value).contains(&item.slot) {
                            found = Some((at, value.as_ref().clone()));
                        }
                    }
                }
                at += 1;
            }
            match found {
                Some((at, value)) => {
                    conds.remove(at);
                    item.args.push(value);
                }
                None => break,
            }
        }
    }
}

/// Значение ключа в том виде, в каком его сравнит условие.
pub fn key_value<'a>(value: Value<'a>, affinity: Affinity) -> Value<'a> {
    if affinity.is_numeric() {
        value.numeric_argument()
    } else {
        value.apply(affinity)
    }
}
