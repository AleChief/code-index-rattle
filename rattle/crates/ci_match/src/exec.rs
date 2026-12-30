//! Поиск по программе: моделирование НКА и ленивый ДКА поверх него.
//!
//! Оба идут по тексту один раз и без возвратов: время — O(текст × программа).
//! ДКА отвечает только на вопрос «есть ли совпадение и откуда его искать»;
//! границы находит моделирование НКА.

use crate::program::{Alphabet, Chain, EDGE, Inst, Program, look_holds};
use std::collections::BTreeMap;

/// На тексте короче этого построение ДКА не окупается.
const DFA_TEXT: usize = 256;
/// Предел таблицы переходов ДКА, в ячейках.
const DFA_CELLS: usize = 1 << 19;
/// Предел суммарной длины множеств состояний ДКА.
const DFA_ITEMS: usize = 1 << 20;
/// После стольких переполнений таблицы ДКА бросается: дальше — моделирование НКА.
const DFA_FLUSHES: usize = 8;

const UNKNOWN: u32 = 0;
const NO_MATCH: u32 = 1;
const MATCH: u32 = 2;
/// Состояние с номером `n` записано в таблице как `n + FIRST`.
const FIRST: u32 = 3;

/// Множество команд, уже посещённых на текущем шаге.
#[derive(Debug, Clone, Default)]
struct Marks {
    step: u32,
    seen: Vec<u32>,
}

impl Marks {
    fn next_step(&mut self, size: usize) {
        if self.seen.len() < size {
            self.seen.resize(size, 0);
        }
        if self.step == u32::MAX {
            for i in 0..self.seen.len() {
                self.seen[i] = 0;
            }
            self.step = 0;
        }
        self.step += 1;
    }

    /// Отмечает команду; `false` — она уже была.
    fn insert(&mut self, at: u32) -> bool {
        let at = at as usize;
        if self.seen[at] == self.step {
            return false;
        }
        self.seen[at] = self.step;
        true
    }
}

/// Нить НКА: команда, готовая прочесть символ, и начало её совпадения.
#[derive(Debug, Clone, Copy)]
struct Thread {
    at: u32,
    start: usize,
}

#[derive(Debug, Clone, Default)]
struct Dfa {
    /// Переходы: строка на состояние, столбец на группу символов и на конец текста.
    table: Vec<u32>,
    /// Множества команд состояний подряд, и где кончается множество каждого.
    items: Vec<u32>,
    ends: Vec<usize>,
    /// Свойства символа перед состоянием, от которых зависит программа.
    before: Vec<u8>,
    known: BTreeMap<Vec<u32>, u32>,
}

/// Рабочая память поиска. Её можно переиспользовать, но только с той же программой.
#[derive(Debug, Clone, Default)]
pub struct Cache {
    marks: Marks,
    stack: Vec<u32>,
    current: Vec<Thread>,
    next: Vec<Thread>,
    dfa: Dfa,
}

/// Шесть битов байта продолжения.
fn tail(bytes: &[u8], at: usize) -> u32 {
    if at < bytes.len() {
        bytes[at] as u32 & 0x3F
    } else {
        0
    }
}

/// Символ в месте `at`: код и длина. Место обязано быть границей символа до конца текста.
fn decode(bytes: &[u8], at: usize) -> (u32, usize) {
    let first = bytes[at] as u32;
    if first < 0x80 {
        return (first, 1);
    }
    if first < 0xE0 {
        ((first & 0x1F) << 6 | tail(bytes, at + 1), 2)
    } else if first < 0xF0 {
        (
            (first & 0x0F) << 12 | tail(bytes, at + 1) << 6 | tail(bytes, at + 2),
            3,
        )
    } else {
        let low = tail(bytes, at + 2) << 6 | tail(bytes, at + 3);
        ((first & 0x07) << 18 | tail(bytes, at + 1) << 12 | low, 4)
    }
}

/// Группа символа в месте `at` и его длина; за концом текста — край и ноль.
fn group_at(alphabet: &Alphabet, bytes: &[u8], at: usize) -> (usize, usize) {
    if at >= bytes.len() {
        return (alphabet.len(), 0);
    }
    let (code, width) = decode(bytes, at);
    (alphabet.group(code), width)
}

