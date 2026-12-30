//! Разница текста модуля обычной формы 1С. Модуль лежит внутри `Form.bin`, для git это
//! двоичный файл, и построчной разницы он не даёт. Соответствует `git_tools/form_diff.rs`.

use std::collections::BTreeMap;

use crate::clock::{Clock, Meter};

/// Отрезок строк с `start` по `end`, не включая; номера с нуля.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lines {
    pub start: usize,
    pub end: usize,
}

impl Lines {
    pub fn of(start: usize, end: usize) -> Lines {
        Lines { start, end }
    }

    pub fn is_empty(&self) -> bool {
        self.start >= self.end
    }

    pub fn len(&self) -> usize {
        self.end.saturating_sub(self.start)
    }
}

/// Изменённое место: старые строки и новые.
pub type Change = (Lines, Lines);

/// Отрезок, на котором точное сравнение ещё дёшево: произведение числа строк.
const SMALL: usize = 250_000;

/// Изменённые отрезки по возрастанию. По истечении срока остаток считается изменённым
/// целиком: отвечать всё равно будет ошибка.
pub fn changed_ranges(old: &[&str], new: &[&str], clock: Clock) -> Vec<Change> {
    let mut out = Vec::new();
    let mut meter = Meter::new(clock);
    // Отрезки, которые ещё предстоит сравнить; ближайший — последний.
    let mut stack = vec![(Lines::of(0, old.len()), Lines::of(0, new.len()))];
    while let Some((mut a, mut b)) = stack.pop() {
        while !a.is_empty() && !b.is_empty() && old[a.start] == new[b.start] {
            a.start += 1;
            b.start += 1;
        }
        if a.is_empty() && b.is_empty() {
            continue;
        }
        if a.is_empty() || b.is_empty() || meter.spend(a.len() + b.len()) {
            out.push((a, b));
            continue;
        }
        let mut found = anchors(old, new, a, b);
        if found.is_empty() && a.len().saturating_mul(b.len()) <= SMALL {
            found = common(&old[a.start..a.end], &new[b.start..b.end]);
            for pair in &mut found {
                pair.0 += a.start;
                pair.1 += b.start;
            }
        }
        if found.is_empty() {
            // Хвост отбрасывается только здесь: раньше он забрал бы `КонецПроцедуры` у
            // изменённой процедуры и отдал её строки соседней.
            while !a.is_empty() && !b.is_empty() && old[a.end - 1] == new[b.end - 1] {
                a.end -= 1;
                b.end -= 1;
            }
            out.push((a, b));
            continue;
        }
        // Между опорными строками каждая часть сравнивается отдельно.
        let mut parts = Vec::with_capacity(found.len() + 1);
        for (i, j) in found {
            parts.push((Lines::of(a.start, i), Lines::of(b.start, j)));
            a.start = i + 1;
            b.start = j + 1;
        }
        parts.push((a, b));
        while let Some(part) = parts.pop() {
            stack.push(part);
        }
    }
    out
}

