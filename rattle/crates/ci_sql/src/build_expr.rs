//! Выражения: имена становятся номерами, сравнения получают сродство и порядок.

use crate::ast::{
    BinaryOp, Bound, Call, Compound, Exclude, Expr, Frame, FrameUnit, InSet, Node as Ast, Select,
    UnaryOp, Window,
};
use crate::builder::{Builder, Owner, error_at};
use crate::error::{NO_OFFSET, Res, prepare, unsupported};
use crate::func::{Agg, Found, Func, Win, find};
use crate::plan::{
    AggCall, BoundPlan, CmpOp, Key, Node, WinFunc, WindowCall, compare_affinity, compare_collation,
    compare_node, same_call,
};
use crate::set::ValueSet;
use crate::value::{Affinity, Collation, Value, blob_value, text_value};
use std::rc::Rc;

fn cmp_op(op: BinaryOp) -> Option<CmpOp> {
    Some(match op {
        BinaryOp::Eq => CmpOp::Eq,
        BinaryOp::Ne => CmpOp::Ne,
        BinaryOp::Lt => CmpOp::Lt,
        BinaryOp::Le => CmpOp::Le,
        BinaryOp::Gt => CmpOp::Gt,
        BinaryOp::Ge => CmpOp::Ge,
        _ => return None,
    })
}

fn and<'a>(left: Node<'a>, right: Node<'a>) -> Node<'a> {
    Node::And(Box::new(left), Box::new(right))
}

fn or<'a>(left: Node<'a>, right: Node<'a>) -> Node<'a> {
    Node::Or(Box::new(left), Box::new(right))
}

/// Сравнение строк значений: `(a, b) < (c, d)`.
fn compare_rows<'a>(op: CmpOp, left: Vec<Node<'a>>, right: Vec<Node<'a>>) -> Node<'a> {
    let strict = match op {
        CmpOp::Le => CmpOp::Lt,
        CmpOp::Ge => CmpOp::Gt,
        op => op,
    };
    let mut pairs: Vec<(Node<'a>, Node<'a>)> = left.into_iter().zip(right).collect();
    let mut out = match pairs.pop() {
        Some((left, right)) => compare_node(op, left, right),
        None => return Node::Const(Value::Null),
    };
    while let Some((left, right)) = pairs.pop() {
        out = match op {
            CmpOp::Eq | CmpOp::Is => and(compare_node(op, left, right), out),
            CmpOp::Ne | CmpOp::IsNot => or(compare_node(op, left, right), out),
            // Остальные столбцы SQLite вычисляет, только если первые равны.
            _ => Node::Case {
                arms: vec![(compare_node(CmpOp::Eq, left.clone(), right.clone()), out)],
                other: Some(Box::new(compare_node(strict, left, right))),
            },
        };
    }
    out
}

/// Название `TRUE` или `FALSE` без кавычек. Таким же словом SQLite заменяет `x IN ()`.
fn truth_name(expr: &Expr) -> Option<bool> {
    let mut expr = expr;
    while let Ast::Collate(inner, _) = &expr.node {
        expr = inner;
    }
    match &expr.node {
        Ast::Bool(found) => Some(*found),
        Ast::Name {
            name,
            quoted: false,
        } if name.eq_ignore_ascii_case("true") => Some(true),
        Ast::Name {
            name,
            quoted: false,
        } if name.eq_ignore_ascii_case("false") => Some(false),
        _ => None,
    }
}

/// Столбцы SELECT под EXISTS не вычисляются: важно лишь, есть ли строки. UNION обязан
/// сравнить строки, но SQLite заменяет его на UNION ALL, пока нужна одна строка.
fn outputs_unread(select: &Select) -> bool {
    let limit = select.limit.as_ref().map(|limit| &limit.node);
    let one = select.offset.is_none() && matches!(limit, None | Some(Ast::Int(1)));
    select.rest.iter().all(|(op, _)| match op {
        Compound::UnionAll => true,
        Compound::Union => one,
        Compound::Except | Compound::Intersect => false,
    })
}

