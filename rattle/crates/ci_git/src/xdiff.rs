//! Сравнение текстов по строкам с тем же результатом, что у `git diff`.
//!
//! Кратчайших правок обычно несколько; какую выберет git, решают порядок обхода,
//! эвристики для больших файлов и сдвиг групп. Поэтому всё это повторено.

use std::collections::BTreeMap;

use crate::clock::{Clock, Meter};

/// Сколько строк обеих сторон сравнивать: каждая занимает около ста байт памяти, и
/// файл из одних переводов строк занял бы в сто раз больше своего размера.
pub const MAX_LINES: usize = 20_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Algorithm {
    Myers,
    Minimal,
    Patience,
    Histogram,
}

impl Algorithm {
    pub fn from_name(name: &str) -> Option<Algorithm> {
        match name.to_ascii_lowercase().as_str() {
            "myers" | "default" => Some(Algorithm::Myers),
            "minimal" => Some(Algorithm::Minimal),
            "patience" => Some(Algorithm::Patience),
            "histogram" => Some(Algorithm::Histogram),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    pub algorithm: Algorithm,
    /// Сдвигать группы к границам блоков по отступам.
    pub indent: bool,
    /// Строк контекста вокруг правки.
    pub context: usize,
    /// На сколько строк дальше склеивать соседние hunk.
    pub between: usize,
    /// Пустая строка контекста печатается без пробела.
    pub bare_blank: bool,
    /// После этого срока сравнение обрывается: правок в ответе нет.
    pub clock: Clock,
}

/// Правка: строки `at1..at1+len1` заменены строками `at2..at2+len2`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub at1: usize,
    pub len1: usize,
    pub at2: usize,
    pub len2: usize,
}

/// Одна сторона сравнения.
struct Side<'a> {
    text: &'a [u8],
    /// Начала строк и конец последней.
    starts: Vec<usize>,
    /// Номер класса: у одинаковых строк он общий.
    class: Vec<u32>,
    /// Изменена ли строка `i` — в `changed[i + 1]`; по краям запас.
    changed: Vec<bool>,
}

impl<'a> Side<'a> {
    fn new(text: &'a [u8]) -> Side<'a> {
        let mut starts = vec![0];
        for index in 0..text.len() {
            if text[index] == b'\n' && index + 1 < text.len() {
                starts.push(index + 1);
            }
        }
        if !text.is_empty() {
            starts.push(text.len());
        }
        let count = starts.len() - 1;
        Side {
            text,
            starts,
            class: Vec::new(),
            changed: vec![false; count + 2],
        }
    }

    fn count(&self) -> usize {
        self.starts.len() - 1
    }

    fn line(&self, index: usize) -> &'a [u8] {
        &self.text[self.starts[index]..self.starts[index + 1]]
    }
}

/// Присвоить строкам номера классов.
fn classify<'a>(one: &mut Side<'a>, two: &mut Side<'a>, meter: &mut Meter) {
    let mut known: BTreeMap<&[u8], u32> = BTreeMap::new();
    for side in [one, two] {
        for index in 0..side.count() {
            let next = known.len() as u32;
            // После срока строки не сравниваются: класс нужен только для порядка в массивах.
            let class = if meter.spend(side.line(index).len() + 16) {
                0
            } else {
                *known.entry(side.line(index)).or_insert(next)
            };
            side.class.push(class);
        }
    }
}

/// Отбросить общий хвост крупными блоками: так git делает без контекста.
fn trim_tail<'a>(one: &'a [u8], two: &'a [u8]) -> (&'a [u8], &'a [u8]) {
    let smaller = one.len().min(two.len());
    let mut trimmed = 0;
    while trimmed + 1024 <= smaller {
        let first = &one[one.len() - trimmed - 1024..one.len() - trimmed];
        let second = &two[two.len() - trimmed - 1024..two.len() - trimmed];
        if first != second {
            break;
        }
        trimmed += 1024;
    }
    let mut kept = 0;
    while kept < trimmed {
        kept += 1;
        if one[one.len() - trimmed + kept - 1] == b'\n' {
            break;
        }
    }
    let cut = trimmed - kept;
    (&one[..one.len() - cut], &two[..two.len() - cut])
}

/// Грубый корень: степень двойки.
fn rough_root(value: usize) -> usize {
    let mut rest = value;
    let mut out = 1;
    while rest > 0 {
        out <<= 1;
        rest >>= 2;
    }
    out
}

/// Окно, в котором ищутся соседи строки со многими совпадениями.
const NEAR: usize = 100;

/// Выбросить строку со многими совпадениями, если вокруг неё в основном строки
/// без пары.
fn is_noise(kinds: &[u8], at: usize, first: usize, last: usize) -> bool {
    let low = if at - first > NEAR { at - NEAR } else { first };
    let high = if last - at > NEAR { at + NEAR } else { last };
    let mut before = (0usize, 1usize);
    let mut index = at;
    while index > low {
        index -= 1;
        match kinds[index] {
            0 => before.0 += 1,
            2 => before.1 += 1,
            _ => break,
        }
    }
    if before.0 == 0 {
        return false;
    }
    let mut after = (0usize, 1usize);
    let mut index = at + 1;
    while index <= high {
        match kinds[index] {
            0 => after.0 += 1,
            2 => after.1 += 1,
            _ => break,
        }
        index += 1;
    }
    if after.0 == 0 {
        return false;
    }
    let single = before.0 + after.0;
    let many = before.1 + after.1;
    many * 4 < many + single
}

