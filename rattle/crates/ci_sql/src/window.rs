//! Оконные функции. Окна с одинаковым разделом, порядком и границами считаются за
//! один проход; порядок строк после проходов тот же, что у вложенных подзапросов SQLite.

use crate::aggregate::State;
use crate::ast::{BinaryOp, Exclude, FrameUnit};
use crate::error::{Res, check_time, run};
use crate::eval::arithmetic;
use crate::exec::{Row, Rt, weight};
use crate::func::Win;
use crate::plan::{BoundPlan, CorePlan, Key, WinFunc, WindowCall};
use crate::sort::{Order, arrange, sorted};
use crate::value::{Affinity, Collation, Value, compare, plain, real_value};
use std::cmp::Ordering;
use std::rc::Rc;
use std::time::Instant;

/// Строка на входе прохода.
#[derive(Default)]
struct Input<'a> {
    row: usize,
    /// Раздел, за ним порядок.
    keys: Vec<Value<'a>>,
    /// Аргументы каждого окна прохода; `None` — строку отсеял `FILTER`.
    args: Vec<Option<Vec<Value<'a>>>>,
}

/// Раздел: его строки и границы равных по порядку.
struct Part<'a, 's> {
    rows: &'s [Input<'a>],
    /// Группа равных у каждой строки.
    group: Vec<usize>,
    /// Начала групп и общий конец.
    starts: Vec<usize>,
    /// Окно каждой строки: от и до.
    frames: Vec<(usize, usize)>,
    exclude: Exclude,
}

impl<'a, 's> Part<'a, 's> {
    /// Исключена ли строка `at` из окна строки `row`.
    fn excluded(&self, row: usize, at: usize) -> bool {
        match self.exclude {
            Exclude::No => false,
            Exclude::CurrentRow => row == at,
            Exclude::Group => self.group[row] == self.group[at],
            Exclude::Ties => row != at && self.group[row] == self.group[at],
        }
    }

    fn args(&self, at: usize, number: usize) -> Option<&[Value<'a>]> {
        match self.rows.get(at) {
            Some(row) => row.args[number].as_deref(),
            None => None,
        }
    }

    /// Аргумент встроенной функции: `FILTER` у них не бывает.
    fn arg(&self, at: usize, number: usize, arg: usize) -> Value<'a> {
        match self.args(at, number) {
            Some(args) => args.get(arg).cloned().unwrap_or(Value::Null),
            None => Value::Null,
        }
    }
}

/// Окна, которые считаются вместе с первым ещё не взятым.
fn passes(windows: &[WindowCall]) -> Vec<Vec<usize>> {
    let mut shapes = Vec::new();
    for call in windows {
        let bounds = (&call.start, &call.end, call.exclude);
        shapes.push(format!(
            "{:?} {bounds:?} {:?} {:?}",
            call.unit, call.partition, call.order
        ));
    }
    let mut out: Vec<Vec<usize>> = Vec::new();
    let mut at = 0;
    while at < windows.len() {
        match out.iter_mut().find(|pass| shapes[pass[0]] == shapes[at]) {
            Some(pass) => pass.push(at),
            None => out.push(vec![at]),
        }
        at += 1;
    }
    out
}

/// `OP_MustBeInt`: целое или то, что без потерь им становится.
fn whole(value: Value) -> Option<i64> {
    match value.apply(Affinity::Numeric) {
        Value::Int(i) => Some(i),
        _ => None,
    }
}

const BAD_NTH: &str = "second argument to nth_value must be a positive integer";

/// Проверенное расстояние до границы окна.
fn offset<'a>(value: Value<'a>, unit: FrameUnit, start: bool) -> Res<Value<'a>> {
    let value = value.apply(Affinity::Numeric);
    let (good, wanted) = if unit == FrameUnit::Range {
        (
            matches!(value, Value::Int(_) | Value::Real(_)) && value.as_real() >= 0.0,
            "number",
        )
    } else {
        (matches!(value, Value::Int(i) if i >= 0), "integer")
    };
    if good {
        return Ok(value);
    }
    let name = if start { "starting" } else { "ending" };
    run(format!("frame {name} offset must be a non-negative {wanted}").as_str())
}

