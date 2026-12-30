//! Агрегаты: накопление, вычитание ушедших из окна строк, итог.

use crate::error::{Res, check_time, run};
use crate::eval::{MAX_LENGTH, too_big};
use crate::func::Agg;
use crate::json::push_quoted;
use crate::json_fn::push_value;
use crate::plan::AggCall;
use crate::sort::{Order, sorted};
use crate::value::{Collation, Value, compare, json_value, real_value, text_value};
use std::cmp::Ordering;
use std::time::Instant;

/// Сумма: пока можно — целая, затем вещественная с поправкой Кэхэна — Бабушки — Ноймайера.
#[derive(Debug, Clone, Default)]
pub struct Sum {
    count: i64,
    int: i64,
    real: f64,
    rest: f64,
    approx: bool,
    overflow: bool,
}

/// Целые дальше этого числа `f64` хранит неточно.
const EXACT: i64 = 4_503_599_627_370_496;

impl Sum {
    fn add_real(&mut self, r: f64) {
        let sum = self.real;
        let total = sum + r;
        if sum.abs() > r.abs() {
            self.rest += (sum - total) + r;
        } else {
            self.rest += (r - total) + sum;
        }
        self.real = total;
    }

    fn add_int(&mut self, value: i64) {
        if value <= -EXACT || value >= EXACT {
            let small = value % 16384;
            self.add_real((value - small) as f64);
            self.add_real(small as f64);
        } else {
            self.add_real(value as f64);
        }
    }

    /// Перейти от целой суммы к вещественной.
    fn start_real(&mut self) {
        let small = if self.int <= -EXACT || self.int >= EXACT {
            self.int % 16384
        } else {
            0
        };
        self.real = (self.int - small) as f64;
        self.rest = small as f64;
        self.approx = true;
    }

    fn step(&mut self, value: &Value) {
        let value = value.clone().numeric_argument();
        if value.is_null() {
            return;
        }
        self.count += 1;
        if let Value::Int(i) = value {
            if !self.approx {
                if let Some(sum) = self.int.checked_add(i) {
                    self.int = sum;
                    return;
                }
                self.overflow = true;
                self.start_real();
            }
            self.add_int(i);
            return;
        }
        if self.approx {
            self.overflow = false;
        } else {
            self.start_real();
        }
        self.add_real(value.as_real());
    }

    fn undo(&mut self, value: &Value) {
        let value = value.clone().numeric_argument();
        if value.is_null() {
            return;
        }
        self.count -= 1;
        if !self.approx {
            if let Some(sum) = self.int.checked_sub(value.as_int()) {
                self.int = sum;
                return;
            }
            self.overflow = true;
            self.start_real();
        }
        match value {
            Value::Int(i64::MIN) => {
                self.add_int(i64::MAX);
                self.add_int(1);
            }
            Value::Int(i) => self.add_int(-i),
            value => self.add_real(-value.as_real()),
        }
    }

    fn total(&self) -> f64 {
        if !self.approx {
            self.int as f64
        } else if self.rest.is_finite() {
            self.real + self.rest
        } else {
            self.real
        }
    }

    fn value<'a>(&self, agg: Agg) -> Res<Value<'a>> {
        if agg == Agg::Total {
            return Ok(real_value(self.total()));
        }
        if self.count <= 0 {
            return Ok(Value::Null);
        }
        if agg == Agg::Avg {
            return Ok(real_value(self.total() / self.count as f64));
        }
        if !self.approx {
            return Ok(Value::Int(self.int));
        }
        if self.overflow {
            return run("integer overflow");
        }
        Ok(real_value(self.total()))
    }
}

/// Накопленное агрегатом.
#[derive(Debug, Clone)]
pub enum State<'a> {
    Count(i64),
    Sum(Agg, Sum),
    /// `min` и `max`.
    Best(bool, Option<Value<'a>>),
    /// Склейка текста; у JSON — уже с открытой скобкой.
    Text(Agg, Vec<u8>, bool),
}

