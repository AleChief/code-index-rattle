//! Токены языков с фигурными скобками (C, C++, C#, PHP, Swift): вид, код и
//! границы в байтах, комментарии отдельно, парные скобки.

use crate::text::NONE;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Имя либо ключевое слово; код 0 — обычное имя.
    Word,
    Number,
    Str,
    /// Знак: код — сам байт либо один из кодов составных знаков ниже.
    Punct,
    /// Нераспознанный символ.
    Other,
}

/// `::`
pub const SCOPE: u8 = 1;
/// `->`
pub const ARROW: u8 = 2;
/// `&&`
pub const AND_AND: u8 = 3;
/// `...`
pub const ELLIPSIS: u8 = 4;
/// `=>`
pub const FAT_ARROW: u8 = 5;
/// `?.`, `?->`
pub const SAFE_DOT: u8 = 6;
/// `??`
pub const COALESCE: u8 = 7;
/// Прочие составные знаки: `==`, `+=`, `<<`, `||`…
pub const OPERATOR: u8 = 8;
/// `>=` в C и C++: в списке аргументов шаблона его не бывает.
pub const GREATER_EQUAL: u8 = 9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token {
    pub kind: Kind,
    pub code: u8,
    pub start: usize,
    pub end: usize,
}

/// Комментарий и номер токена, перед которым он стоит.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Comment {
    pub start: usize,
    pub end: usize,
    pub before: usize,
}

pub fn token(tokens: &[Token], index: usize) -> Token {
    if index < tokens.len() {
        tokens[index]
    } else {
        Token {
            kind: Kind::Other,
            code: 0,
            start: 0,
            end: 0,
        }
    }
}

pub fn is_punct(tokens: &[Token], index: usize, code: u8) -> bool {
    index < tokens.len() && tokens[index].kind == Kind::Punct && tokens[index].code == code
}

pub fn is_word(tokens: &[Token], index: usize, code: u8) -> bool {
    index < tokens.len() && tokens[index].kind == Kind::Word && tokens[index].code == code
}

/// Обычное имя, не ключевое слово.
pub fn is_name(tokens: &[Token], index: usize) -> bool {
    is_word(tokens, index, 0)
}

/// Событие `#endif`, после которого счёт скобок идёт от ветки `event - CHOSEN`.
pub const CHOSEN: u8 = 4;

/// Вершина стека скобок перед `#if` и в конце каждой его ветки.
struct Condition {
    before: usize,
    ends: Vec<usize>,
}

/// `#if` с ветками, которые открывают или закрывают разное число скобок.
struct Uneven {
    /// Условие без отрицания и пробелов, и было ли отрицание.
    name: String,
    negated: bool,
    /// Номер события `#endif`.
    end: usize,
    /// На сколько скобок ветка глубже, чем начало; без `#else` вторая ветка пуста.
    depths: Vec<i64>,
}

/// Согласовать `#if A` … `if (x) {` … `#else` … `#endif` и дальше `#if A` … `}` … `#endif`:
/// скобку закрывает та же ветка, которая её открыла. Без этого счёт шёл бы от последней
/// ветки, где скобки нет, и `}` закрывала бы класс. `names` — условие каждого `#if`,
/// как оно написано. Меняются только пары, где при любом выборе итог одинаков.
pub fn settle_branches(tokens: &[Token], branches: &mut [(usize, u8)], names: &[String]) {
    let mut waiting: Vec<Uneven> = Vec::new();
    // Открытые `#if`: номер условия, глубина перед ним, глубины веток.
    let mut open: Vec<(usize, i64, Vec<i64>)> = Vec::new();
    let mut depth: i64 = 0;
    let mut count = 0;
    let mut i = 0;
    for k in 0..branches.len() {
        let (before, event) = branches[k];
        while i < before && i < tokens.len() {
            if tokens[i].kind == Kind::Punct {
                match tokens[i].code {
                    b'(' | b'[' | b'{' => depth += 1,
                    b')' | b']' | b'}' => depth -= 1,
                    _ => {}
                }
            }
            i += 1;
        }
        if event == 1 {
            open.push((count, depth, Vec::new()));
            count += 1;
            continue;
        }
        if event == 2 {
            if let Some(last) = open.last_mut() {
                last.2.push(depth - last.1);
                depth = last.1;
            }
            continue;
        }
        let Some((number, start, mut depths)) = open.pop() else {
            continue;
        };
        depths.push(depth - start);
        if depths.len() == 1 {
            depths.push(0);
        }
        let mut same = 1;
        while same < depths.len() && depths[same] == depths[0] {
            same += 1;
        }
        if same == depths.len() || number >= names.len() {
            continue;
        }
        let (name, negated) = condition_name(names[number].as_str());
        let found = Uneven {
            name,
            negated,
            end: k,
            depths,
        };
        if let Some(first) = matching(&waiting, &found) {
            let opened = waiting.remove(first);
            let chosen = deepest(&opened.depths);
            let closing = opened.branch(chosen, found.negated);
            branches[opened.end].1 = CHOSEN + chosen as u8;
            branches[k].1 = CHOSEN + closing as u8;
            depth = start + found.depths[closing];
        } else {
            if waiting.len() >= MAX_WAITING {
                let _ = waiting.remove(0);
            }
            waiting.push(found);
        }
    }
}

/// Сколько `#if` с неравными ветками ждут своей пары.
const MAX_WAITING: usize = 32;
/// Больше веток у `#if` не согласуется.
const MAX_BRANCHES: usize = 16;

impl Uneven {
    /// Ветка другого `#if` с тем же условием, которая собирается вместе с веткой `at`.
    fn branch(&self, at: usize, negated: bool) -> usize {
        if self.negated == negated {
            at
        } else {
            1 - at.min(1)
        }
    }
}