impl<'q, 'a> Builder<'q, 'a> {
    /// Выражение с одним значением.
    pub fn node(&mut self, expr: &'q Expr) -> Res<Node<'a>> {
        self.tick()?;
        match &expr.node {
            Ast::Null => Ok(Node::Const(Value::Null)),
            Ast::Int(n) => Ok(Node::Const(Value::Int(*n))),
            Ast::Real(r) => Ok(Node::Const(Value::Real(*r))),
            Ast::Text(s) => Ok(Node::Const(text_value(s.clone()))),
            Ast::Blob(b) => Ok(Node::Const(blob_value(b.clone()))),
            Ast::Bool(b) => Ok(Node::Const(Value::Int(*b as i64))),
            Ast::Param(at) => {
                let value = self.params.get(*at).cloned().unwrap_or(Value::Null);
                Ok(Node::Const(value))
            }
            Ast::Name { name, quoted } => self.lookup(None, None, name.as_str(), *quoted, expr.at),
            Ast::Dotted { db, table, name } => self.lookup(
                db.as_deref(),
                Some(table.as_str()),
                name.as_str(),
                false,
                expr.at,
            ),
            Ast::Unary(op, value) => {
                let value = Box::new(self.node(value)?);
                Ok(match op {
                    UnaryOp::Not => Node::Not(value),
                    UnaryOp::BitNot => Node::BitNot(value),
                    UnaryOp::Plus => Node::Plus(value),
                    UnaryOp::Minus => Node::Negate(value),
                })
            }
            Ast::Binary(op, left, right) => self.binary(*op, left, right),
            Ast::Is { not, left, right } => self.is(*not, left, right),
            Ast::IsNull { not, value } => {
                let value = Box::new(self.node(value)?);
                Ok(Node::IsNull { not: *not, value })
            }
            Ast::Between { value, low, high } => self.between(value, low, high),
            Ast::In { value, set } => self.in_set(value, set),
            Ast::Collate(value, name) => {
                let value = self.node(value)?;
                match Collation::by_name(name.as_str()) {
                    Some(collation) => Ok(Node::Collate(Box::new(value), collation)),
                    None => prepare(format!("no such collation sequence: {name}"), NO_OFFSET),
                }
            }
            Ast::Cast(value, name) => {
                let value = Box::new(self.node(value)?);
                Ok(Node::Cast(value, Affinity::of_type(name.as_str())))
            }
            Ast::Case { base, arms, other } => self.case(base.as_deref(), arms, other.as_deref()),
            Ast::Call(call) => self.call(call, expr.at),
            Ast::Exists(select) => {
                self.exists = outputs_unread(select);
                Ok(Node::Exists(self.select(select)?))
            }
            Ast::Query(select) => {
                let mut nodes = self.query(select)?;
                if nodes.len() != 1 {
                    return wrong_columns(nodes.len(), 1);
                }
                Ok(nodes.remove(0))
            }
            Ast::Row(_) => prepare("row value misused".to_string(), NO_OFFSET),
        }
    }

    /// Выражение, которое может быть строкой значений.
    pub fn vector(&mut self, expr: &'q Expr) -> Res<Vec<Node<'a>>> {
        match &expr.node {
            Ast::Row(list) => self.nodes(list),
            Ast::Query(select) => self.query(select),
            _ => Ok(vec![self.node(expr)?]),
        }
    }

    fn nodes(&mut self, list: &'q [Expr]) -> Res<Vec<Node<'a>>> {
        let mut out = Vec::new();
        for expr in list {
            out.push(self.node(expr)?);
        }
        Ok(out)
    }

    /// Подзапрос в выражении: по одному узлу на столбец.
    fn query(&mut self, select: &'q Select) -> Res<Vec<Node<'a>>> {
        let select = self.select(select)?;
        let mut out = Vec::new();
        for affinity in self.output_affinities(select) {
            out.push(Node::Query {
                select,
                col: out.len(),
                affinity,
                collation: None,
            });
        }
        Ok(out)
    }

    /// Сродство столбцов: у составного запроса — последней части.
    fn output_affinities(&self, select: usize) -> Vec<Affinity> {
        match self.program.selects[select].cores.last() {
            Some(core) => core.outputs.iter().map(|node| node.affinity()).collect(),
            None => Vec::new(),
        }
    }

    fn binary(&mut self, op: BinaryOp, left: &'q Expr, right: &'q Expr) -> Res<Node<'a>> {
        if let Some(op) = cmp_op(op) {
            return self.compare(op, left, right);
        }
        let left = self.node(left)?;
        let right = self.node(right)?;
        Ok(match op {
            BinaryOp::And => and(left, right),
            BinaryOp::Or => or(left, right),
            BinaryOp::Concat => Node::Concat(Box::new(left), Box::new(right)),
            op => Node::Arith(op, Box::new(left), Box::new(right)),
        })
    }

    fn compare(&mut self, op: CmpOp, left: &'q Expr, right: &'q Expr) -> Res<Node<'a>> {
        let at = error_at(left);
        let left = self.vector(left)?;
        let right = self.vector(right)?;
        if left.len() != right.len() {
            return prepare("row value misused".to_string(), at);
        }
        Ok(compare_rows(op, left, right))
    }

    fn is(&mut self, not: bool, left: &'q Expr, right: &'q Expr) -> Res<Node<'a>> {
        if truth_name(right).is_some() {
            let node = self.node(right)?;
            let mut inner = &node;
            while let Node::Collate(x, _) = inner {
                inner = x;
            }
            if let Node::Const(Value::Int(want)) = inner {
                let want = *want != 0;
                let value = Box::new(self.node(left)?);
                return Ok(Node::Truth { value, not, want });
            }
        }
        self.compare(if not { CmpOp::IsNot } else { CmpOp::Is }, left, right)
    }

    /// Вычислить `value` один раз, если повторять его дорого.
    fn once(&mut self, value: &Node<'a>) -> (Option<usize>, Node<'a>) {
        if value.is_simple() {
            return (None, value.clone());
        }
        let slot = self.new_slot(Owner::None);
        let (affinity, collation) = (value.affinity(), value.collation());
        let column = Node::Column {
            slot,
            col: 0,
            affinity,
            collation,
        };
        match collation {
            Some(rule) if value.has_collate() => {
                (Some(slot), Node::Collate(Box::new(column), rule))
            }
            _ => (Some(slot), column),
        }
    }

    fn between(&mut self, value: &'q Expr, low: &'q Expr, high: &'q Expr) -> Res<Node<'a>> {
        let at = error_at(value);
        let mut values = self.vector(value)?;
        let low = self.vector(low)?;
        let high = self.vector(high)?;
        if values.len() != low.len() || values.len() != high.len() {
            return prepare("row value misused".to_string(), at);
        }
        if values.len() > 1 {
            let above = compare_rows(CmpOp::Ge, values.clone(), low);
            return Ok(and(above, compare_rows(CmpOp::Le, values, high)));
        }
        let value = values.remove(0);
        let (slot, read) = self.once(&value);
        let above = compare_rows(CmpOp::Ge, vec![read.clone()], low);
        let body = and(above, compare_rows(CmpOp::Le, vec![read], high));
        Ok(bind(slot, value, body))
    }

    fn case(
        &mut self,
        base: Option<&'q Expr>,
        arms: &'q [(Expr, Expr)],
        other: Option<&'q Expr>,
    ) -> Res<Node<'a>> {
        let base = match base {
            Some(base) => Some(self.node(base)?),
            None => None,
        };
        let mut slot = None;
        let mut read = None;
        if let Some(base) = &base {
            let (found, node) = self.once(base);
            slot = found;
            read = Some(node);
        }
        let mut out = Vec::new();
        for (when, then) in arms {
            let mut when = self.node(when)?;
            if let Some(read) = &read {
                when = compare_node(CmpOp::Eq, read.clone(), when);
            }
            out.push((when, self.node(then)?));
        }
        let other = match other {
            Some(other) => Some(Box::new(self.node(other)?)),
            None => None,
        };
        let body = Node::Case { arms: out, other };
        Ok(match base {
            Some(base) => bind(slot, base, body),
            None => body,
        })
    }

    fn in_set(&mut self, value: &'q Expr, set: &'q InSet) -> Res<Node<'a>> {
        let mut values = self.vector(value)?;
        let items = match set {
            InSet::Query(select) => {
                let select = self.select(select)?;
                let found = self.program.selects[select].columns.len();
                if found != values.len() {
                    return wrong_columns(found, values.len());
                }
                return Ok(self.in_select(values, select));
            }
            InSet::List(items) => self.nodes(items)?,
        };
        if values.len() != 1 {
            return match value.node {
                Ast::Query(_) => wrong_columns(values.len(), 1),
                _ => prepare("row value misused".to_string(), NO_OFFSET),
            };
        }
        let value = Box::new(values.remove(0));
        let affinity = value.affinity();
        let collation = value.sort_collation();
        if !items.iter().all(|item| matches!(item, Node::Const(_))) {
            return Ok(Node::InList {
                value,
                items,
                affinity,
                collation,
            });
        }
        let mut set = ValueSet::new(vec![collation]);
        for item in items {
            if let Node::Const(item) = item {
                set.add(&[item.apply(affinity)]);
            }
        }
        Ok(Node::InSet {
            value,
            set: Rc::new(set),
            affinity,
        })
    }