impl<'a> State<'a> {
    pub fn new(agg: Agg) -> State<'a> {
        match agg {
            Agg::Count => State::Count(0),
            Agg::Sum | Agg::Total | Agg::Avg => State::Sum(agg, Sum::default()),
            Agg::Min => State::Best(false, None),
            Agg::Max => State::Best(true, None),
            Agg::GroupConcat | Agg::StringAgg | Agg::JsonArray | Agg::JsonObject => {
                State::Text(agg, Vec::new(), false)
            }
        }
    }

    /// Сколько памяти добавит строка.
    pub fn grows(&self, args: &[Value]) -> usize {
        match self {
            State::Text(..) => args
                .iter()
                .map(|arg| arg.text().map_or(20, |text| text.len() + 2))
                .sum(),
            _ => 0,
        }
    }

    /// Учесть строку. Ответ есть только у `min` и `max`: брать ли из неё прочие столбцы.
    pub fn step(&mut self, args: &[Value<'a>], collation: Collation) -> Res<Option<bool>> {
        match self {
            State::Count(count) => {
                if args.first().is_none_or(|arg| !arg.is_null()) {
                    *count += 1;
                }
            }
            State::Sum(_, sum) => sum.step(&args[0]),
            State::Best(max, best) => {
                let better = match best {
                    None => !args[0].is_null(),
                    Some(_) if args[0].is_null() => return Ok(Some(false)),
                    Some(best) => {
                        let order = compare(best, &args[0], collation);
                        order
                            == if *max {
                                Ordering::Less
                            } else {
                                Ordering::Greater
                            }
                    }
                };
                let first = best.is_none();
                if better {
                    *best = Some(args[0].clone());
                }
                return Ok(Some(better || first));
            }
            State::Text(agg, out, started) => push_item(*agg, out, started, args)?,
        }
        Ok(None)
    }

    /// Убрать самую раннюю строку; `false` — итог нужно считать заново.
    pub fn undo(&mut self, args: &[Value<'a>]) -> bool {
        match self {
            State::Count(count) => {
                if args.first().is_none_or(|arg| !arg.is_null()) {
                    *count -= 1;
                }
                true
            }
            State::Sum(_, sum) => {
                sum.undo(&args[0]);
                true
            }
            _ => false,
        }
    }

    pub fn value(&self) -> Res<Value<'a>> {
        Ok(match self {
            State::Count(count) => Value::Int(*count),
            State::Sum(agg, sum) => return sum.value(*agg),
            State::Best(_, best) => best.clone().unwrap_or(Value::Null),
            State::Text(agg, out, started) => {
                let mut out = out.clone();
                let (open, close) = match agg {
                    Agg::JsonArray => (b'[', b']'),
                    Agg::JsonObject => (b'{', b'}'),
                    _ if !*started => return Ok(Value::Null),
                    _ => return Ok(text_value(String::from_utf8_lossy(&out).to_string())),
                };
                if !*started {
                    out.push(open);
                }
                out.push(close);
                json_value(String::from_utf8_lossy(&out).to_string())
            }
        })
    }
}

fn push_item(agg: Agg, out: &mut Vec<u8>, started: &mut bool, args: &[Value]) -> Res<()> {
    let first = !*started;
    match agg {
        Agg::JsonArray => {
            out.push(if first { b'[' } else { b',' });
            push_value(out, &args[0])?;
        }
        Agg::JsonObject => {
            if first {
                out.push(b'{');
            }
            if !args[0].is_null() {
                if out.len() > 1 {
                    out.push(b',');
                }
                push_quoted(out, args[0].to_owned_text().as_bytes());
                out.push(b':');
                push_value(out, &args[1])?;
            }
        }
        _ => {
            if args[0].is_null() {
                return Ok(());
            }
            if !first {
                match args.get(1) {
                    Some(separator) => push_text(out, separator),
                    None => out.push(b','),
                }
            }
            push_text(out, &args[0]);
        }
    }
    *started = true;
    if out.len() > MAX_LENGTH {
        return too_big();
    }
    Ok(())
}

fn push_text(out: &mut Vec<u8>, value: &Value) {
    match value.text() {
        Some(text) => out.extend_from_slice(text.as_bytes()),
        None if value.is_null() => {}
        None => out.extend_from_slice(value.to_owned_text().as_bytes()),
    }
}

/// Итог; строки, отложенные ради `ORDER BY` внутри агрегата, сначала сортируются.
pub fn finish<'a>(
    state: &mut State<'a>,
    waiting: &mut Vec<Value<'a>>,
    call: &AggCall<'a>,
    deadline: Option<Instant>,
) -> Res<Value<'a>> {
    if !waiting.is_empty() {
        let order = Order::of_keys(&call.order);
        let cells = std::mem::take(waiting);
        let width = call.order.len() + call.args.len();
        let rows = sorted(cells.len() / width, deadline, |a, b| {
            order.compare(&cells[a * width..], &cells[b * width..])
        })?;
        let mut steps = 0;
        for row in rows {
            steps += 1;
            if steps % 512 == 0 {
                check_time(deadline)?;
            }
            let from = row as usize * width + call.order.len();
            state.step(&cells[from..from + call.args.len()], call.collation)?;
        }
    }
    state.value()
}