/// Последний ждущий `#if`, с которым `found` в любой ветке даёт одну и ту же глубину.
fn matching(waiting: &[Uneven], found: &Uneven) -> Option<usize> {
    let mut i = waiting.len();
    while i > 0 {
        i -= 1;
        let first = &waiting[i];
        let len = first.depths.len();
        let turned = first.negated != found.negated;
        if first.name != found.name
            || len != found.depths.len()
            || len > MAX_BRANCHES
            || (turned && len != 2)
        {
            continue;
        }
        let total = first.depths[0] + found.depths[first.branch(0, found.negated)];
        let mut even = true;
        for at in 0..len {
            even =
                even && first.depths[at] + found.depths[first.branch(at, found.negated)] == total;
        }
        if even && first.depths[deepest(&first.depths)] > 0 {
            return Some(i);
        }
    }
    None
}

/// Первая из самых глубоких веток.
fn deepest(depths: &[i64]) -> usize {
    let mut best = 0;
    for at in 1..depths.len() {
        if depths[at] > depths[best] {
            best = at;
        }
    }
    best
}

/// Условие без пробелов, внешних скобок, `defined` и отрицания; второе — было ли оно.
fn condition_name(text: &str) -> (String, bool) {
    let mut name = String::new();
    for c in text.chars() {
        if !c.is_whitespace() {
            name.push(c);
        }
        if name.ends_with("//") || name.ends_with("/*") {
            // Дальше комментарий.
            name.truncate(name.len() - 2);
            break;
        }
    }
    let mut negated = false;
    if let Some(rest) = name.strip_prefix("ifndef") {
        return (String::from(rest), true);
    }
    if let Some(rest) = name.strip_prefix("ifdef") {
        return (String::from(rest), false);
    }
    let mut rest = name.strip_prefix("if").unwrap_or(name.as_str());
    if rest.contains("&&") || rest.contains("||") || rest.contains("==") {
        return (String::from(rest), negated);
    }
    loop {
        if let Some(inner) = rest.strip_prefix('!') {
            negated = !negated;
            rest = inner;
        } else if let Some(inner) = rest.strip_prefix("defined") {
            rest = inner;
        } else if rest.starts_with('(') && rest.ends_with(')') {
            rest = &rest[1..rest.len() - 1];
        } else {
            break;
        }
    }
    (String::from(rest), negated)
}

/// Парные скобки `()`, `[]`, `{}`: для каждой — номер парной либо NONE.
///
/// `branches` — ветки препроцессора: пары (номер токена, событие), где событие 1 —
/// `#if`, 2 — `#else`/`#elif`, 3 — `#endif`. Ветка `#else` начинается с той же
/// вложенности, что и `#if`: иначе `{`, открытая в обеих ветках, сбивала бы счёт.
/// Дальше счёт идёт от последней ветки, а после события `CHOSEN + n` — от ветки `n`.
pub fn match_brackets(tokens: &[Token], branches: &[(usize, u8)]) -> Vec<usize> {
    let mut pairs = vec![NONE; tokens.len()];
    // Стек — связный список: снимок для `#if` стоит O(1).
    let mut nodes: Vec<(usize, usize)> = Vec::new();
    let mut top = NONE;
    let mut saved: Vec<Condition> = Vec::new();
    let mut next_branch = 0;
    let mut i = 0;
    while i < tokens.len() {
        while next_branch < branches.len() && branches[next_branch].0 <= i {
            let event = branches[next_branch].1;
            match event {
                1 => saved.push(Condition {
                    before: top,
                    ends: Vec::new(),
                }),
                2 => {
                    if let Some(open) = saved.last_mut() {
                        open.ends.push(top);
                        top = open.before;
                    }
                }
                _ => {
                    if let Some(mut open) = saved.pop() {
                        if event >= CHOSEN {
                            // Ветки с таким номером нет — нет и `#else`.
                            open.ends.push(top);
                            let chosen = (event - CHOSEN) as usize;
                            top = match open.ends.get(chosen) {
                                Some(end) => *end,
                                None => open.before,
                            };
                        }
                    }
                }
            }
            next_branch += 1;
        }
        if tokens[i].kind == Kind::Punct {
            let code = tokens[i].code;
            if code == b'(' || code == b'[' || code == b'{' {
                nodes.push((i, top));
                top = nodes.len() - 1;
            } else if code == b')' || code == b']' || code == b'}' {
                top = close_bracket(tokens, &nodes, top, i, &mut pairs);
            }
        }
        i += 1;
    }
    pairs
}

/// Закрыть скобку `at`: вернуть новую вершину стека.
fn close_bracket(
    tokens: &[Token],
    nodes: &[(usize, usize)],
    top: usize,
    at: usize,
    pairs: &mut [usize],
) -> usize {
    let open = match tokens[at].code {
        b')' => b'(',
        b']' => b'[',
        _ => b'{',
    };
    let mut current = top;
    // `}` закрывает и забытые `(` и `[`; остальные через `{` не проходят.
    let mut steps = 0;
    while current != NONE {
        let (index, below) = nodes[current];
        let code = tokens[index].code;
        if code == open {
            pairs[at] = index;
            if pairs[index] == NONE {
                pairs[index] = at;
            }
            return below;
        }
        if code == b'{' || steps >= 64 {
            return top;
        }
        current = below;
        steps += 1;
    }
    top
}

/// Список через запятую без вложенных скобок: разделители верхнего уровня.
pub fn skip_group(pairs: &[usize], index: usize) -> usize {
    if index < pairs.len() && pairs[index] != NONE && pairs[index] > index {
        pairs[index] + 1
    } else {
        index + 1
    }
}