/// Свойства символа перед местом `at`.
fn before(alphabet: &Alphabet, bytes: &[u8], at: usize) -> u8 {
    if at == 0 {
        return EDGE;
    }
    let mut start = at - 1;
    while start > 0 && bytes[start] & 0xC0 == 0x80 {
        start -= 1;
    }
    alphabet.properties[group_at(alphabet, bytes, start).0]
}

/// Первое вхождение цепочки не раньше `from`.
fn find_chain(
    alphabet: &Alphabet,
    chain: &Chain,
    text: &str,
    from: usize,
) -> Option<(usize, usize)> {
    if let Some(literal) = &chain.literal {
        let tail = text.get(from..)?;
        let start = from + tail.find(literal.as_str())?;
        return Some((start, start + literal.len()));
    }
    let bytes = text.as_bytes();
    let mut start = from;
    while start < bytes.len() {
        if !chain.lead[bytes[start] as usize] {
            start += 1;
            continue;
        }
        let mut at = start;
        let mut matched = 0;
        while matched < chain.sets.len() && at < bytes.len() {
            let (group, width) = group_at(alphabet, bytes, at);
            if !alphabet.contains(chain.sets[matched], group) {
                break;
            }
            at += width;
            matched += 1;
        }
        if matched == chain.sets.len() {
            return Some((start, at.min(bytes.len())));
        }
        start += 1;
    }
    None
}

/// Ближайшее место не раньше `from`, где совпадение может начаться.
fn next_start(program: &Program, text: &str, from: usize) -> Option<usize> {
    if let Some(chain) = &program.prefix {
        return match find_chain(&program.alphabet, chain, text, from) {
            Some((start, _)) => Some(start),
            None => None,
        };
    }
    let Some(lead) = &program.lead else {
        return Some(from);
    };
    let bytes = text.as_bytes();
    let mut at = from;
    while at < bytes.len() {
        if lead[bytes[at] as usize] {
            return Some(at);
        }
        at += 1;
    }
    None
}

/// Есть ли совпадение, начинающееся не раньше `from`.
pub fn is_match(program: &Program, cache: &mut Cache, text: &str, from: usize) -> bool {
    match prepare(program, cache, text, from) {
        Ready::No => false,
        Ready::Found(..) | Ready::Exists(_) => true,
        Ready::Unknown(at) => simulate(program, cache, text, at, true).is_some(),
    }
}

/// Самое левое совпадение не раньше `from`.
pub fn find(
    program: &Program,
    cache: &mut Cache,
    text: &str,
    from: usize,
) -> Option<(usize, usize)> {
    match prepare(program, cache, text, from) {
        Ready::No => None,
        Ready::Found(start, end) => Some((start, end)),
        Ready::Exists(at) | Ready::Unknown(at) => simulate(program, cache, text, at, false),
    }
}

/// Что известно до моделирования НКА.
enum Ready {
    No,
    Found(usize, usize),
    /// Совпадение есть, и самое левое начинается не раньше этого места.
    Exists(usize),
    /// Неизвестно, но раньше этого места совпадение начаться не может.
    Unknown(usize),
}

fn prepare(program: &Program, cache: &mut Cache, text: &str, from: usize) -> Ready {
    let mut from = from;
    while from < text.len() && !text.is_char_boundary(from) {
        from += 1;
    }
    if from > text.len() || program.anchored && from > 0 {
        return Ready::No;
    }
    if program.exact
        && let Some(chain) = &program.prefix
    {
        return match find_chain(&program.alphabet, chain, text, from) {
            Some((start, end)) => Ready::Found(start, end),
            None => Ready::No,
        };
    }
    if let Some(chain) = &program.required
        && find_chain(&program.alphabet, chain, text, from).is_none()
    {
        return Ready::No;
    }
    if !program.anchored {
        match next_start(program, text, from) {
            Some(at) => from = at,
            None => return Ready::No,
        }
    }
    if text.len() - from < DFA_TEXT && cache.dfa.ends.is_empty() {
        return Ready::Unknown(from);
    }
    scan(program, cache, text, from)
}

// ── Моделирование НКА ───────────────────────────────────────────────────────

