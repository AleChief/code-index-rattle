//! `LIKE` и `GLOB`. Шаблон разбирается один раз; совпадение ищется без рекурсии:
//! вернуться достаточно к последней пройденной `%` — более ранние уже не помогут.

use crate::error::{Res, check_time, run};
use std::cmp::Ordering;
use std::time::Instant;

/// Шаблон длиннее SQLite не принимает.
const MAX_PATTERN: usize = 50_000;
/// Через столько шагов проверяется срок запроса.
const STEPS: u32 = 1 << 20;

#[derive(Debug, Clone, PartialEq)]
enum Item {
    /// `%` или `*`.
    Many,
    /// `_` или `?`.
    One,
    Char(char),
    /// `[…]`: отрицание и диапазоны по возрастанию, без пересечений.
    Set(bool, Vec<(char, char)>),
    /// Не совпадает ни с чем: незакрытая `[`, `\` в конце.
    Never,
}

#[derive(Debug, Clone)]
pub struct Pattern {
    items: Vec<Item>,
    /// Латинские буквы любого регистра равны (`LIKE`).
    fold: bool,
}

/// Те же символы диапазонами по возрастанию: набор бывает и на десятки тысяч знаков, а
/// сверяется с ним каждый символ текста.
fn ordered(mut ranges: Vec<(char, char)>) -> Vec<(char, char)> {
    ranges.sort_by(|a, b| a.cmp(b));
    let mut out: Vec<(char, char)> = Vec::new();
    for (from, to) in ranges {
        match out.last_mut() {
            _ if from > to => {}
            Some(last) if from <= last.1 => last.1 = last.1.max(to),
            _ => out.push((from, to)),
        }
    }
    out
}

fn holds(ranges: &[(char, char)], c: char) -> bool {
    let place = |range: &(char, char)| {
        if range.1 < c {
            Ordering::Less
        } else if range.0 > c {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    };
    ranges.binary_search_by(place).is_ok()
}

fn push_set(chars: &[char], at: &mut usize, items: &mut Vec<Item>) {
    let mut not = false;
    let mut ranges = Vec::new();
    if chars.get(*at) == Some(&'^') {
        not = true;
        *at += 1;
    }
    if chars.get(*at) == Some(&']') {
        ranges.push((']', ']'));
        *at += 1;
    }
    let mut prior: Option<char> = None;
    loop {
        let c = match chars.get(*at) {
            Some(c) => *c,
            None => {
                items.push(Item::Never);
                return;
            }
        };
        *at += 1;
        if c == ']' {
            items.push(Item::Set(not, ordered(ranges)));
            return;
        }
        let next = chars.get(*at).copied();
        match (prior, next) {
            (Some(from), Some(to)) if c == '-' && to != ']' => {
                ranges.push((from, to));
                prior = None;
                *at += 1;
            }
            _ => {
                ranges.push((c, c));
                prior = Some(c);
            }
        }
    }
}

impl Pattern {
    /// `escape` — знак после `ESCAPE`.
    pub fn like(text: &str, escape: Option<char>) -> Res<Pattern> {
        if text.len() > MAX_PATTERN {
            return run("LIKE or GLOB pattern too complex");
        }
        let mut items = Vec::new();
        let mut chars = text.chars();
        while let Some(c) = chars.next() {
            if c == '\0' {
                break;
            }
            items.push(if Some(c) == escape {
                match chars.next() {
                    Some('\0') | None => Item::Never,
                    Some(c) => Item::Char(c),
                }
            } else if c == '%' {
                Item::Many
            } else if c == '_' {
                Item::One
            } else {
                Item::Char(c)
            });
        }
        Ok(Pattern { items, fold: true })
    }

    pub fn glob(text: &str) -> Res<Pattern> {
        if text.len() > MAX_PATTERN {
            return run("LIKE or GLOB pattern too complex");
        }
        let chars: Vec<char> = text.chars().take_while(|c| *c != '\0').collect();
        let mut items = Vec::new();
        let mut at = 0;
        while at < chars.len() {
            let c = chars[at];
            at += 1;
            match c {
                '*' => items.push(Item::Many),
                '?' => items.push(Item::One),
                '[' => push_set(&chars, &mut at, &mut items),
                c => items.push(Item::Char(c)),
            }
        }
        Ok(Pattern { items, fold: false })
    }

    fn fits(&self, item: &Item, c: char) -> bool {
        match item {
            Item::Many | Item::Never => false,
            Item::One => true,
            Item::Char(want) => *want == c || (self.fold && want.eq_ignore_ascii_case(&c)),
            Item::Set(not, ranges) => holds(ranges, c) != *not,
        }
    }

    pub fn matches(&self, text: &str, deadline: Option<Instant>) -> Res<bool> {
        if self.items.contains(&Item::Never) {
            return Ok(false);
        }
        let text = crate::printf::until_nul(text);
        let mut at = 0;
        let mut item = 0;
        // Последняя `%`: элемент за ней и место, с которого пробовать дальше.
        let mut back: Option<(usize, usize)> = None;
        let mut steps = 0u32;
        loop {
            steps = steps.wrapping_add(1);
            if steps % STEPS == 0 {
                check_time(deadline)?;
            }
            if self.items.get(item) == Some(&Item::Many) {
                item += 1;
                if item == self.items.len() {
                    return Ok(true);
                }
                back = Some((item, at));
                continue;
            }
            let c = text[at..].chars().next();
            let ok = match (self.items.get(item), c) {
                (None, None) => return Ok(true),
                (Some(want), Some(c)) => self.fits(want, c),
                (Some(_), None) => return Ok(false),
                (None, Some(_)) => false,
            };
            if ok {
                item += 1;
                at += c.map_or(0, |c| c.len_utf8());
                continue;
            }
            let (from, place) = match back {
                Some(back) => back,
                None => return Ok(false),
            };
            // Начать на символ дальше; букву ищем сразу, не проверяя каждое место.
            let mut next = place + text[place..].chars().next().map_or(1, |c| c.len_utf8());
            if next > text.len() {
                return Ok(false);
            }
            if let Some(Item::Char(want)) = self.items.get(from) {
                if !self.fold || !want.is_ascii_alphabetic() {
                    match text[next..].find(*want) {
                        Some(found) => next += found,
                        None => return Ok(false),
                    }
                }
            }
            back = Some((from, next));
            item = from;
            at = next;
        }
    }
}