/// Наибольшая общая последовательность строк. Нужна там, где все строки повторяются
/// (`КонецПроцедуры`, пустые): иначе изменение строки и новая процедура за ней слились бы.
fn common(old: &[&str], new: &[&str]) -> Vec<(usize, usize)> {
    let width = new.len() + 1;
    let mut length = vec![0u32; (old.len() + 1) * width];
    let mut i = old.len();
    while i > 0 {
        i -= 1;
        let mut j = new.len();
        while j > 0 {
            j -= 1;
            length[i * width + j] = if old[i] == new[j] {
                length[(i + 1) * width + j + 1] + 1
            } else {
                length[(i + 1) * width + j].max(length[i * width + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < old.len() && j < new.len() {
        if old[i] == new[j] {
            out.push((i, j));
            i += 1;
            j += 1;
        } else if length[(i + 1) * width + j] >= length[i * width + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// Строки, встреченные в отрезке один раз: строка → номер. `None` — повторяется.
fn once<'a>(lines: &[&'a str], range: Lines) -> BTreeMap<&'a str, Option<usize>> {
    let mut out: BTreeMap<&'a str, Option<usize>> = BTreeMap::new();
    let mut at = range.start;
    while at < range.end {
        let line = lines[at];
        let seen = if out.contains_key(line) {
            None
        } else {
            Some(at)
        };
        out.insert(line, seen);
        at += 1;
    }
    out
}

/// Строки, которые встречаются по одному разу с обеих сторон, — самая длинная цепочка,
/// где порядок одинаков.
fn anchors(old: &[&str], new: &[&str], a: Lines, b: Lines) -> Vec<(usize, usize)> {
    let right = once(new, b);
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for (line, i) in once(old, a) {
        if let (Some(i), Some(Some(j))) = (i, right.get(line)) {
            pairs.push((i, *j));
        }
    }
    pairs.sort();
    // Наибольшая возрастающая последовательность по номеру справа: `tails[n]` — последняя
    // пара лучшей цепочки длины `n + 1`.
    let mut tails: Vec<usize> = Vec::new();
    let mut previous: Vec<Option<usize>> = vec![None; pairs.len()];
    for (k, pair) in pairs.iter().enumerate() {
        let (mut low, mut high) = (0, tails.len());
        while low < high {
            let middle = (low + high) / 2;
            if pairs[tails[middle]].1 < pair.1 {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        if low > 0 {
            previous[k] = Some(tails[low - 1]);
        }
        if low == tails.len() {
            tails.push(k);
        } else {
            tails[low] = k;
        }
    }
    let mut chain = Vec::new();
    let mut at = tails.last().copied();
    while let Some(k) = at {
        chain.push(pairs[k]);
        at = previous[k];
    }
    chain.reverse();
    chain
}

fn push(out: &mut String, mark: char, text: &str) {
    out.push(mark);
    out.push_str(text);
    out.push('\n');
}

/// Номер первой строки куска; у пустой стороны — номер строки перед ним.
fn shown_start(at: usize, count: usize) -> usize {
    if count == 0 { at } else { at + 1 }
}

/// Разница в виде `diff -U<context>` без заголовка файлов: текст, добавлено, удалено.
pub fn unified(old: &str, new: &str, context: usize, clock: Clock) -> (String, usize, usize) {
    let old: Vec<&str> = old.lines().collect();
    let new: Vec<&str> = new.lines().collect();
    let ranges = changed_ranges(&old, &new, clock);
    let mut out = String::new();
    let (mut added, mut deleted) = (0, 0);
    let mut from = 0;
    while from < ranges.len() {
        // Соседние отрезки, чей контекст смыкается, идут одним куском.
        let mut to = from;
        while to + 1 < ranges.len()
            && ranges[to + 1].0.start - ranges[to].0.end <= context.saturating_mul(2)
        {
            to += 1;
        }
        let (first, last) = (ranges[from], ranges[to]);
        let lead = context.min(first.0.start);
        let tail = context.min(old.len() - last.0.end);
        let (a0, b0) = (first.0.start - lead, first.1.start - lead);
        let (a_len, b_len) = (last.0.end + tail - a0, last.1.end + tail - b0);
        out.push_str(
            format!(
                "@@ -{},{a_len} +{},{b_len} @@\n",
                shown_start(a0, a_len),
                shown_start(b0, b_len)
            )
            .as_str(),
        );
        let mut at = a0;
        for (gone, came) in &ranges[from..=to] {
            for text in &old[at..gone.start] {
                push(&mut out, ' ', text);
            }
            for text in &old[gone.start..gone.end] {
                push(&mut out, '-', text);
            }
            for text in &new[came.start..came.end] {
                push(&mut out, '+', text);
            }
            deleted += gone.len();
            added += came.len();
            at = gone.end;
        }
        for text in &old[at..at + tail] {
            push(&mut out, ' ', text);
        }
        from = to + 1;
    }
    (out, added, deleted)
}