    fn in_select(&self, values: Vec<Node<'a>>, select: usize) -> Node<'a> {
        let mut affinities = Vec::new();
        let mut collations = Vec::new();
        if let Some(core) = self.program.selects[select].cores.last() {
            for (value, output) in values.iter().zip(&core.outputs) {
                affinities.push(compare_affinity(output.affinity(), value.affinity()));
                collations.push(compare_collation(value, output));
            }
        }
        Node::InSelect {
            values,
            select,
            affinities,
            collations,
        }
    }

    fn call(&mut self, call: &'q Call, at: usize) -> Res<Node<'a>> {
        let name = call.name.as_str();
        let found = find(name, call.args.len());
        let error = |text: &str| -> Res<Node<'a>> { prepare(text.to_string(), at) };
        let (allow_agg, allow_win) = match self.scopes.last() {
            Some(scope) => (scope.allow_agg, scope.allow_win),
            None => (false, false),
        };
        let over = call.over.is_some();
        match found {
            Found::Scalar(_) | Found::Missing if over => {
                return error(&format!("{name}() may not be used as a window function"));
            }
            Found::Agg(_) if (over && !allow_win) || !allow_agg => {
                let kind = if over { "window" } else { "aggregate" };
                return error(&format!("misuse of {kind} function {name}()"));
            }
            Found::Win(_) if !over || !allow_win || !allow_agg => {
                return error(&format!("misuse of window function {name}()"));
            }
            Found::Unknown => return error(&format!("no such function: {name}")),
            Found::WrongArgs => {
                return error(&format!("wrong number of arguments to function {name}()"));
            }
            Found::Missing => return unsupported(&format!("функция {name}()"), at),
            Found::Scalar(_) if call.filter.is_some() => {
                return error(&format!(
                    "FILTER may not be used with non-aggregate {name}()"
                ));
            }
            Found::Scalar(_) if !call.order.is_empty() => {
                return error(&format!(
                    "ORDER BY may not be used with non-aggregate {name}()"
                ));
            }
            _ => {}
        }
        let func = match found {
            Found::Agg(agg) => return self.aggregate(agg, call, at),
            Found::Win(win) => return self.window_call(WinFunc::Win(win), call, at),
            Found::Scalar(func) => func,
            _ => return error(&format!("no such function: {name}")),
        };
        if name.eq_ignore_ascii_case("likelihood") {
            let chance = match &call.args[1].node {
                Ast::Real(chance) => *chance,
                _ => -1.0,
            };
            if !(0.0..=1.0).contains(&chance) {
                let message =
                    format!("second argument to {name}() must be a constant between 0.0 and 1.0");
                return prepare(message, at);
            }
        }
        let mut args = self.nodes(&call.args)?;
        if func == Func::Likely {
            return Ok(Node::Plus(Box::new(args.remove(0))));
        }
        let collation = first_collation(&args);
        Ok(Node::Call {
            func,
            args,
            collation,
            deferred: false,
        })
    }

    /// Аргументы агрегата не содержат ни окон, ни, без `OVER`, других агрегатов.
    fn inside_aggregate(&mut self, over: bool) -> (bool, bool) {
        match self.scopes.last_mut() {
            Some(scope) => {
                let saved = (scope.allow_agg, scope.allow_win);
                scope.allow_win = false;
                scope.allow_agg = scope.allow_agg && over;
                saved
            }
            None => (false, false),
        }
    }

    fn restore(&mut self, saved: (bool, bool)) {
        if let Some(scope) = self.scopes.last_mut() {
            (scope.allow_agg, scope.allow_win) = saved;
        }
    }

    fn aggregate(&mut self, agg: Agg, call: &'q Call, at: usize) -> Res<Node<'a>> {
        if call.over.is_some() {
            return self.window_call(WinFunc::Agg(agg), call, at);
        }
        let saved = self.inside_aggregate(false);
        let parts = self.aggregate_parts(agg, call);
        self.restore(saved);
        let mut plan = parts?;
        let owner = self.aggregate_owner(&plan);
        if matches!(agg, Agg::Min | Agg::Max) {
            // Порядок им не нужен, и строку для остальных столбцов он не меняет.
            plan.order.clear();
        }
        let innermost = self.scopes.len() - 1;
        let unread = self.unread.is_some_and(|level| owner < level);
        let allowed = self.scopes.last().is_some_and(|scope| scope.allow_agg);
        let scope = &mut self.scopes[owner];
        if allowed && unread && (!scope.allow_agg || scope.filtering) {
            return Ok(Node::Const(Value::Null));
        }
        if !scope.allow_agg {
            return prepare(format!("misuse of aggregate: {}()", call.name), at);
        }
        if owner < innermost && !unread && scope.allow_win && scope.deep.is_none() {
            scope.deep = Some((call.name.clone(), at));
        }
        let col = match scope.aggs.iter().position(|old| same_call(old, &plan)) {
            Some(col) => col,
            None => {
                scope.aggs.push(plan);
                scope.aggs.len() - 1
            }
        };
        scope.agg_names.push((call.name.clone(), at));
        let slot = scope.agg_slot;
        Ok(Node::Column {
            slot,
            col,
            affinity: Affinity::None,
            collation: None,
        })
    }

    fn aggregate_parts(&mut self, agg: Agg, call: &'q Call) -> Res<AggCall<'a>> {
        // Порядок разбирается раньше аргументов: от этого зависит, какая ошибка первая.
        let order = self.order_keys(&call.order)?;
        let args = self.nodes(&call.args)?;
        let filter = match &call.filter {
            Some(filter) => Some(self.node(filter)?),
            None => None,
        };
        if call.distinct && args.len() != 1 {
            let message = "DISTINCT aggregates must have exactly one argument".to_string();
            return prepare(message, NO_OFFSET);
        }
        let collation = first_collation(&args);
        Ok(AggCall {
            agg,
            args,
            distinct: call.distinct,
            order,
            filter,
            collation,
        })
    }

    /// Чей это агрегат: ближайшего SELECT, на строки которого он смотрит.
    fn aggregate_owner(&self, plan: &AggCall<'a>) -> usize {
        let mut slots = Vec::new();
        for node in &plan.args {
            node.slots(&self.program.selects, &mut slots);
        }
        crate::plan::key_slots(&plan.order, &self.program.selects, &mut slots);
        if let Some(filter) = &plan.filter {
            filter.slots(&self.program.selects, &mut slots);
        }
        let mut level = self.scopes.len();
        while level > 0 {
            level -= 1;
            if self.scopes[level]
                .items
                .iter()
                .any(|item| slots.contains(&item.slot))
            {
                return level;
            }
        }
        self.scopes.len() - 1
    }

    fn window_call(&mut self, func: WinFunc, call: &'q Call, at: usize) -> Res<Node<'a>> {
        let over = match &call.over {
            Some(over) => over,
            None => return prepare(format!("misuse of window function {}()", call.name), at),
        };
        if call.distinct {
            let message = "DISTINCT is not supported for window functions".to_string();
            return prepare(message, NO_OFFSET);
        }
        if !call.order.is_empty() {
            return unsupported("ORDER BY внутри аргументов оконной функции", at);
        }
        let saved = self.inside_aggregate(true);
        let plan = self.window_parts(func, call, over);
        self.restore(saved);
        let plan = plan?;
        let level = self.scopes.len() - 1;
        let scope = &mut self.scopes[level];
        scope.wins.push(plan);
        let (slot, col) = (scope.win_slot, scope.wins.len() - 1);
        Ok(Node::Column {
            slot,
            col,
            affinity: Affinity::None,
            collation: None,
        })
    }

    fn window_parts(
        &mut self,
        func: WinFunc,
        call: &'q Call,
        over: &'q Window,
    ) -> Res<WindowCall<'a>> {
        let args = self.nodes(&call.args)?;
        let shape = self.window_shape(over)?;
        let mut unit = FrameUnit::Range;
        let mut start = BoundPlan::UnboundedPreceding;
        let mut end = BoundPlan::CurrentRow;
        let mut exclude = Exclude::No;
        if let Some(frame) = shape.frame {
            check_frame(frame, shape.order.len())?;
            unit = frame.unit;
            start = self.bound(&frame.start)?;
            end = self.bound(&frame.end)?;
            exclude = frame.exclude;
        }
        if matches!(func, WinFunc::Win(_)) && call.filter.is_some() {
            let message = "FILTER clause may only be used with aggregate window functions";
            return prepare(message.to_string(), NO_OFFSET);
        }
        let mut partition = Vec::new();
        for expr in shape.partition {
            let node = self.node(expr)?;
            let collation = node.sort_collation();
            partition.push(Key {
                node,
                output: None,
                collation,
                desc: false,
                nulls_first: true,
            });
        }
        let order = self.order_keys(shape.order)?;
        let filter = match &call.filter {
            Some(filter) => Some(self.node(filter)?),
            None => None,
        };
        let collation = first_collation(&args);
        let mut out = WindowCall {
            func,
            args,
            filter,
            collation,
            partition,
            order,
            unit,
            start,
            end,
            exclude,
        };
        if let WinFunc::Win(win) = func {
            own_frame(win, &mut out);
        }
        Ok(out)
    }

    fn bound(&mut self, bound: &'q Bound) -> Res<BoundPlan<'a>> {
        Ok(match bound {
            Bound::UnboundedPreceding => BoundPlan::UnboundedPreceding,
            Bound::UnboundedFollowing => BoundPlan::UnboundedFollowing,
            Bound::CurrentRow => BoundPlan::CurrentRow,
            Bound::Preceding(expr) => BoundPlan::Preceding(self.distance(expr)?),
            Bound::Following(expr) => BoundPlan::Following(self.distance(expr)?),
        })
    }

    /// Расстояние до границы окна. Непостоянное SQLite молча заменяет на NULL.
    fn distance(&mut self, expr: &'q Expr) -> Res<Node<'a>> {
        if crate::parse_expr::is_constant(expr) {
            self.node(expr)
        } else {
            Ok(Node::Const(Value::Null))
        }
    }

    fn named_window(&self, name: &str) -> Res<&'q Window> {
        let defs = match self.scopes.last() {
            Some(scope) => scope.win_defs,
            None => &[],
        };
        // Последнее определение в списке SQLite находит первым.
        for (known, window) in defs.iter().rev() {
            if known.eq_ignore_ascii_case(name) {
                return Ok(window);
            }
        }
        prepare(format!("no such window: {name}"), NO_OFFSET)
    }

    /// Собрать окно из его описания и именованных окон, на которых оно основано.
    fn window_shape(&self, over: &'q Window) -> Res<Shape<'q>> {
        let own = Shape {
            partition: &over.partition,
            order: &over.order,
            frame: over.frame.as_ref(),
        };
        let name = match &over.base {
            Some(name) => name.as_str(),
            None => return Ok(own),
        };
        let mut base = self.named_window(name)?;
        let mut order: &'q [crate::ast::Order] = &base.order;
        let mut partition: &'q [Expr] = &base.partition;
        let mut hops = 0;
        // Именованное окно само может продолжать другое.
        while let Some(next) = &base.base {
            base = self.named_window(next.as_str())?;
            if order.is_empty() {
                order = &base.order;
            }
            partition = &base.partition;
            hops += 1;
            if hops > 100 {
                return prepare(format!("no such window: {name}"), NO_OFFSET);
            }
        }
        let base = self.named_window(name)?;
        if over.reference {
            return Ok(Shape {
                partition,
                order,
                frame: base.frame.as_ref(),
            });
        }
        let problem = if !over.partition.is_empty() {
            "PARTITION clause"
        } else if !order.is_empty() && !over.order.is_empty() {
            "ORDER BY clause"
        } else if base.frame.is_some() {
            "frame specification"
        } else {
            let order: &'q [crate::ast::Order] = if order.is_empty() { &over.order } else { order };
            return Ok(Shape {
                partition,
                order,
                frame: over.frame.as_ref(),
            });
        };
        prepare(
            format!("cannot override {problem} of window: {name}"),
            NO_OFFSET,
        )
    }
}

/// Окно с раскрытыми именами.
struct Shape<'q> {
    partition: &'q [Expr],
    order: &'q [crate::ast::Order],
    frame: Option<&'q Frame>,
}

fn check_frame(frame: &Frame, order: usize) -> Res<()> {
    let offset = |bound: &Bound| matches!(bound, Bound::Preceding(_) | Bound::Following(_));
    if frame.unit == FrameUnit::Range && (offset(&frame.start) || offset(&frame.end)) && order != 1
    {
        let message = "RANGE with offset PRECEDING/FOLLOWING requires one ORDER BY expression";
        return prepare(message.to_string(), NO_OFFSET);
    }
    Ok(())
}

fn bind<'a>(slot: Option<usize>, value: Node<'a>, body: Node<'a>) -> Node<'a> {
    match slot {
        Some(slot) => Node::Let {
            slot,
            value: Box::new(value),
            body: Box::new(body),
        },
        None => body,
    }
}

fn first_collation(args: &[Node]) -> Collation {
    for arg in args {
        if let Some(collation) = arg.collation() {
            return collation;
        }
    }
    Collation::Binary
}

/// Оконные функции сами задают границы: `sqlite3WindowUpdate`.
fn own_frame(win: Win, call: &mut WindowCall) {
    let (unit, start, end) = match win {
        Win::FirstValue | Win::LastValue | Win::NthValue => return,
        Win::RowNumber | Win::Lag => (
            FrameUnit::Rows,
            BoundPlan::UnboundedPreceding,
            BoundPlan::CurrentRow,
        ),
        Win::Rank | Win::DenseRank => (
            FrameUnit::Range,
            BoundPlan::UnboundedPreceding,
            BoundPlan::CurrentRow,
        ),
        _ => (
            FrameUnit::Rows,
            BoundPlan::UnboundedPreceding,
            BoundPlan::UnboundedFollowing,
        ),
    };
    call.unit = unit;
    call.start = start;
    call.end = end;
    call.exclude = Exclude::No;
}

pub fn wrong_columns<T>(found: usize, wanted: usize) -> Res<T> {
    prepare(
        format!("sub-select returns {found} columns - expected {wanted}"),
        NO_OFFSET,
    )
}
