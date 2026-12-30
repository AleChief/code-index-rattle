//! Сортировка строк по ключам: полная, с пределом и очередь рекурсивного `WITH`.

use crate::error::{Res, check_time};
use crate::exec::Vals;
use crate::plan::{Key, Node};
use crate::value::{Collation, Value, compare};
use std::cmp::Ordering;
use std::time::Instant;

/// Столько строк сортируется между проверками срока.
const RUN: usize = 1 << 14;

/// Номера от 0 до `count` по возрастанию, равные — в прежнем порядке. Обычную сортировку
/// посередине не прервать, поэтому сортируются отрезки, а затем сливаются.
pub fn sorted<F>(count: usize, deadline: Option<Instant>, order: F) -> Res<Vec<u32>>
where
    F: Fn(usize, usize) -> Ordering,
{
    let mut out = Vec::with_capacity(count);
    for at in 0..count {
        out.push(at as u32);
    }
    let mut from = 0;
    while from < count {
        let to = (from + RUN).min(count);
        out[from..to].sort_by(|a, b| order(*a as usize, *b as usize));
        check_time(deadline)?;
        from = to;
    }
    let mut width = RUN;
    while width < count {
        let mut next = Vec::with_capacity(count);
        while next.len() < count {
            let from = next.len();
            let middle = (from + width).min(count);
            let to = (middle + width).min(count);
            let (mut left, mut right) = (from, middle);
            while next.len() < to {
                if next.len() % RUN == 0 {
                    check_time(deadline)?;
                }
                let take_left = right == to
                    || (left < middle
                        && order(out[left] as usize, out[right] as usize) != Ordering::Greater);
                let side = if take_left { &mut left } else { &mut right };
                next.push(out[*side]);
                *side += 1;
            }
        }
        out = next;
        width *= 2;
    }
    Ok(out)
}

/// Элементы `list` в порядке `order`.
pub fn arrange<T: Default>(list: &mut [T], order: &[u32]) -> Vec<T> {
    let mut out = Vec::with_capacity(order.len());
    for at in order {
        out.push(std::mem::take(&mut list[*at as usize]));
    }
    out
}

/// Правило одного ключа: столбец, сравнение, убывание, NULL в начале.
type Rule = (usize, Collation, bool, bool);

#[derive(Debug, Clone, Default)]
pub struct Order {
    rules: Vec<Rule>,
}

impl Order {
    pub fn of_keys(keys: &[Key]) -> Order {
        let mut rules = Vec::new();
        for key in keys {
            rules.push((rules.len(), key.collation, key.desc, key.nulls_first));
        }
        Order { rules }
    }

    pub fn of_group(keys: &[(Node, Collation)]) -> Order {
        let mut rules = Vec::new();
        for (_, collation) in keys {
            rules.push((rules.len(), *collation, false, true));
        }
        Order { rules }
    }

    /// Указанные столбцы, за ними остальные из первых `width`.
    pub fn of_columns(order: &[Rule], width: usize, collations: &[Collation]) -> Order {
        let mut rules = order.to_vec();
        let mut col = 0;
        while col < width {
            if !order.iter().any(|rule| rule.0 == col) {
                let collation = collations.get(col).copied().unwrap_or_default();
                rules.push((col, collation, false, true));
            }
            col += 1;
        }
        Order { rules }
    }

    pub fn compare(&self, a: &[Value], b: &[Value]) -> Ordering {
        for (col, collation, desc, nulls_first) in &self.rules {
            let (x, y) = (&a[*col], &b[*col]);
            let found = match (x.is_null(), y.is_null()) {
                (true, true) => continue,
                (true, false) => {
                    return if *nulls_first {
                        Ordering::Less
                    } else {
                        Ordering::Greater
                    };
                }
                (false, true) => {
                    return if *nulls_first {
                        Ordering::Greater
                    } else {
                        Ordering::Less
                    };
                }
                _ => compare(x, y, *collation),
            };
            if found != Ordering::Equal {
                return if *desc { found.reverse() } else { found };
            }
        }
        Ordering::Equal
    }

    pub fn sort_rows<'a>(
        &self,
        mut rows: Vec<Vals<'a>>,
        deadline: Option<Instant>,
    ) -> Res<Vec<Vals<'a>>> {
        let order = sorted(rows.len(), deadline, |a, b| {
            self.compare(&rows[a], &rows[b])
        })?;
        Ok(arrange(&mut rows, &order))
    }
}