/// Продолжает нить с команды `at` через развилки и проверки места до команд,
/// читающих символ. `true` — достигнуто совпадение; оно тоже становится нитью.
#[allow(clippy::too_many_arguments)]
fn follow(
    program: &Program,
    marks: &mut Marks,
    stack: &mut Vec<u32>,
    threads: &mut Vec<Thread>,
    at: u32,
    start: usize,
    before: u8,
    after: u8,
) -> bool {
    let mut matched = false;
    stack.push(at);
    while let Some(at) = stack.pop() {
        if !marks.insert(at) {
            continue;
        }
        match program.insts[at as usize] {
            Inst::Split { first, second } => {
                stack.push(second);
                stack.push(first);
            }
            Inst::Look { look, ascii, next } => {
                if look_holds(look, ascii, before, after) {
                    stack.push(next);
                }
            }
            Inst::Set { .. } => threads.push(Thread { at, start }),
            Inst::Match => {
                threads.push(Thread { at, start });
                matched = true;
            }
        }
    }
    matched
}

/// Нити упорядочены по предпочтению, поэтому первая дошедшая до конца отменяет
/// все следующие: получается то же совпадение, что у перебора с возвратом.
fn simulate(
    program: &Program,
    cache: &mut Cache,
    text: &str,
    from: usize,
    any: bool,
) -> Option<(usize, usize)> {
    let alphabet = &program.alphabet;
    let bytes = text.as_bytes();
    let size = program.insts.len();
    let mut found = None;
    let mut at = from;
    let mut before = before(alphabet, bytes, at);
    let (mut group, mut width) = group_at(alphabet, bytes, at);
    cache.current.clear();
    cache.marks.next_step(size);
    loop {
        if cache.current.is_empty() {
            if found.is_some() || program.anchored && at > 0 {
                break;
            }
            let Some(start) = next_start(program, text, at) else {
                break;
            };
            if start != at {
                if program.anchored {
                    break;
                }
                at = start;
                before = self::before(alphabet, bytes, at);
                (group, width) = group_at(alphabet, bytes, at);
                // отметки прежнего места: проверки места там могли не пройти
                cache.marks.next_step(size);
            }
        }
        if found.is_none() && !(program.anchored && at > 0) {
            let after = alphabet.properties[group];
            let matched = follow(
                program,
                &mut cache.marks,
                &mut cache.stack,
                &mut cache.current,
                program.start,
                at,
                before,
                after,
            );
            if matched && any {
                return Some((at, at));
            }
        }
        // шаг: каждая нить читает символ группы `group`
        let end = at;
        let passed = alphabet.properties[group];
        let here = group;
        let last = width == 0;
        at += width;
        (group, width) = group_at(alphabet, bytes, at);
        cache.next.clear();
        cache.marks.next_step(size);
        for i in 0..cache.current.len() {
            let thread = cache.current[i];
            let Inst::Set { set, next } = program.insts[thread.at as usize] else {
                found = Some((thread.start, end));
                break;
            };
            if last || !alphabet.contains(set, here) {
                continue;
            }
            let after = alphabet.properties[group];
            let matched = follow(
                program,
                &mut cache.marks,
                &mut cache.stack,
                &mut cache.next,
                next,
                thread.start,
                passed,
                after,
            );
            if matched && any {
                return Some((thread.start, at));
            }
        }
        std::mem::swap(&mut cache.current, &mut cache.next);
        before = passed;
        if last {
            break;
        }
    }
    found
}

// ── Ленивый ДКА ─────────────────────────────────────────────────────────────