/// Оставить строки, которые стоит сравнивать; остальные сразу считать правкой.
fn keep_useful(
    lines: &[u32],
    first: usize,
    end: usize,
    pairs: &BTreeMap<u32, (usize, usize)>,
    second: bool,
    marks: &mut [bool],
    meter: &mut Meter,
) -> Vec<usize> {
    let mut kept = Vec::new();
    if first >= end {
        return kept;
    }
    let limit = rough_root(lines.len()).min(1024);
    let mut kinds = vec![0u8; lines.len()];
    for index in first..end {
        let pair = match pairs.get(&lines[index]) {
            Some(pair) => *pair,
            None => (0, 0),
        };
        let count = if second { pair.0 } else { pair.1 };
        kinds[index] = if count == 0 {
            0
        } else if count >= limit {
            2
        } else {
            1
        };
    }
    for index in first..end {
        if kinds[index] == 2 && meter.spend(NEAR) {
            break;
        }
        if kinds[index] == 1 || (kinds[index] == 2 && !is_noise(&kinds, index, first, end - 1)) {
            kept.push(index);
        } else {
            marks[index] = true;
        }
    }
    kept
}

/// Прямоугольник, в котором ищется путь: строки обеих сторон.
#[derive(Clone, Copy)]
struct Area {
    from1: i64,
    to1: i64,
    from2: i64,
    to2: i64,
    /// Искать точно, без сокращений перебора.
    exact: bool,
}

const LONG_RUN: i64 = 20;
const HEURISTIC_FROM: i64 = 256;
const FAR: i64 = i64::MAX;

/// Поиск средней точки пути с двух сторон.
struct Search<'a> {
    one: &'a [u32],
    two: &'a [u32],
    forward: Vec<i64>,
    backward: Vec<i64>,
    /// Диагональ 0 лежит по этому номеру.
    shift: i64,
    limit: i64,
}

/// Точка раздела и нужен ли точный поиск в каждой из частей.
struct Split {
    at1: i64,
    at2: i64,
    exact_low: bool,
    exact_high: bool,
}

impl<'a> Search<'a> {
    fn fwd(&self, diagonal: i64) -> i64 {
        self.forward[(diagonal + self.shift) as usize]
    }

    fn bwd(&self, diagonal: i64) -> i64 {
        self.backward[(diagonal + self.shift) as usize]
    }

    fn set_fwd(&mut self, diagonal: i64, value: i64) {
        self.forward[(diagonal + self.shift) as usize] = value;
    }

    fn set_bwd(&mut self, diagonal: i64, value: i64) {
        self.backward[(diagonal + self.shift) as usize] = value;
    }

    fn same(&self, at1: i64, at2: i64) -> bool {
        self.one[at1 as usize] == self.two[at2 as usize]
    }

    /// `None` — вышел срок.
    fn split(&mut self, area: &Area, meter: &mut Meter) -> Option<Split> {
        let low = area.from1 - area.to2;
        let high = area.to1 - area.from2;
        let mid1 = area.from1 - area.from2;
        let mid2 = area.to1 - area.to2;
        let odd = (mid1 - mid2) & 1 != 0;
        let (mut min1, mut max1, mut min2, mut max2) = (mid1, mid1, mid2, mid2);
        self.set_fwd(mid1, area.from1);
        self.set_bwd(mid2, area.to1);
        let mut cost = 0;
        loop {
            cost += 1;
            let mut work = 0;
            let mut long_run = false;
            // За границами прямоугольника диапазон диагоналей сужается, а не растёт.
            if min1 > low {
                min1 -= 1;
                self.set_fwd(min1 - 1, -1);
            } else {
                min1 += 1;
            }
            if max1 < high {
                max1 += 1;
                self.set_fwd(max1 + 1, -1);
            } else {
                max1 -= 1;
            }
            let mut diagonal = max1;
            while diagonal >= min1 {
                let (below, above) = (self.fwd(diagonal - 1), self.fwd(diagonal + 1));
                let mut at1 = if below >= above { below + 1 } else { above };
                let start = at1;
                let mut at2 = at1 - diagonal;
                while at1 < area.to1 && at2 < area.to2 && self.same(at1, at2) {
                    at1 += 1;
                    at2 += 1;
                }
                long_run |= at1 - start > LONG_RUN;
                work += at1 - start + 1;
                self.set_fwd(diagonal, at1);
                if odd && min2 <= diagonal && diagonal <= max2 && self.bwd(diagonal) <= at1 {
                    return Some(Split {
                        at1,
                        at2,
                        exact_low: true,
                        exact_high: true,
                    });
                }
                diagonal -= 2;
            }
            if min2 > low {
                min2 -= 1;
                self.set_bwd(min2 - 1, FAR);
            } else {
                min2 += 1;
            }
            if max2 < high {
                max2 += 1;
                self.set_bwd(max2 + 1, FAR);
            } else {
                max2 -= 1;
            }
            let mut diagonal = max2;
            while diagonal >= min2 {
                let (below, above) = (self.bwd(diagonal - 1), self.bwd(diagonal + 1));
                let mut at1 = if below < above { below } else { above - 1 };
                let start = at1;
                let mut at2 = at1 - diagonal;
                while at1 > area.from1 && at2 > area.from2 && self.same(at1 - 1, at2 - 1) {
                    at1 -= 1;
                    at2 -= 1;
                }
                long_run |= start - at1 > LONG_RUN;
                work += start - at1 + 1;
                self.set_bwd(diagonal, at1);
                if !odd && min1 <= diagonal && diagonal <= max1 && at1 <= self.fwd(diagonal) {
                    return Some(Split {
                        at1,
                        at2,
                        exact_low: true,
                        exact_high: true,
                    });
                }
                diagonal -= 2;
            }
            if meter.spend(work as usize) {
                return None;
            }
            if area.exact {
                continue;
            }
            if long_run && cost > HEURISTIC_FROM {
                let split = self.promising(area, cost, (min1, max1), (min2, max2));
                if split.is_some() {
                    return split;
                }
            }
            if cost >= self.limit {
                return Some(self.furthest(area, (min1, max1), (min2, max2)));
            }
        }
    }