/// Строка, ожидающая сортировки: ключи, сама строка, её размер в памяти.
type Entry<'a> = (Vec<Value<'a>>, Vals<'a>, usize);

/// Сортировка с пределом: строки за первыми `keep` время от времени отбрасываются.
pub struct Sorter<'a> {
    order: Order,
    keep: usize,
    rows: Vec<Entry<'a>>,
    /// После первого отбрасывания: строки не раньше этой заведомо не нужны.
    full: bool,
    deadline: Option<Instant>,
}

impl<'a> Sorter<'a> {
    pub fn new(order: Order, keep: usize, deadline: Option<Instant>) -> Sorter<'a> {
        Sorter {
            order,
            keep,
            rows: Vec::new(),
            full: false,
            deadline,
        }
    }

    /// Сколько памяти освободили отброшенные строки.
    fn cut(&mut self) -> Res<usize> {
        let mut order = sorted(self.rows.len(), self.deadline, |a, b| {
            self.order.compare(&self.rows[a].0, &self.rows[b].0)
        })?;
        order.truncate(self.keep);
        let kept = arrange(&mut self.rows, &order);
        let freed = self.rows.iter().map(|row| row.2).sum();
        self.rows = kept;
        Ok(freed)
    }

    /// Сохранить строку размера `size`; ответ — сколько памяти занято и освобождено.
    pub fn push(
        &mut self,
        keys: Vec<Value<'a>>,
        row: Vals<'a>,
        size: usize,
    ) -> Res<(usize, usize)> {
        if self.keep == 0 {
            return Ok((0, 0));
        }
        if self.full && self.rows.len() >= self.keep {
            let last = &self.rows[self.keep - 1];
            if self.order.compare(&keys, &last.0) != Ordering::Less {
                return Ok((0, 0));
            }
        }
        self.rows.push((keys, row, size));
        if self.keep < 100_000 && self.rows.len() >= self.keep * 2 + 1000 {
            self.full = true;
            return Ok((size, self.cut()?));
        }
        Ok((size, 0))
    }

    pub fn finish(mut self) -> Res<Vec<Vals<'a>>> {
        self.cut()?;
        Ok(self.rows.into_iter().map(|row| row.1).collect())
    }
}

/// Очередь: наименьшая строка первой, из равных — добавленная раньше.
pub struct Heap<'a> {
    order: Order,
    rows: Vec<(u64, Vals<'a>)>,
    count: u64,
    /// Без ключей это обычная очередь: сколько строк уже взято.
    taken: usize,
}

impl<'a> Heap<'a> {
    pub fn new(order: Order) -> Heap<'a> {
        Heap {
            order,
            rows: Vec::new(),
            count: 0,
            taken: 0,
        }
    }

    fn less(&self, a: usize, b: usize) -> bool {
        let (x, y) = (&self.rows[a], &self.rows[b]);
        match self.order.compare(&x.1, &y.1) {
            Ordering::Equal => x.0 < y.0,
            found => found == Ordering::Less,
        }
    }

    pub fn push(&mut self, row: Vals<'a>) {
        self.count += 1;
        self.rows.push((self.count, row));
        if self.order.rules.is_empty() {
            return;
        }
        let mut at = self.rows.len() - 1;
        while at > 0 {
            let up = (at - 1) / 2;
            if !self.less(at, up) {
                break;
            }
            self.rows.swap(at, up);
            at = up;
        }
    }

    pub fn pop(&mut self) -> Option<Vals<'a>> {
        if self.order.rules.is_empty() {
            let row = self.rows.get_mut(self.taken)?;
            let out = std::mem::take(&mut row.1);
            self.taken += 1;
            if self.taken > 1000 && self.taken * 2 > self.rows.len() {
                self.rows.drain(..self.taken);
                self.taken = 0;
            }
            return Some(out);
        }
        if self.rows.is_empty() {
            return None;
        }
        let out = self.rows.swap_remove(0);
        let mut at = 0;
        loop {
            let mut best = at;
            for child in [at * 2 + 1, at * 2 + 2] {
                if child < self.rows.len() && self.less(child, best) {
                    best = child;
                }
            }
            if best == at {
                return Some(out.1);
            }
            self.rows.swap(at, best);
            at = best;
        }
    }
}