/// Состояние ДКА — множество команд, на которые нити встали после чтения символа,
/// до развилок и проверок места: проверкам нужен и следующий символ, а он известен
/// только при переходе. Поэтому переход и вычисляется для пары «состояние, группа».
fn scan(program: &Program, cache: &mut Cache, text: &str, from: usize) -> Ready {
    let alphabet = &program.alphabet;
    let bytes = text.as_bytes();
    let columns = alphabet.len() + 1;
    if columns > DFA_CELLS / 64 {
        return Ready::Unknown(from);
    }
    let mut at = from;
    // после этого места ни одна более ранняя нить не жива
    let mut idle = from;
    let mut flushes = 0;
    let mut state = first_state(program, &mut cache.dfa, bytes, at, columns);
    loop {
        if state_is_empty(&cache.dfa, state) {
            if program.anchored && at > 0 {
                return Ready::No;
            }
            let Some(start) = next_start(program, text, at) else {
                return Ready::No;
            };
            if start != at {
                if program.anchored {
                    return Ready::No;
                }
                at = start;
                state = first_state(program, &mut cache.dfa, bytes, at, columns);
            }
            idle = at;
        }
        let (group, width) = group_at(alphabet, bytes, at);
        let cell = state as usize * columns + group;
        let mut target = cache.dfa.table[cell];
        if target == UNKNOWN {
            if cache.dfa.table.len() + columns > DFA_CELLS || cache.dfa.items.len() > DFA_ITEMS {
                flushes += 1;
                if flushes > DFA_FLUSHES {
                    cache.dfa = Dfa::default();
                    return Ready::Unknown(idle);
                }
                state = forget(&mut cache.dfa, state, columns);
            }
            target = step(program, cache, state, group, columns, at == 0);
            cache.dfa.table[state as usize * columns + group] = target;
        }
        if target == MATCH {
            return Ready::Exists(idle);
        }
        if target == NO_MATCH {
            return Ready::No;
        }
        state = target - FIRST;
        at += width;
    }
}

/// Состояние без нитей в месте `at`.
fn first_state(program: &Program, dfa: &mut Dfa, bytes: &[u8], at: usize, columns: usize) -> u32 {
    let before = before(&program.alphabet, bytes, at) & program.look_mask;
    add_state(dfa, vec![before as u32], columns)
}

fn state_is_empty(dfa: &Dfa, state: u32) -> bool {
    let state = state as usize;
    let begin = if state == 0 { 0 } else { dfa.ends[state - 1] };
    dfa.ends[state] == begin
}

/// Номер состояния по ключу: свойства символа перед ним, затем команды по возрастанию.
fn add_state(dfa: &mut Dfa, key: Vec<u32>, columns: usize) -> u32 {
    if let Some(&state) = dfa.known.get(&key) {
        return state;
    }
    let state = dfa.ends.len() as u32;
    dfa.items.extend_from_slice(&key[1..]);
    dfa.ends.push(dfa.items.len());
    dfa.before.push(key[0] as u8);
    dfa.table.resize(dfa.table.len() + columns, UNKNOWN);
    dfa.known.insert(key, state);
    state
}

/// Очищает таблицу, оставляя одно состояние.
fn forget(dfa: &mut Dfa, state: u32, columns: usize) -> u32 {
    let state = state as usize;
    let begin = if state == 0 { 0 } else { dfa.ends[state - 1] };
    let mut key = vec![dfa.before[state] as u32];
    key.extend_from_slice(&dfa.items[begin..dfa.ends[state]]);
    *dfa = Dfa::default();
    add_state(dfa, key, columns)
}

/// Вычисляет один переход: из `state` по символу группы `group`.
fn step(
    program: &Program,
    cache: &mut Cache,
    state: u32,
    group: usize,
    columns: usize,
    at_start: bool,
) -> u32 {
    let alphabet = &program.alphabet;
    let state = state as usize;
    let begin = if state == 0 {
        0
    } else {
        cache.dfa.ends[state - 1]
    };
    let end = cache.dfa.ends[state];
    let before = cache.dfa.before[state];
    let after = alphabet.properties[group];
    cache.current.clear();
    cache.marks.next_step(program.insts.len());
    let seeds = if program.anchored && !at_start { 0 } else { 1 };
    for i in begin..end + seeds {
        let at = if i < end {
            cache.dfa.items[i]
        } else {
            program.start
        };
        let matched = follow(
            program,
            &mut cache.marks,
            &mut cache.stack,
            &mut cache.current,
            at,
            0,
            before,
            after,
        );
        if matched {
            return MATCH;
        }
    }
    if group == alphabet.len() {
        return NO_MATCH;
    }
    cache.marks.next_step(program.insts.len());
    let mut items: Vec<u32> = Vec::new();
    for i in 0..cache.current.len() {
        if let Inst::Set { set, next } = program.insts[cache.current[i].at as usize]
            && alphabet.contains(set, group)
            && cache.marks.insert(next)
        {
            items.push(next);
        }
    }
    items.sort_unstable();
    let mut key = Vec::with_capacity(items.len() + 1);
    key.push((after & program.look_mask) as u32);
    key.extend_from_slice(&items);
    add_state(&mut cache.dfa, key, columns) + FIRST
}
