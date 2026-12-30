//! Вычисление выражений над текущими строками.

use crate::ast::BinaryOp;
use crate::error::Res;
use crate::exec::{Row, Rt};
use crate::func::Func;
use crate::plan::{CmpOp, Node};
use crate::value::{Affinity, Value, bool_value, compare, compare_values, real_value, text_value};
use std::cmp::Ordering;
use std::rc::Rc;

/// Длиннее строку или blob запрос получить не может.
pub const MAX_LENGTH: usize = 100_000_000;

pub fn too_big<T>() -> Res<T> {
    crate::error::run("string or blob too big")
}

fn three<'a>(value: Option<bool>) -> Value<'a> {
    match value {
        Some(value) => bool_value(value),
        None => Value::Null,
    }
}

fn holds(op: CmpOp, order: Ordering) -> bool {
    match op {
        CmpOp::Eq | CmpOp::Is => order == Ordering::Equal,
        CmpOp::Ne | CmpOp::IsNot => order != Ordering::Equal,
        CmpOp::Lt => order == Ordering::Less,
        CmpOp::Le => order != Ordering::Greater,
        CmpOp::Gt => order == Ordering::Greater,
        CmpOp::Ge => order != Ordering::Less,
    }
}

impl<'a, 'p> Rt<'a, 'p> {
    pub fn read(&self, slot: usize, col: usize) -> Value<'a> {
        match &self.rows[slot] {
            Row::At(table, row) => self.tables[*table as usize].value(*row as usize, col),
            Row::Vals(values) => values.get(col).cloned().unwrap_or(Value::Null),
            Row::Null => Value::Null,
        }
    }

    /// Истинность: `None` — NULL.
    pub fn test(&mut self, node: &'p Node<'a>) -> Res<Option<bool>> {
        match node {
            Node::And(left, right) => {
                let left = self.test(left)?;
                if left == Some(false) {
                    return Ok(left);
                }
                Ok(match (left, self.test(right)?) {
                    (_, Some(false)) => Some(false),
                    (Some(true), Some(true)) => Some(true),
                    _ => None,
                })
            }
            Node::Or(left, right) => {
                let left = self.test(left)?;
                if left == Some(true) {
                    return Ok(left);
                }
                Ok(match (left, self.test(right)?) {
                    (_, Some(true)) => Some(true),
                    (Some(false), Some(false)) => Some(false),
                    _ => None,
                })
            }
            Node::Not(value) => Ok(self.test(value)?.map(|value| !value)),
            Node::IsNull { not, value } => Ok(Some(self.eval(value)?.is_null() != *not)),
            Node::Truth { value, not, want } => {
                let found = self.test(value)? == Some(*want);
                Ok(Some(found != *not))
            }
            Node::Compare {
                op,
                left,
                right,
                affinity,
                collation,
            } => {
                let left = self.eval(left)?;
                let right = self.eval(right)?;
                Ok(match compare_values(&left, &right, *affinity, *collation) {
                    Some(order) => Some(holds(*op, order)),
                    None => match op {
                        CmpOp::Is => Some(left.is_null() && right.is_null()),
                        CmpOp::IsNot => Some(left.is_null() != right.is_null()),
                        _ => None,
                    },
                })
            }
            Node::InList {
                value,
                items,
                affinity,
                collation,
            } => {
                let value = self.eval(value)?;
                let mut unknown = false;
                for item in items {
                    let item = self.eval(item)?;
                    match compare_values(&value, &item, *affinity, *collation) {
                        Some(Ordering::Equal) => return Ok(Some(true)),
                        Some(_) => {}
                        None => unknown = true,
                    }
                }
                Ok(if unknown { None } else { Some(false) })
            }
            Node::InSet {
                value,
                set,
                affinity,
            } => {
                let value = self.eval(value)?.apply(*affinity);
                Ok(set.has(&value))
            }
            Node::InSelect {
                values,
                select,
                affinities,
                collations,
            } => {
                let mut row = Vec::with_capacity(values.len());
                for value in values {
                    let affinity = affinities.get(row.len()).copied().unwrap_or_default();
                    row.push(self.eval(value)?.apply(affinity));
                }
                self.in_select(*select, &row, affinities, collations)
            }
            Node::Exists(select) => Ok(Some(self.exists(*select)?)),
            node => Ok(self.eval(node)?.truth()),
        }
    }

    pub fn eval(&mut self, node: &'p Node<'a>) -> Res<Value<'a>> {
        match node {
            Node::Const(value) => Ok(value.clone()),
            Node::Column {
                slot,
                col,
                affinity: Affinity::Real,
                ..
            } => {
                // `OP_RealAffinity`: из столбца REAL целое читается дробным.
                Ok(match self.read(*slot, *col) {
                    Value::Int(i) => Value::Real(i as f64),
                    value => value,
                })
            }
            Node::Column { slot, col, .. } => Ok(self.read(*slot, *col)),
            Node::Plus(value) => self.eval(value),
            Node::Collate(value, _) => self.eval(value),
            Node::Cast(value, affinity) => Ok(self.eval(value)?.cast(*affinity)),
            Node::Negate(value) => match value.as_ref() {
                Node::Const(Value::Real(r)) => Ok(Value::Real(-*r)),
                value => Ok(arithmetic(
                    BinaryOp::Sub,
                    &Value::Int(0),
                    &self.eval(value)?,
                )),
            },
            Node::BitNot(value) => Ok(match self.eval(value)? {
                Value::Null => Value::Null,
                value => Value::Int(!value.as_int()),
            }),
            Node::Arith(op, left, right) => {
                let left = self.eval(left)?;
                let right = self.eval(right)?;
                Ok(arithmetic(*op, &left, &right))
            }
            Node::Concat(left, right) => {
                let left = self.eval(left)?;
                let right = self.eval(right)?;
                concat(&left, &right)
            }
            Node::Case { arms, other } => {
                for (when, then) in arms {
                    if self.test(when)? == Some(true) {
                        return self.eval(then);
                    }
                }
                match other {
                    Some(other) => self.eval(other),
                    None => Ok(Value::Null),
                }
            }
            Node::Call {
                func,
                args,
                collation,
                ..
            } => self.call(*func, args, *collation),
            Node::Query { select, col, .. } => Ok(match self.first_row(*select)? {
                Some(row) => row.get(*col).cloned().unwrap_or(Value::Null),
                None => Value::Null,
            }),
            Node::Let { slot, value, body } => {
                let value = self.eval(value)?;
                self.rows[*slot] = Row::Vals(Rc::new(vec![value]));
                self.eval(body)
            }
            node => Ok(three(self.test(node)?)),
        }
    }

    fn call(
        &mut self,
        func: Func,
        args: &'p [Node<'a>],
        collation: crate::value::Collation,
    ) -> Res<Value<'a>> {
        // Эти функции считают только нужные аргументы.
        match func {
            Func::Coalesce => {
                for arg in args {
                    let value = self.eval(arg)?;
                    if !value.is_null() {
                        return Ok(value);
                    }
                }
                return Ok(Value::Null);
            }
            Func::Iif => {
                let mut at = 0;
                while at + 1 < args.len() {
                    if self.test(&args[at])? == Some(true) {
                        return self.eval(&args[at + 1]);
                    }
                    at += 2;
                }
                return match args.get(at) {
                    Some(other) => self.eval(other),
                    None => Ok(Value::Null),
                };
            }
            _ => {}
        }
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            values.push(self.eval(arg)?);
        }
        if let Func::Min | Func::Max = func {
            return Ok(extreme(func == Func::Max, values, collation));
        }
        if func == Func::NullIf {
            let same = compare(&values[0], &values[1], collation) == Ordering::Equal;
            return Ok(if same {
                Value::Null
            } else {
                values.swap_remove(0)
            });
        }
        let long = values.iter().any(is_long);
        let value = self.scalar.call(func, values)?;
        if long || is_long(&value) {
            self.check_time()?;
        }
        Ok(value)
    }
}

