//! Обход найденных объявлений: кому принадлежит каждый токен.
//!
//! Объявление занимает токены `start..end`, тело — `body..body_end`. Токены
//! объявления вне тела (заголовок) в обход не попадают, кроме выражений в
//! `head..head_end`: значений параметров, `: base(…)`. Оригинал для функций и
//! классов заходит только в поле `body` и вызовы оттуда теряет.

use crate::text::NONE;

/// Токен в пропущенном заголовке.
pub const SKIPPED: usize = usize::MAX - 1;

/// Объявления, вложенные глубже, не записываются, а их вызовы достаются
/// внешнему. Каждая запись хранит свой текст целиком, и без предела файл в
/// сотню килобайт занял бы гигабайты.
pub const MAX_NESTING: usize = 200;

/// То же для `include` внутри `include` и `require` внутри `require`.
pub const MAX_IMPORTS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    /// Выражения в заголовке, до тела; NONE — их нет.
    pub head: usize,
    pub head_end: usize,
    pub body: usize,
    pub body_end: usize,
}

#[derive(Debug, Clone, Default)]
pub struct Outline {
    /// Для каждого токена: номер объявления, в чьём он теле, NONE — верхний
    /// уровень, SKIPPED — заголовок.
    pub owner: Vec<usize>,
    /// Для каждого объявления: в чьём теле оно стоит (SKIPPED — не выдавать).
    pub parent: Vec<usize>,
}

impl Outline {
    /// Для каждого объявления — класс, в котором оно стоит (в том числе через
    /// внешнюю функцию), либо NONE.
    pub fn classes(&self, is_class: &[bool]) -> Vec<usize> {
        let mut classes: Vec<usize> = Vec::with_capacity(is_class.len());
        let mut i = 0;
        while i < is_class.len() {
            let parent = self.parent[i];
            // Внешнее объявление начинается раньше, его класс уже известен.
            let class = if parent == NONE || parent == SKIPPED || parent >= i {
                NONE
            } else if is_class[parent] {
                parent
            } else {
                classes[parent]
            };
            classes.push(class);
            i += 1;
        }
        classes
    }
}

/// `spans` должны идти по возрастанию начала.
pub fn outline(spans: &[Span], tokens: usize) -> Outline {
    let mut out = Outline {
        owner: Vec::with_capacity(tokens),
        parent: vec![SKIPPED; spans.len()],
    };
    // (первый токен, конец, владелец): до первого токена действует нижний участок.
    let mut stack: Vec<(usize, usize, usize)> = Vec::new();
    let mut next = 0;
    let mut i = 0;
    while i < tokens {
        while let Some(top) = stack.last() {
            if top.1 > i {
                break;
            }
            let _ = stack.pop();
        }
        while next < spans.len() && spans[next].start < i {
            next += 1;
        }
        while next < spans.len() && spans[next].start == i {
            let owner = owner_at(&stack, i);
            // На объявление, внутри которого есть другие, приходится два участка: заголовок и тело.
            if owner != SKIPPED && stack.len() < 2 * MAX_NESTING {
                out.parent[next] = owner;
                let span = spans[next];
                stack.push((i, span.end, SKIPPED));
                if span.body != NONE && span.body < span.body_end {
                    stack.push((span.body, span.body_end, next));
                }
                if span.head != NONE && span.head < span.head_end {
                    stack.push((span.head, span.head_end, next));
                }
            }
            next += 1;
        }
        out.owner.push(owner_at(&stack, i));
        i += 1;
    }
    out
}

fn owner_at(stack: &[(usize, usize, usize)], i: usize) -> usize {
    let mut k = stack.len();
    while k > 0 {
        k -= 1;
        if stack[k].0 <= i && i < stack[k].1 {
            return stack[k].2;
        }
        // Ниже ещё не начавшегося тела лежит его же заголовок.
        if stack[k].0 <= i {
            return SKIPPED;
        }
    }
    NONE
}