    /// Диагональ, которая ушла далеко и кончается длинным совпадением.
    fn promising(
        &self,
        area: &Area,
        cost: i64,
        front: (i64, i64),
        back: (i64, i64),
    ) -> Option<Split> {
        let middle = area.from1 - area.from2;
        let mut best = 0;
        let mut split = None;
        let mut diagonal = front.1;
        while diagonal >= front.0 {
            let at1 = self.fwd(diagonal);
            let at2 = at1 - diagonal;
            let value = (at1 - area.from1) + (at2 - area.from2) - (diagonal - middle).abs();
            if value > 4 * cost
                && value > best
                && area.from1 + LONG_RUN <= at1
                && at1 < area.to1
                && area.from2 + LONG_RUN <= at2
                && at2 < area.to2
                && (1..=LONG_RUN).all(|step: i64| self.same(at1 - step, at2 - step))
            {
                best = value;
                split = Some(Split {
                    at1,
                    at2,
                    exact_low: true,
                    exact_high: false,
                });
            }
            diagonal -= 2;
        }
        if split.is_some() {
            return split;
        }
        let middle = area.to1 - area.to2;
        let mut diagonal = back.1;
        while diagonal >= back.0 {
            let at1 = self.bwd(diagonal);
            let at2 = at1 - diagonal;
            let value = (area.to1 - at1) + (area.to2 - at2) - (diagonal - middle).abs();
            if value > 4 * cost
                && value > best
                && area.from1 < at1
                && at1 <= area.to1 - LONG_RUN
                && area.from2 < at2
                && at2 <= area.to2 - LONG_RUN
                && (0..LONG_RUN).all(|step: i64| self.same(at1 + step, at2 + step))
            {
                best = value;
                split = Some(Split {
                    at1,
                    at2,
                    exact_low: false,
                    exact_high: true,
                });
            }
            diagonal -= 2;
        }
        split
    }

    /// Перебор слишком дорог: взять точку, до которой дошли дальше всего.
    fn furthest(&self, area: &Area, front: (i64, i64), back: (i64, i64)) -> Split {
        let (mut far, mut far1) = (-1, -1);
        let mut diagonal = front.1;
        while diagonal >= front.0 {
            let mut at1 = self.fwd(diagonal).min(area.to1);
            let mut at2 = at1 - diagonal;
            if area.to2 < at2 {
                at1 = area.to2 + diagonal;
                at2 = area.to2;
            }
            if far < at1 + at2 {
                far = at1 + at2;
                far1 = at1;
            }
            diagonal -= 2;
        }
        let (mut near, mut near1) = (FAR, FAR);
        let mut diagonal = back.1;
        while diagonal >= back.0 {
            let mut at1 = self.bwd(diagonal).max(area.from1);
            let mut at2 = at1 - diagonal;
            if at2 < area.from2 {
                at1 = area.from2 + diagonal;
                at2 = area.from2;
            }
            if at1 + at2 < near {
                near = at1 + at2;
                near1 = at1;
            }
            diagonal -= 2;
        }
        if (area.to1 + area.to2) - near < far - (area.from1 + area.from2) {
            Split {
                at1: far1,
                at2: far - far1,
                exact_low: true,
                exact_high: false,
            }
        } else {
            Split {
                at1: near1,
                at2: near - near1,
                exact_low: false,
                exact_high: true,
            }
        }
    }
}