/// Обработка такого значения заметна по времени, а функций в одной строке бывает много.
fn is_long(value: &Value) -> bool {
    bytes_of(value).is_some_and(|bytes| bytes.len() > 1 << 16)
}

/// `min(a, b, …)` и `max(a, b, …)`: любой NULL даёт NULL.
fn extreme<'a>(max: bool, values: Vec<Value<'a>>, collation: crate::value::Collation) -> Value<'a> {
    let mut best = 0;
    let mut at = 0;
    while at < values.len() {
        if values[at].is_null() {
            return Value::Null;
        }
        // Из равных min берёт последнее, max — первое.
        let order = compare(&values[at], &values[best], collation);
        let better = if max {
            order == Ordering::Greater
        } else {
            order != Ordering::Greater
        };
        if better {
            best = at;
        }
        at += 1;
    }
    values.into_iter().nth(best).unwrap_or(Value::Null)
}

fn bytes_of<'v>(value: &'v Value<'_>) -> Option<&'v [u8]> {
    match value {
        Value::Blob(bytes) => Some(bytes.as_slice()),
        value => value.text().map(|text| text.as_bytes()),
    }
}

/// `a || b`: числа становятся текстом, байты blob склеиваются как есть.
fn concat<'a>(left: &Value<'a>, right: &Value<'a>) -> Res<Value<'a>> {
    if left.is_null() || right.is_null() {
        return Ok(Value::Null);
    }
    let blob = matches!(left, Value::Blob(_)) || matches!(right, Value::Blob(_));
    let as_text = |value: &Value<'a>| match value {
        Value::Int(_) | Value::Real(_) => value.to_text(),
        value => value.clone(),
    };
    let (left, right) = (as_text(left), as_text(right));
    if blob {
        let mut out = bytes_of(&left).unwrap_or(&[]).to_vec();
        out.extend_from_slice(bytes_of(&right).unwrap_or(&[]));
        return Ok(text_value(String::from_utf8_lossy(&out).to_string()));
    }
    let (a, b) = (left.text().unwrap_or(""), right.text().unwrap_or(""));
    if a.len() + b.len() > MAX_LENGTH {
        return too_big();
    }
    let mut out = String::with_capacity(a.len() + b.len());
    out.push_str(a);
    out.push_str(b);
    Ok(text_value(out))
}