/// Граница окна с посчитанным расстоянием.
enum Edge<'a> {
    First,
    Before(Value<'a>),
    Current,
    After(Value<'a>),
    Last,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Test {
    Ge,
    Gt,
    Le,
}

/// `a + distance ОП b` в порядке ключа: у `DESC` расстояние вычитается.
fn range_test<'a>(op: Test, a: &Value<'a>, distance: &Value<'a>, b: &Value<'a>, key: &Key) -> bool {
    // `ASC NULLS LAST` и `DESC NULLS FIRST`: NULL больше всех значений.
    let big_null = key.desc == key.nulls_first;
    let holds = |x: &Value| {
        let order = if x.is_null() || b.is_null() {
            let order = x.is_null().cmp(&b.is_null());
            if big_null { order } else { order.reverse() }
        } else {
            compare(x, b, key.collation)
        };
        let order = if key.desc { order.reverse() } else { order };
        match op {
            Test::Ge => order != Ordering::Less,
            Test::Gt => order == Ordering::Greater,
            Test::Le => order != Ordering::Greater,
        }
    };
    if a.is_text() || matches!(a, Value::Blob(_)) {
        return holds(a);
    }
    if op == Test::Ge && holds(a) {
        return true;
    }
    let step = if key.desc {
        BinaryOp::Sub
    } else {
        BinaryOp::Add
    };
    holds(&arithmetic(step, a, distance))
}

/// Номер строки за расстоянием `count` от `at`.
fn shift(at: usize, count: &Value, forward: bool) -> Option<usize> {
    let count = usize::try_from(count.as_int()).unwrap_or(usize::MAX);
    if forward {
        Some(at.saturating_add(count))
    } else {
        at.checked_sub(count)
    }
}

/// Окна всех строк раздела.
fn frames<'a>(
    part: &Part<'a, '_>,
    call: &WindowCall<'a>,
    from: &Edge<'a>,
    to: &Edge<'a>,
    split: usize,
    deadline: Option<Instant>,
) -> Res<Vec<(usize, usize)>> {
    let count = part.rows.len();
    let groups = part.starts.len() - 1;
    let start_of = |group: usize| part.starts[group.min(groups)];
    let key = |at: usize| &part.rows[at].keys[split];
    let range = call.unit == FrameUnit::Range;
    let rows = call.unit == FrameUnit::Rows;
    let paired = matches!(
        (from, to),
        (Edge::Before(_), Edge::Before(_)) | (Edge::After(_), Edge::After(_))
    );
    let mut out = Vec::with_capacity(count);
    let (mut low, mut high) = (0, 0);
    let mut row = 0;
    while row < count {
        if row % 4096 == 4095 {
            check_time(deadline)?;
        }
        let own = part.group[row];
        match to {
            Edge::First => high = 0,
            Edge::Last => high = count,
            Edge::Current if rows => high = row + 1,
            Edge::Current => high = start_of(own + 1),
            Edge::Before(distance) | Edge::After(distance) if range => {
                let forward = matches!(to, Edge::After(_));
                while high < count {
                    let stop = if forward {
                        !range_test(Test::Ge, key(row), distance, key(high), &call.order[0])
                    } else {
                        range_test(Test::Gt, key(high), distance, key(row), &call.order[0])
                    };
                    if stop {
                        break;
                    }
                    high = start_of(part.group[high] + 1);
                }
            }
            Edge::Before(distance) | Edge::After(distance) => {
                let forward = matches!(to, Edge::After(_));
                let at = if rows { row } else { own };
                high = match shift(at, distance, forward) {
                    None => 0,
                    Some(at) if rows => at.saturating_add(1).min(count),
                    Some(at) => start_of(at.saturating_add(1)),
                };
            }
        }
        match from {
            Edge::First => low = 0,
            Edge::Last => low = count,
            Edge::Current if rows => low = row,
            Edge::Current => low = start_of(own),
            Edge::Before(distance) | Edge::After(distance) if range => {
                let forward = matches!(from, Edge::After(_));
                while low < count && !(paired && low >= high) {
                    let stop = if forward {
                        range_test(Test::Le, key(row), distance, key(low), &call.order[0])
                    } else {
                        range_test(Test::Ge, key(low), distance, key(row), &call.order[0])
                    };
                    if stop {
                        break;
                    }
                    low = start_of(part.group[low] + 1);
                }
            }
            Edge::Before(distance) | Edge::After(distance) => {
                let forward = matches!(from, Edge::After(_));
                let at = if rows { row } else { own };
                low = match shift(at, distance, forward) {
                    None => 0,
                    Some(at) if rows => at.min(count),
                    Some(at) => start_of(at),
                };
            }
        }
        out.push((low, high.max(low)));
        row += 1;
    }
    Ok(out)
}