/// Алгоритм Майерса. Возвращает отметки изменённых строк обеих сторон.
fn classic(one: &[u32], two: &[u32], minimal: bool, meter: &mut Meter) -> (Vec<bool>, Vec<bool>) {
    let mut marks1 = vec![false; one.len()];
    let mut marks2 = vec![false; two.len()];
    let mut pairs: BTreeMap<u32, (usize, usize)> = BTreeMap::new();
    for class in one.iter() {
        pairs.entry(*class).or_insert((0, 0)).0 += 1;
    }
    for class in two.iter() {
        pairs.entry(*class).or_insert((0, 0)).1 += 1;
    }
    let mut first = 0;
    while first < one.len() && first < two.len() && one[first] == two[first] {
        first += 1;
    }
    let (mut end1, mut end2) = (one.len(), two.len());
    while end1 > first && end2 > first && one[end1 - 1] == two[end2 - 1] {
        end1 -= 1;
        end2 -= 1;
    }
    let kept1 = keep_useful(one, first, end1, &pairs, false, &mut marks1, meter);
    let kept2 = keep_useful(two, first, end2, &pairs, true, &mut marks2, meter);
    let lines1: Vec<u32> = kept1.iter().map(|index: &usize| one[*index]).collect();
    let lines2: Vec<u32> = kept2.iter().map(|index: &usize| two[*index]).collect();
    let diagonals = lines1.len() + lines2.len() + 3;
    let mut search = Search {
        one: &lines1,
        two: &lines2,
        forward: vec![0; diagonals + 1],
        backward: vec![0; diagonals + 1],
        shift: lines2.len() as i64 + 1,
        limit: rough_root(diagonals).max(256) as i64,
    };
    let whole = Area {
        from1: 0,
        to1: lines1.len() as i64,
        from2: 0,
        to2: lines2.len() as i64,
        exact: minimal,
    };
    let mut stack = vec![whole];
    while let Some(mut area) = stack.pop() {
        while area.from1 < area.to1 && area.from2 < area.to2 && search.same(area.from1, area.from2)
        {
            area.from1 += 1;
            area.from2 += 1;
        }
        while area.from1 < area.to1
            && area.from2 < area.to2
            && search.same(area.to1 - 1, area.to2 - 1)
        {
            area.to1 -= 1;
            area.to2 -= 1;
        }
        if area.from1 == area.to1 {
            for index in area.from2..area.to2 {
                marks2[kept2[index as usize]] = true;
            }
        } else if area.from2 == area.to2 {
            for index in area.from1..area.to1 {
                marks1[kept1[index as usize]] = true;
            }
        } else {
            let split = match search.split(&area, meter) {
                Some(split) => split,
                None => break,
            };
            stack.push(Area {
                to1: split.at1,
                to2: split.at2,
                exact: split.exact_low,
                ..area
            });
            stack.push(Area {
                from1: split.at1,
                from2: split.at2,
                exact: split.exact_high,
                ..area
            });
        }
    }
    (marks1, marks2)
}

/// Пара участков; номера строк с нуля, конец не входит.
#[derive(Clone, Copy)]
struct Region {
    from1: usize,
    to1: usize,
    from2: usize,
    to2: usize,
}

/// Участок, который ещё предстоит сравнить другим алгоритмом.
struct Marks<'a> {
    one: &'a [u32],
    two: &'a [u32],
    marks1: Vec<bool>,
    marks2: Vec<bool>,
}

impl<'a> Marks<'a> {
    fn all(&mut self, region: &Region) {
        for index in region.from1..region.to1 {
            self.marks1[index] = true;
        }
        for index in region.from2..region.to2 {
            self.marks2[index] = true;
        }
    }

    fn classic(&mut self, region: &Region, meter: &mut Meter) {
        let (one, two) = classic(
            &self.one[region.from1..region.to1],
            &self.two[region.from2..region.to2],
            false,
            meter,
        );
        for index in 0..one.len() {
            self.marks1[region.from1 + index] = one[index];
        }
        for index in 0..two.len() {
            self.marks2[region.from2 + index] = two[index];
        }
    }
}

/// Patience: опереться на строки, которые на обеих сторонах встречаются один раз.
fn patience(work: &mut Marks, meter: &mut Meter) {
    let whole = Region {
        from1: 0,
        to1: work.one.len(),
        from2: 0,
        to2: work.two.len(),
    };
    let mut stack = vec![whole];
    while let Some(region) = stack.pop() {
        if region.from1 == region.to1 || region.from2 == region.to2 {
            work.all(&region);
            continue;
        }
        if meter.spend((region.to1 - region.from1) + (region.to2 - region.from2)) {
            return;
        }
        // Класс → место на первой стороне, место на второй и число повторов.
        let mut seen: BTreeMap<u32, (usize, Option<usize>, bool)> = BTreeMap::new();
        for index in region.from1..region.to1 {
            match seen.get_mut(&work.one[index]) {
                Some(entry) => entry.2 = true,
                None => {
                    seen.insert(work.one[index], (index, None, false));
                }
            }
        }
        let mut matched = false;
        for index in region.from2..region.to2 {
            if let Some(entry) = seen.get_mut(&work.two[index]) {
                matched = true;
                if entry.1.is_some() {
                    entry.2 = true;
                } else {
                    entry.1 = Some(index);
                }
            }
        }
        if !matched {
            work.all(&region);
            continue;
        }
        let mut unique: Vec<(usize, usize)> = Vec::new();
        for entry in seen.values() {
            if let (at1, Some(at2), false) = entry {
                unique.push((*at1, *at2));
            }
        }
        unique.sort();
        let chain = longest_chain(&unique);
        if chain.is_empty() {
            work.classic(&region, meter);
            continue;
        }
        walk_chain(work, &region, &chain, &mut stack);
    }
}