fn shift<'a>(value: i64, by: i64, left: bool) -> Value<'a> {
    let left = if by < 0 { !left } else { left };
    let by = by.unsigned_abs();
    Value::Int(if by >= 64 {
        if value >= 0 || left { 0 } else { -1 }
    } else if left {
        ((value as u64) << by) as i64
    } else {
        value >> by
    })
}

fn integers<'a>(op: BinaryOp, a: i64, b: i64) -> Option<Value<'a>> {
    let found = match op {
        BinaryOp::Add => a.checked_add(b),
        BinaryOp::Sub => a.checked_sub(b),
        BinaryOp::Mul => a.checked_mul(b),
        BinaryOp::Div if b == 0 => return Some(Value::Null),
        BinaryOp::Div => a.checked_div(b),
        _ => return Some(remainder(a, b).map_or(Value::Null, Value::Int)),
    };
    found.map(Value::Int)
}

fn remainder(a: i64, b: i64) -> Option<i64> {
    match b {
        0 => None,
        -1 => Some(0),
        b => a.checked_rem(b),
    }
}

/// `+ - * / % & | << >>`.
pub fn arithmetic<'a>(op: BinaryOp, left: &Value<'a>, right: &Value<'a>) -> Value<'a> {
    if left.is_null() || right.is_null() {
        return Value::Null;
    }
    match op {
        BinaryOp::BitAnd => return Value::Int(left.as_int() & right.as_int()),
        BinaryOp::BitOr => return Value::Int(left.as_int() | right.as_int()),
        BinaryOp::ShiftLeft => return shift(left.as_int(), right.as_int(), true),
        BinaryOp::ShiftRight => return shift(left.as_int(), right.as_int(), false),
        _ => {}
    }
    let (a, b) = (left.to_number(), right.to_number());
    if let (Value::Int(a), Value::Int(b)) = (&a, &b) {
        if let Some(value) = integers(op, *a, *b) {
            return value;
        }
    }
    // Не из `a` и `b`: у текста `-0x` целое уже потеряло знак нуля.
    let (x, y) = (left.as_real(), right.as_real());
    real_value(match op {
        BinaryOp::Add => x + y,
        BinaryOp::Sub => x - y,
        BinaryOp::Mul => x * y,
        BinaryOp::Div if y == 0.0 => return Value::Null,
        BinaryOp::Div => x / y,
        _ => match remainder(left.as_int(), right.as_int()) {
            Some(found) => found as f64,
            None => return Value::Null,
        },
    })
}