/// `min` и `max` в окне с движущимся началом: очередь возможных ответов.
struct Slide {
    rows: Vec<usize>,
    head: usize,
}

impl Slide {
    fn push<'a>(
        &mut self,
        part: &Part<'a, '_>,
        number: usize,
        at: usize,
        max: bool,
        collation: Collation,
    ) {
        let value = part.arg(at, number, 0);
        if value.is_null() {
            return;
        }
        while self.rows.len() > self.head {
            let last = part.arg(self.rows[self.rows.len() - 1], number, 0);
            let order = compare(&last, &value, collation);
            if order
                == if max {
                    Ordering::Greater
                } else {
                    Ordering::Less
                }
            {
                break;
            }
            self.rows.pop();
        }
        self.rows.push(at);
    }

    fn drop_before(&mut self, low: usize) {
        while self.head < self.rows.len() && self.rows[self.head] < low {
            self.head += 1;
        }
    }
}

impl<'a, 'p> Rt<'a, 'p> {
    /// Дополнить строки итогами оконных функций и расставить их в порядке SQLite.
    pub fn windows(
        &mut self,
        select: usize,
        plan: &'p CorePlan<'a>,
        waiting: Vec<Vec<Row<'a>>>,
    ) -> Res<Vec<Vec<Row<'a>>>> {
        let count = plan.windows.len();
        self.charge(select, waiting.len().saturating_mul(count * 24 + 40))?;
        let mut results = vec![vec![Value::Null; count]; waiting.len()];
        let mut order: Vec<usize> = (0..waiting.len()).collect();
        for pass in passes(&plan.windows).iter().rev() {
            order = self.pass((select, plan), &waiting, &order, pass, &mut results)?;
        }
        let mut waiting: Vec<Option<Vec<Row<'a>>>> = waiting.into_iter().map(Some).collect();
        let mut out = Vec::with_capacity(order.len());
        for at in order {
            let mut rows = waiting[at].take().unwrap_or_default();
            let found = std::mem::take(&mut results[at]);
            rows.push(Row::Vals(Rc::new(found.into_iter().map(plain).collect())));
            out.push(rows);
        }
        Ok(out)
    }

    fn pass(
        &mut self,
        (select, plan): (usize, &'p CorePlan<'a>),
        waiting: &[Vec<Row<'a>>],
        order: &[usize],
        pass: &[usize],
        results: &mut [Vec<Value<'a>>],
    ) -> Res<Vec<usize>> {
        let head = &plan.windows[pass[0]];
        let split = head.partition.len();
        let mut input = Vec::new();
        let mut used = 0;
        for row in order {
            self.tick()?;
            self.restore(plan, &waiting[*row]);
            let mut keys = Vec::with_capacity(split + head.order.len());
            for key in head.partition.iter().chain(&head.order) {
                keys.push(self.eval(&key.node)?);
            }
            let mut size = weight(&keys);
            let mut args = Vec::with_capacity(pass.len());
            for number in pass {
                let call = &plan.windows[*number];
                let mut values = Vec::with_capacity(call.args.len());
                for arg in &call.args {
                    values.push(self.eval(arg)?);
                }
                let kept = match &call.filter {
                    Some(filter) => self.test(filter)? == Some(true),
                    None => true,
                };
                size += weight(&values);
                args.push(kept.then_some(values));
            }
            self.charge(select, size)?;
            used += size;
            input.push(Input {
                row: *row,
                keys,
                args,
            });
        }
        let mut keys = head.partition.clone();
        keys.extend(head.order.iter().cloned());
        let whole_order = Order::of_keys(&keys);
        let partition = Order::of_keys(&head.partition);
        if !keys.is_empty() {
            let order = sorted(input.len(), self.deadline, |a, b| {
                whole_order.compare(&input[a].keys, &input[b].keys)
            })?;
            input = arrange(&mut input, &order);
        }
        let mut from = 0;
        while from < input.len() {
            let mut to = from + 1;
            while to < input.len()
                && partition.compare(&input[from].keys, &input[to].keys) == Ordering::Equal
            {
                to += 1;
            }
            let part = self.part(&input[from..to], head, &whole_order)?;
            for (number, window) in pass.iter().enumerate() {
                let before = self.memory;
                let values = self.window(&part, &plan.windows[*window], number)?;
                self.adopt(select, before)?;
                for (row, value) in part.rows.iter().zip(values) {
                    results[row.row][*window] = value;
                }
            }
            from = to;
        }
        self.release(select, used)?;
        Ok(input.iter().map(|row| row.row).collect())
    }

    fn edge(&mut self, bound: &'p BoundPlan<'a>, unit: FrameUnit, start: bool) -> Res<Edge<'a>> {
        Ok(match bound {
            BoundPlan::UnboundedPreceding => Edge::First,
            BoundPlan::CurrentRow => Edge::Current,
            BoundPlan::UnboundedFollowing => Edge::Last,
            BoundPlan::Preceding(node) => Edge::Before(offset(self.eval(node)?, unit, start)?),
            BoundPlan::Following(node) => Edge::After(offset(self.eval(node)?, unit, start)?),
        })
    }

    fn part<'s>(
        &mut self,
        rows: &'s [Input<'a>],
        call: &'p WindowCall<'a>,
        order: &Order,
    ) -> Res<Part<'a, 's>> {
        let mut group = vec![0];
        let mut starts = vec![0];
        let mut at = 1;
        while at < rows.len() {
            if order.compare(&rows[at - 1].keys, &rows[at].keys) != Ordering::Equal {
                starts.push(at);
            }
            group.push(starts.len() - 1);
            at += 1;
        }
        starts.push(rows.len());
        let from = self.edge(&call.start, call.unit, true)?;
        let to = self.edge(&call.end, call.unit, false)?;
        let mut part = Part {
            rows,
            group,
            starts,
            frames: Vec::new(),
            exclude: call.exclude,
        };
        part.frames = frames(&part, call, &from, &to, call.partition.len(), self.deadline)?;
        Ok(part)
    }

    fn window(
        &mut self,
        part: &Part<'a, '_>,
        call: &WindowCall<'a>,
        number: usize,
    ) -> Res<Vec<Value<'a>>> {
        let agg = match call.func {
            WinFunc::Win(win) => return self.built_in(part, win, number),
            WinFunc::Agg(agg) => agg,
        };
        let moving = !matches!(call.start, BoundPlan::UnboundedPreceding);
        let best = match State::new(agg) {
            State::Best(max, _) => Some(max),
            _ => None,
        };
        if part.exclude != Exclude::No {
            return self.scan(part, call, number);
        }
        let mut out = Vec::with_capacity(part.rows.len());
        let mut state = State::new(agg);
        let mut slide = Slide {
            rows: Vec::new(),
            head: 0,
        };
        let (mut low, mut high) = (0, 0);
        let mut last: Option<Value<'a>> = None;
        for (from, to) in &part.frames {
            self.tick()?;
            let changed = *from != low || *to > high;
            while high < *to {
                if let (Some(max), true) = (best, moving) {
                    slide.push(part, number, high, max, call.collation);
                } else if let Some(args) = part.args(high, number) {
                    self.tick()?;
                    state.step(args, call.collation)?;
                }
                high += 1;
            }
            if best.is_some() && moving {
                slide.drop_before(*from);
                out.push(match slide.rows.get(slide.head) {
                    Some(at) => part.arg(*at, number, 0),
                    None => Value::Null,
                });
                low = *from;
                continue;
            }
            let mut whole = true;
            while whole && low < (*from).min(high) {
                if let Some(args) = part.args(low, number) {
                    whole = state.undo(args);
                }
                low += 1;
            }
            low = *from;
            high = high.max(low);
            if !whole {
                state = State::new(agg);
                let mut at = low;
                while at < *to {
                    self.tick()?;
                    if let Some(args) = part.args(at, number) {
                        state.step(args, call.collation)?;
                    }
                    at += 1;
                }
            }
            let value = match &last {
                Some(value) if !changed => value.clone(),
                _ => self.window_value(&state)?,
            };
            last = Some(value.clone());
            out.push(value);
        }
        Ok(out)
    }

    fn window_value(&mut self, state: &State<'a>) -> Res<Value<'a>> {
        let value = state.value()?;
        if let Value::Str(text) | Value::Json(text) = &value {
            self.use_memory(text.len())?;
        }
        Ok(value)
    }

    /// `EXCLUDE`: окно каждой строки просматривается целиком.
    fn scan(
        &mut self,
        part: &Part<'a, '_>,
        call: &WindowCall<'a>,
        number: usize,
    ) -> Res<Vec<Value<'a>>> {
        let mut out = Vec::with_capacity(part.rows.len());
        let agg = match call.func {
            WinFunc::Agg(agg) => agg,
            WinFunc::Win(_) => return Ok(out),
        };
        let mut row = 0;
        while row < part.rows.len() {
            let (from, to) = part.frames[row];
            let mut state = State::new(agg);
            let mut at = from;
            while at < to {
                self.tick()?;
                if !part.excluded(row, at) {
                    if let Some(args) = part.args(at, number) {
                        state.step(args, call.collation)?;
                    }
                }
                at += 1;
            }
            out.push(self.window_value(&state)?);
            row += 1;
        }
        Ok(out)
    }

    fn built_in(&mut self, part: &Part<'a, '_>, win: Win, number: usize) -> Res<Vec<Value<'a>>> {
        let count = part.rows.len();
        let mut out = Vec::with_capacity(count);
        let tiles = match win {
            Win::NTile => part.arg(0, number, 0).as_int(),
            _ => 1,
        };
        if tiles <= 0 {
            return run("argument of ntile must be a positive integer");
        }
        let mut row = 0;
        while row < count {
            self.tick()?;
            let group = part.group[row];
            let rank = part.starts[group];
            out.push(match win {
                Win::RowNumber => Value::Int(row as i64 + 1),
                Win::Rank => Value::Int(rank as i64 + 1),
                Win::DenseRank => Value::Int(group as i64 + 1),
                Win::PercentRank if count <= 1 => Value::Real(0.0),
                Win::PercentRank => real_value(rank as f64 / (count - 1) as f64),
                Win::CumeDist => real_value(part.starts[group + 1] as f64 / count as f64),
                Win::NTile => Value::Int(tile(row as i64, count as i64, tiles)),
                Win::Lead | Win::Lag => neighbour(part, win == Win::Lead, number, row),
                Win::FirstValue | Win::LastValue | Win::NthValue => {
                    self.framed(part, win, number, row)?
                }
            });
            row += 1;
        }
        Ok(out)
    }

    /// `first_value`, `last_value`, `nth_value`.
    fn framed(
        &mut self,
        part: &Part<'a, '_>,
        win: Win,
        number: usize,
        row: usize,
    ) -> Res<Value<'a>> {
        let (from, to) = part.frames[row];
        if part.exclude != Exclude::No {
            let mut found = Value::Null;
            let mut seen = 0;
            let mut at = from;
            while at < to {
                self.tick()?;
                if !part.excluded(row, at) {
                    seen += 1;
                    let take = match win {
                        Win::FirstValue => seen == 1,
                        Win::LastValue => true,
                        _ => match whole(part.arg(at, number, 1)) {
                            Some(wanted) if wanted > 0 => wanted == seen,
                            _ => return run(BAD_NTH),
                        },
                    };
                    if take {
                        found = part.arg(at, number, 0);
                    }
                }
                at += 1;
            }
            return Ok(found);
        }
        let at = match win {
            Win::FirstValue => from,
            Win::LastValue => match to.checked_sub(1) {
                Some(at) => at,
                None => return Ok(Value::Null),
            },
            _ => match whole(part.arg(row, number, 1)) {
                Some(wanted) if wanted > 0 => {
                    from.saturating_add(usize::try_from(wanted - 1).unwrap_or(usize::MAX))
                }
                _ => return run(BAD_NTH),
            },
        };
        Ok(if at >= from && at < to {
            part.arg(at, number, 0)
        } else {
            Value::Null
        })
    }
}

/// Номер части из `tiles`, в которую попала строка.
fn tile(row: i64, count: i64, tiles: i64) -> i64 {
    let size = count / tiles;
    if size == 0 {
        return row + 1;
    }
    let large = count - tiles * size;
    let border = large * (size + 1);
    if row < border {
        1 + row / (size + 1)
    } else {
        1 + large + (row - border) / size
    }
}

/// `lead` и `lag`.
fn neighbour<'a>(part: &Part<'a, '_>, lead: bool, number: usize, row: usize) -> Value<'a> {
    let here = Value::Int(row as i64);
    let count = part.args(row, number).map_or(0, |args| args.len());
    let distance = if count > 1 {
        part.arg(row, number, 1)
    } else {
        Value::Int(1)
    };
    let step = if lead { BinaryOp::Add } else { BinaryOp::Sub };
    let at = match arithmetic(step, &here, &distance) {
        Value::Int(at) => usize::try_from(at).ok(),
        Value::Real(at) if at >= 0.0 && at == at.trunc() => Some(at as usize),
        _ => None,
    };
    match at {
        Some(at) if at < part.rows.len() => part.arg(at, number, 0),
        _ => part.arg(row, number, 2),
    }
}