/// Самая длинная последовательность пар, растущая на обеих сторонах.
fn longest_chain(pairs: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut tails: Vec<usize> = Vec::new();
    let mut previous: Vec<Option<usize>> = Vec::new();
    for index in 0..pairs.len() {
        let place = tails.partition_point(|tail: &usize| pairs[*tail].1 <= pairs[index].1);
        previous.push(if place == 0 {
            None
        } else {
            Some(tails[place - 1])
        });
        if place == tails.len() {
            tails.push(index);
        } else {
            tails[place] = index;
        }
    }
    let mut out = Vec::new();
    let mut current = tails.last().copied();
    while let Some(index) = current {
        out.push(pairs[index]);
        current = previous[index];
    }
    out.reverse();
    out
}

fn walk_chain(
    work: &mut Marks,
    region: &Region,
    chain: &[(usize, usize)],
    stack: &mut Vec<Region>,
) {
    let (mut at1, mut at2) = (region.from1, region.from2);
    let mut index = 0;
    loop {
        let (mut next1, mut next2) = (region.to1, region.to2);
        if index < chain.len() {
            next1 = chain[index].0;
            next2 = chain[index].1;
            while next1 > at1 && next2 > at2 && work.one[next1 - 1] == work.two[next2 - 1] {
                next1 -= 1;
                next2 -= 1;
            }
        }
        while at1 < next1 && at2 < next2 && work.one[at1] == work.two[at2] {
            at1 += 1;
            at2 += 1;
        }
        if next1 > at1 || next2 > at2 {
            stack.push(Region {
                from1: at1,
                to1: next1,
                from2: at2,
                to2: next2,
            });
        }
        if index >= chain.len() {
            return;
        }
        while index + 1 < chain.len()
            && chain[index + 1].0 == chain[index].0 + 1
            && chain[index + 1].1 == chain[index].1 + 1
        {
            index += 1;
        }
        at1 = chain[index].0 + 1;
        at2 = chain[index].1 + 1;
        index += 1;
    }
}

/// Histogram: делить по самому длинному совпадению из самых редких строк.
fn histogram(work: &mut Marks, meter: &mut Meter) {
    let whole = Region {
        from1: 0,
        to1: work.one.len(),
        from2: 0,
        to2: work.two.len(),
    };
    let mut stack = vec![whole];
    while let Some(region) = stack.pop() {
        if region.from1 == region.to1 || region.from2 == region.to2 {
            work.all(&region);
            continue;
        }
        if meter.spend((region.to1 - region.from1) + (region.to2 - region.from2)) {
            return;
        }
        match rarest_run(work.one, work.two, &region, meter) {
            Rarest::None => work.all(&region),
            Rarest::TooCommon => work.classic(&region, meter),
            Rarest::Run(run) => {
                stack.push(Region {
                    to1: run.from1,
                    to2: run.from2,
                    ..region
                });
                stack.push(Region {
                    from1: run.to1,
                    from2: run.to2,
                    ..region
                });
            }
        }
    }
}

enum Rarest {
    None,
    TooCommon,
    Run(Region),
}

const MOST_REPEATS: usize = 64;

fn rarest_run(one: &[u32], two: &[u32], region: &Region, meter: &mut Meter) -> Rarest {
    // Места каждого класса на первой стороне, по возрастанию.
    let mut places: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for index in region.from1..region.to1 {
        places.entry(one[index]).or_default().push(index);
    }
    let count = |index: usize| match places.get(&one[index]) {
        Some(list) => list.len(),
        None => 0,
    };
    let mut best = Region {
        from1: 0,
        to1: 0,
        from2: 0,
        to2: 0,
    };
    let mut found = false;
    let mut fewest = MOST_REPEATS + 1;
    let mut common = false;
    let mut at = region.from2;
    while at < region.to2 {
        let mut next = at + 1;
        if let Some(list) = places.get(&two[at]) {
            common = true;
            if list.len() <= fewest {
                let mut number = 0;
                while number < list.len() {
                    let (mut from1, mut from2) = (list[number], at);
                    let (mut to1, mut to2) = (from1 + 1, at + 1);
                    let mut repeats = list.len();
                    while from1 > region.from1
                        && from2 > region.from2
                        && one[from1 - 1] == two[from2 - 1]
                    {
                        from1 -= 1;
                        from2 -= 1;
                        if repeats > 1 {
                            repeats = repeats.min(count(from1));
                        }
                    }
                    while to1 < region.to1 && to2 < region.to2 && one[to1] == two[to2] {
                        if repeats > 1 {
                            repeats = repeats.min(count(to1));
                        }
                        to1 += 1;
                        to2 += 1;
                    }
                    if meter.spend(to1 - from1) {
                        return Rarest::None;
                    }
                    next = next.max(to2);
                    let longest = if found { best.to1 - best.from1 - 1 } else { 0 };
                    if longest < to1 - from1 - 1 || repeats < fewest {
                        best = Region {
                            from1,
                            to1,
                            from2,
                            to2,
                        };
                        found = true;
                        fewest = repeats;
                    }
                    number += 1;
                    while number < list.len() && list[number] < to1 {
                        number += 1;
                    }
                }
            }
        }
        at = next;
    }
    if common && fewest > MOST_REPEATS {
        return Rarest::TooCommon;
    }
    if found {
        Rarest::Run(best)
    } else {
        Rarest::None
    }
}

/// Группа изменённых строк (возможно, пустая) перед неизменной строкой `end`.
#[derive(Clone, Copy)]
struct Group {
    start: usize,
    end: usize,
}

impl<'a> Side<'a> {
    fn is_changed(&self, index: usize) -> bool {
        self.changed[index + 1]
    }

    fn first_group(&self) -> Group {
        let mut group = Group { start: 0, end: 0 };
        while self.is_changed(group.end) {
            group.end += 1;
        }
        group
    }

    fn next_group(&self, group: &mut Group) -> bool {
        if group.end == self.count() {
            return false;
        }
        group.start = group.end + 1;
        group.end = group.start;
        while self.is_changed(group.end) {
            group.end += 1;
        }
        true
    }

    fn previous_group(&self, group: &mut Group) -> bool {
        if group.start == 0 {
            return false;
        }
        group.end = group.start - 1;
        group.start = group.end;
        while self.changed[group.start] {
            group.start -= 1;
        }
        true
    }

    fn slide_down(&mut self, group: &mut Group) -> bool {
        if group.end >= self.count() || self.class[group.start] != self.class[group.end] {
            return false;
        }
        self.changed[group.start + 1] = false;
        self.changed[group.end + 1] = true;
        group.start += 1;
        group.end += 1;
        while self.is_changed(group.end) {
            group.end += 1;
        }
        true
    }

    fn slide_up(&mut self, group: &mut Group) -> bool {
        if group.start == 0 || self.class[group.start - 1] != self.class[group.end - 1] {
            return false;
        }
        group.start -= 1;
        group.end -= 1;
        self.changed[group.start + 1] = true;
        self.changed[group.end + 1] = false;
        while self.changed[group.start] {
            group.start -= 1;
        }
        true
    }

    /// Отступ строки в позициях; -1 — в строке только пробелы.
    fn indent(&self, index: usize, meter: &mut Meter) -> i64 {
        // Строка бывает из одних возвратов каретки, и тогда просматривается вся.
        if meter.spend(self.line(index).len() / 64 + 1) {
            return -1;
        }
        let mut out = 0;
        for byte in self.line(index).iter() {
            match byte {
                b' ' => out += 1,
                b'\t' => out += 8 - out % 8,
                b'\n' | b'\r' => {}
                _ => return out,
            }
            if out >= 200 {
                return 200;
            }
        }
        -1
    }

    /// Насколько плохо резать текст перед строкой `at`: отступ и штраф.
    fn split_score(&self, at: usize, meter: &mut Meter) -> (i64, i64) {
        const MOST_BLANKS: i64 = 20;
        let indent = if at >= self.count() {
            -1
        } else {
            self.indent(at, meter)
        };
        let mut penalty = 0;
        let mut blanks_before = 0;
        let mut indent_before = -1;
        for index in (0..at).rev() {
            indent_before = self.indent(index, meter);
            if indent_before != -1 {
                break;
            }
            blanks_before += 1;
            if blanks_before == MOST_BLANKS {
                indent_before = 0;
                break;
            }
        }
        let mut blanks_after = 0;
        let mut indent_after = -1;
        for index in at + 1..self.count() {
            indent_after = self.indent(index, meter);
            if indent_after != -1 {
                break;
            }
            blanks_after += 1;
            if blanks_after == MOST_BLANKS {
                indent_after = 0;
                break;
            }
        }
        if indent_before == -1 && blanks_before == 0 {
            penalty += 1;
        }
        if at >= self.count() {
            penalty += 21;
        }
        let after = if indent == -1 { 1 + blanks_after } else { 0 };
        let blanks = blanks_before + after;
        penalty += -30 * blanks + 6 * after;
        let level = if indent != -1 { indent } else { indent_after };
        if level != -1 && indent_before != -1 && level != indent_before {
            penalty += match (level > indent_before, indent_after > level, blanks != 0) {
                (true, _, true) => 10,
                (true, _, false) => -4,
                (false, true, true) => 17,
                (false, true, false) => 24,
                (false, false, true) => 17,
                (false, false, false) => 23,
            };
        }
        (level, penalty)
    }

    /// Сдвиг группы, при котором границы правки попадают на границы блоков.
    fn best_end(&self, group: &Group, highest: usize, size: usize, meter: &mut Meter) -> usize {
        const MOST_SHIFT: usize = 100;
        let mut shift = highest;
        shift = shift.max(group.end.saturating_sub(size + 1));
        shift = shift.max(group.end.saturating_sub(MOST_SHIFT));
        let mut best = shift;
        let mut best_score = (0, 0);
        let mut first = true;
        while shift <= group.end {
            if meter.is_over() {
                break;
            }
            let below = self.split_score(shift, meter);
            let above = self.split_score(shift - size, meter);
            let score = (below.0 + above.0, below.1 + above.1);
            let compare = 60 * (score.0 - best_score.0).signum() + (score.1 - best_score.1);
            if first || compare <= 0 {
                best_score = score;
                best = shift;
                first = false;
            }
            shift += 1;
        }
        best
    }
}

/// Сдвинуть группы так, чтобы они совпали с другой стороной или с границами блоков.
fn compact(side: &mut Side, other: &Side, indent: bool, meter: &mut Meter) {
    let mut group = side.first_group();
    let mut mate = other.first_group();
    loop {
        if group.end != group.start {
            let mut size;
            let mut highest;
            let mut aligned;
            loop {
                size = group.end - group.start;
                aligned = false;
                let lowest = group.end;
                while side.slide_up(&mut group) {
                    other.previous_group(&mut mate);
                }
                highest = group.end;
                if mate.end > mate.start {
                    aligned = true;
                }
                if meter.spend(lowest - highest + 1) {
                    return;
                }
                while side.slide_down(&mut group) {
                    other.next_group(&mut mate);
                    if mate.end > mate.start {
                        aligned = true;
                    }
                }
                if meter.spend(group.end - highest + 1) {
                    return;
                }
                if size == group.end - group.start {
                    break;
                }
            }
            if group.end != highest {
                if aligned {
                    while mate.end == mate.start {
                        if !side.slide_up(&mut group) || !other.previous_group(&mut mate) {
                            break;
                        }
                    }
                } else if indent {
                    let best = side.best_end(&group, highest, size, meter);
                    while group.end > best {
                        if !side.slide_up(&mut group) || !other.previous_group(&mut mate) {
                            break;
                        }
                    }
                }
            }
        }
        if !side.next_group(&mut group) || !other.next_group(&mut mate) {
            return;
        }
    }
}

fn compare<'a>(one: &'a [u8], two: &'a [u8], options: &Options) -> (Side<'a>, Side<'a>) {
    let (one, two) = if options.context == 0 {
        trim_tail(one, two)
    } else {
        (one, two)
    };
    let mut side1 = Side::new(one);
    let mut side2 = Side::new(two);
    let mut meter = Meter::new(options.clock);
    let meter = &mut meter;
    classify(&mut side1, &mut side2, meter);
    let (marks1, marks2) = match options.algorithm {
        Algorithm::Myers => classic(&side1.class, &side2.class, false, meter),
        Algorithm::Minimal => classic(&side1.class, &side2.class, true, meter),
        Algorithm::Patience | Algorithm::Histogram => {
            let mut work = Marks {
                one: &side1.class,
                two: &side2.class,
                marks1: vec![false; side1.count()],
                marks2: vec![false; side2.count()],
            };
            if options.algorithm == Algorithm::Patience {
                patience(&mut work, meter);
            } else {
                histogram(&mut work, meter);
            }
            (work.marks1, work.marks2)
        }
    };
    if meter.is_over() {
        return (side1, side2);
    }
    side1.changed[1..marks1.len() + 1].copy_from_slice(&marks1);
    side2.changed[1..marks2.len() + 1].copy_from_slice(&marks2);
    compact(&mut side1, &side2, options.indent, meter);
    compact(&mut side2, &side1, options.indent, meter);
    (side1, side2)
}

fn collect(one: &Side, two: &Side) -> Vec<Change> {
    let mut out = Vec::new();
    let (mut at1, mut at2) = (0, 0);
    loop {
        let (start1, start2) = (at1, at2);
        while one.is_changed(at1) {
            at1 += 1;
        }
        while two.is_changed(at2) {
            at2 += 1;
        }
        if at1 > start1 || at2 > start2 {
            let (len1, len2) = (at1 - start1, at2 - start2);
            out.push(Change {
                at1: start1,
                len1,
                at2: start2,
                len2,
            });
        }
        if at1 >= one.count() || at2 >= two.count() {
            return out;
        }
        at1 += 1;
        at2 += 1;
    }
}

/// Правки, превращающие первый текст во второй.
pub fn changes(one: &[u8], two: &[u8], options: &Options) -> Vec<Change> {
    let (side1, side2) = compare(one, two, options);
    collect(&side1, &side2)
}

/// Сколько строк добавлено и удалено.
pub fn count(one: &[u8], two: &[u8], options: &Options) -> (usize, usize) {
    let (mut added, mut deleted) = (0, 0);
    for change in changes(one, two, options).iter() {
        added += change.len2;
        deleted += change.len1;
    }
    (added, deleted)
}

/// Число строк в тексте, как их считает git.
pub fn line_count(text: &[u8]) -> usize {
    Side::new(text).count()
}

/// Правила, по которым строка считается заголовком функции.
pub trait FunctionRule {
    /// Текст для заголовка hunk, не длиннее 80 байт.
    fn title(&self, line: &[u8], meter: &mut Meter) -> Option<Vec<u8>>;
}

const TITLE: usize = 80;

fn is_space(byte: u8) -> bool {
    byte == b' ' || byte == b'\t' || byte == b'\n' || byte == b'\r'
}

/// Обрезать заголовок до предела и убрать пробелы в конце.
pub fn cut_title(text: &[u8]) -> Vec<u8> {
    let mut end = text.len().min(TITLE);
    while end > 0 && is_space(text[end - 1]) {
        end -= 1;
    }
    text[..end].to_vec()
}

/// Правило по умолчанию: строка без отступа, начинается с буквы, `_` или `$`.
pub struct PlainRule;

impl FunctionRule for PlainRule {
    fn title(&self, line: &[u8], _meter: &mut Meter) -> Option<Vec<u8>> {
        let first = *line.first()?;
        if first.is_ascii_alphabetic() || first == b'_' || first == b'$' {
            Some(cut_title(line))
        } else {
            None
        }
    }
}

fn push_line(out: &mut Vec<u8>, mark: u8, line: &[u8], bare_blank: bool) {
    if !(bare_blank && mark == b' ' && line == b"\n") {
        out.push(mark);
    }
    out.extend_from_slice(line);
    if line.last() != Some(&b'\n') {
        out.extend_from_slice(b"\n\\ No newline at end of file\n");
    }
}

/// Начало заголовка до первого места, где кодировка UTF-8 нарушена: предел длины
/// мог разрезать знак пополам.
fn readable(title: &[u8]) -> &[u8] {
    let mut end = match std::str::from_utf8(title) {
        Ok(_) => title.len(),
        Err(error) => error.valid_up_to(),
    };
    for at in 0..end.saturating_sub(2) {
        // U+FFFE и U+FFFF git тоже считает ошибкой.
        if title[at] == 0xef && title[at + 1] == 0xbf && title[at + 2] >= 0xbe {
            end = at;
            break;
        }
    }
    &title[..end]
}

fn push_header(out: &mut Vec<u8>, old: (usize, usize), new: (usize, usize), title: &[u8]) {
    let mut line = String::from("@@ -");
    for (index, range) in [old, new].iter().enumerate() {
        if index == 1 {
            line.push_str(" +");
        }
        let start = if range.1 == 0 { range.0 } else { range.0 + 1 };
        line.push_str(&start.to_string());
        if range.1 != 1 {
            line.push(',');
            line.push_str(&range.1.to_string());
        }
    }
    line.push_str(" @@");
    out.extend_from_slice(line.as_bytes());
    if !title.is_empty() {
        out.push(b' ');
        // Вся строка у git собирается в буфере на 128 байт.
        let room = 126usize.saturating_sub(line.len());
        out.extend_from_slice(readable(&title[..title.len().min(room)]));
    }
    out.push(b'\n');
}

/// Все hunk в формате unified diff, без заголовков файла.
pub fn unified(one: &[u8], two: &[u8], options: &Options, rule: &dyn FunctionRule) -> Vec<u8> {
    let (side1, side2) = compare(one, two, options);
    let list = collect(&side1, &side2);
    let mut out = Vec::new();
    let mut meter = Meter::new(options.clock);
    let mut title = Vec::new();
    // Заголовок функции ищется вверх до места, где искали в прошлый раз.
    let mut searched = 0;
    let most_common = 2 * options.context + options.between;
    let mut index = 0;
    while index < list.len() {
        let mut last = index;
        while last + 1 < list.len() {
            let gap = list[last + 1].at1 - (list[last].at1 + list[last].len1);
            if gap > most_common {
                break;
            }
            last += 1;
        }
        let first = list[index];
        let end = list[last];
        let (end1, end2) = (end.at1 + end.len1, end.at2 + end.len2);
        let start1 = first.at1.saturating_sub(options.context);
        let start2 = first.at2.saturating_sub(options.context);
        let tail = options
            .context
            .min(side1.count() - end1)
            .min(side2.count() - end2);
        for line in (searched.min(start1)..start1).rev() {
            if meter.spend(1) {
                break;
            }
            if let Some(found) = rule.title(side1.line(line), &mut meter) {
                title = found;
                break;
            }
        }
        searched = start1;
        push_header(
            &mut out,
            (start1, end1 + tail - start1),
            (start2, end2 + tail - start2),
            &title,
        );
        let mut at = start2;
        for change in list[index..=last].iter() {
            while at < change.at2 {
                push_line(&mut out, b' ', side2.line(at), options.bare_blank);
                at += 1;
            }
            for line in change.at1..change.at1 + change.len1 {
                push_line(&mut out, b'-', side1.line(line), false);
            }
            for line in change.at2..change.at2 + change.len2 {
                push_line(&mut out, b'+', side2.line(line), false);
            }
            at = change.at2 + change.len2;
        }
        while at < end2 + tail {
            push_line(&mut out, b' ', side2.line(at), options.bare_blank);
            at += 1;
        }
        index = last + 1;
    }
    out
}
