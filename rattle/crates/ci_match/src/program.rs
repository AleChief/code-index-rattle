//! Программа НКА: команды, алфавит классов символов и строки для быстрого отсева.

use crate::charset::{self, MAX_CODE, Range};
use crate::syntax::{Kind, Look, Tree};
use std::collections::BTreeMap;

/// Предел программы — столько же, сколько в `regex`. Считается память, которую
/// заняли бы состояния оригинала (по одному на байт символа), поэтому предел
/// срабатывает почти на тех же шаблонах.
pub const SIZE_LIMIT: usize = 10 << 20;
const STATE: usize = 32;
/// Развилка: состояние и два номера в нём.
const FORK: usize = STATE + 8;
/// Предел работы над алфавитом: число границ диапазонов на слова битовой строки.
const ALPHABET_LIMIT: usize = 1 << 21;
/// Больше символов в обязательной строке ничего не ускоряют.
const REQUIRED_LIMIT: usize = 32;
/// Цепочка наборов длиннее сверяется с каждого символа текста слишком долго: дальше
/// `REQUIRED_LIMIT` ведёт ДКА.
const EXACT_LIMIT: usize = 64;
/// Набор крупнее этого в обязательную строку не берётся: он почти ничего не отсеивает.
const REQUIRED_SET: u32 = 8;

/// Коды меньше этого (два байта UTF-8: латиница, греческий, кириллица) ищутся прямо в таблице.
const LOW: usize = 0x800;

#[derive(Debug, Clone, Copy)]
pub enum Inst {
    Match,
    /// Съедает символ из набора и переходит дальше.
    Set {
        set: u32,
        next: u32,
    },
    /// Два пути, первый предпочтительнее.
    Split {
        first: u32,
        second: u32,
    },
    Look {
        look: Look,
        ascii: bool,
        next: u32,
    },
}

// Свойства соседнего символа, от которых зависят проверки места.
pub const EDGE: u8 = 1;
pub const NEWLINE: u8 = 2;
pub const RETURN: u8 = 4;
pub const WORD: u8 = 8;
pub const WORD_ASCII: u8 = 16;

/// Разбиение символов на группы, которые программа не различает.
#[derive(Debug, Clone)]
pub struct Alphabet {
    low: Vec<u16>,
    /// Начала участков и группа каждого участка.
    starts: Vec<u32>,
    groups: Vec<u16>,
    /// Слов в битовой строке группы; строки идут подряд.
    words: usize,
    bits: Vec<u64>,
    /// Свойства `NEWLINE..WORD_ASCII` каждой группы; последняя запись — конец текста.
    pub properties: Vec<u8>,
}

impl Alphabet {
    /// Число групп; группа с этим номером означает край текста.
    pub fn len(&self) -> usize {
        self.properties.len() - 1
    }

    pub fn group(&self, code: u32) -> usize {
        if (code as usize) < self.low.len() {
            return self.low[code as usize] as usize;
        }
        let mut low = 0;
        let mut high = self.starts.len();
        while low + 1 < high {
            let middle = low + (high - low) / 2;
            if self.starts[middle] <= code {
                low = middle;
            } else {
                high = middle;
            }
        }
        self.groups[low] as usize
    }

    pub fn contains(&self, set: u32, group: usize) -> bool {
        let set = set as usize;
        self.bits[group * self.words + set / 64] >> (set % 64) & 1 != 0
    }
}

/// Цепочка наборов, которая обязана встретиться в любом совпадении подряд.
#[derive(Debug, Clone)]
pub struct Chain {
    pub sets: Vec<u32>,
    /// Та же цепочка строкой, если в каждом наборе ровно один символ.
    pub literal: Option<String>,
    /// Байты, с которых цепочка может начаться.
    pub lead: Vec<bool>,
}

#[derive(Debug, Clone)]
pub struct Program {
    pub insts: Vec<Inst>,
    pub start: u32,
    pub alphabet: Alphabet,
    /// Совпадение возможно только с начала текста.
    pub anchored: bool,
    /// Начало любого совпадения.
    pub prefix: Option<Chain>,
    /// Весь шаблон и есть `prefix`.
    pub exact: bool,
    /// Самая длинная обязательная цепочка, если `prefix` начинается не с неё.
    pub required: Option<Chain>,
    /// Байты, с которых может начаться совпадение; `None` — возможно пустое.
    pub lead: Option<Vec<bool>>,
    /// Свойства предыдущего символа, которые программа проверяет.
    pub look_mask: u8,
}

struct Compiler {
    insts: Vec<Inst>,
    sets: Vec<Vec<Range>>,
    known: BTreeMap<Vec<Range>, u32>,
    size: usize,
}

struct TooBig;

pub fn compile(tree: &Tree) -> Result<Program, String> {
    match build(tree) {
        Ok(program) => Ok(program),
        Err(TooBig) => Err(too_big()),
    }
}

/// Сообщение о превышении предела — слово в слово как у `regex`.
pub fn too_big() -> String {
    format!("Compiled regex exceeds size limit of {SIZE_LIMIT} bytes.")
}

fn build(tree: &Tree) -> Result<Program, TooBig> {
    let mut compiler = Compiler {
        insts: Vec::new(),
        sets: Vec::new(),
        known: BTreeMap::new(),
        size: 0,
    };
    let last = compiler.push(Inst::Match, STATE)?;
    let start = compiler.emit(tree, tree.root, last)?;
    let mut run = Runs {
        best: Vec::new(),
        current: Vec::new(),
    };
    compiler.find_required(tree, tree.root, &mut run);
    run.flush();
    let properties = [
        charset_or_empty(compiler.uses(NEWLINE), &[(10, 10)]),
        charset_or_empty(compiler.uses(RETURN), &[(13, 13)]),
        if compiler.uses(WORD) {
            charset::word()
        } else {
            Vec::new()
        },
        if compiler.uses(WORD_ASCII) {
            charset::ascii_class("word").unwrap_or_default()
        } else {
            Vec::new()
        },
    ];
    let alphabet = build_alphabet(&compiler.sets, &properties)?;
    let (prefix, exact) = compiler.prefix(start);
    let lead = compiler.lead(start);
    let required = if prefix.starts_with(&run.best) {
        None
    } else {
        Some(compiler.chain(run.best))
    };
    let mut look_mask = 0;
    for flag in [EDGE, NEWLINE, RETURN, WORD, WORD_ASCII] {
        if compiler.uses(flag) {
            look_mask |= flag;
        }
    }
    let anchored = compiler.is_anchored(start);
    let mut exact = exact && !prefix.is_empty();
    let prefix = if prefix.is_empty() {
        None
    } else {
        let whole = compiler.chain(prefix);
        if whole.literal.is_none() && whole.sets.len() > EXACT_LIMIT {
            exact = false;
            Some(compiler.chain(whole.sets[..REQUIRED_LIMIT].to_vec()))
        } else {
            Some(whole)
        }
    };
    Ok(Program {
        insts: compiler.insts,
        start,
        alphabet,
        anchored,
        prefix,
        exact,
        required,
        lead,
        look_mask,
    })
}

fn charset_or_empty(wanted: bool, ranges: &[Range]) -> Vec<Range> {
    if wanted { ranges.to_vec() } else { Vec::new() }
}

/// Текущая и лучшая цепочки обязательных наборов.
struct Runs {
    best: Vec<u32>,
    current: Vec<u32>,
}

impl Runs {
    fn flush(&mut self) {
        if self.current.len() > self.best.len() {
            self.best = self.current.clone();
        }
        self.current.clear();
    }
}

impl Compiler {
    // ── Команды ─────────────────────────────────────────────────────────────

    /// `bytes` — сколько памяти это заняло бы в оригинале.
    fn push(&mut self, inst: Inst, bytes: usize) -> Result<u32, TooBig> {
        self.size = self.size.saturating_add(bytes);
        if self.size > SIZE_LIMIT {
            return Err(TooBig);
        }
        self.insts.push(inst);
        Ok((self.insts.len() - 1) as u32)
    }

    /// Номер набора; одинаковые наборы хранятся один раз.
    fn intern(&mut self, ranges: &Vec<Range>) -> u32 {
        if let Some(&set) = self.known.get(ranges) {
            return set;
        }
        let set = self.sets.len() as u32;
        self.sets.push(ranges.clone());
        self.known.insert(ranges.clone(), set);
        set
    }

    /// Собирает узел так, что после него выполнение продолжится с `next`.
    /// Глубина рекурсии ограничена `syntax::NEST_LIMIT`.
    fn emit(&mut self, tree: &Tree, node: usize, next: u32) -> Result<u32, TooBig> {
        match &tree.nodes[node].kind {
            Kind::Empty | Kind::Flags => Ok(next),
            Kind::Set(ranges) => {
                let set = self.intern(ranges);
                self.push(Inst::Set { set, next }, set_bytes(ranges))
            }
            Kind::Look { look, ascii } => self.push(
                Inst::Look {
                    look: *look,
                    ascii: *ascii,
                    next,
                },
                STATE,
            ),
            Kind::Group { sub, capture } => {
                if *capture {
                    self.size = self.size.saturating_add(2 * STATE);
                }
                self.emit(tree, *sub, next)
            }
            Kind::Concat(items) => {
                let mut at = next;
                for i in (0..items.len()).rev() {
                    at = self.emit(tree, items[i], at)?;
                }
                Ok(at)
            }
            Kind::Alternate(items) => {
                self.size = self.size.saturating_add(2 * STATE + 4 * items.len());
                // последняя ветвь — без развилки, остальные цепляются перед ней
                let mut at = next;
                for i in (0..items.len()).rev() {
                    let branch = self.emit(tree, items[i], next)?;
                    at = if i + 1 == items.len() {
                        branch
                    } else {
                        self.push(
                            Inst::Split {
                                first: branch,
                                second: at,
                            },
                            0,
                        )?
                    };
                }
                Ok(at)
            }
            Kind::Repeat {
                sub,
                min,
                max,
                greedy,
            } => self.emit_repeat(tree, *sub, *min, *max, *greedy, next),
        }
    }

    fn emit_repeat(
        &mut self,
        tree: &Tree,
        sub: usize,
        min: u32,
        max: Option<u32>,
        greedy: bool,
        next: u32,
    ) -> Result<u32, TooBig> {
        let Some(max) = max else {
            return self.emit_unbounded(tree, sub, min, greedy, next);
        };
        let mut at = next;
        if min < max {
            self.size = self.size.saturating_add(STATE);
        }
        for _ in min..max {
            let body = self.emit(tree, sub, at)?;
            at = self.push(split(greedy, body, next), FORK)?;
        }
        for _ in 0..min {
            at = self.emit(tree, sub, at)?;
        }
        Ok(at)
    }

    fn emit_unbounded(
        &mut self,
        tree: &Tree,
        sub: usize,
        min: u32,
        greedy: bool,
        next: u32,
    ) -> Result<u32, TooBig> {
        let again = self.push(split(greedy, next, next), FORK)?;
        let body = self.emit(tree, sub, again)?;
        self.insts[again as usize] = split(greedy, body, next);
        if min == 0 {
            if tree.nodes[sub].consumes {
                return Ok(again);
            }
            // x*, где x бывает пустым, — это (x+)?: иначе порядок предпочтений неверен
            return self.push(split(greedy, body, next), FORK + STATE);
        }
        let mut at = body;
        for _ in 1..min {
            at = self.emit(tree, sub, at)?;
        }
        Ok(at)
    }

    // ── Сведения для отсева ─────────────────────────────────────────────────

    fn uses(&self, flag: u8) -> bool {
        for inst in self.insts.iter() {
            if let Inst::Look { look, ascii, .. } = inst
                && look_uses(*look, *ascii) & flag != 0
            {
                return true;
            }
        }
        false
    }

    /// Наборы, с которых начинается любое совпадение. Второе — шаблон ими и исчерпан.
    fn prefix(&self, start: u32) -> (Vec<u32>, bool) {
        let mut sets = Vec::new();
        let mut at = start;
        let mut exact = true;
        // шаг назад означает цикл; к такому месту всегда ведёт развилка
        for _ in 0..self.insts.len() {
            match self.insts[at as usize] {
                Inst::Set { set, next } => {
                    sets.push(set);
                    at = next;
                }
                Inst::Look { next, .. } => {
                    exact = false;
                    at = next;
                }
                Inst::Split { .. } => return (sets, false),
                Inst::Match => return (sets, exact),
            }
        }
        (sets, false)
    }

    /// Команды, достижимые от начала без чтения символов (проверки места считаются верными).
    fn reachable(&self, start: u32) -> Vec<u32> {
        let mut seen = vec![false; self.insts.len()];
        let mut stack = vec![start];
        let mut out = Vec::new();
        while let Some(at) = stack.pop() {
            if seen[at as usize] {
                continue;
            }
            seen[at as usize] = true;
            match self.insts[at as usize] {
                Inst::Split { first, second } => {
                    stack.push(second);
                    stack.push(first);
                }
                Inst::Look { next, .. } => stack.push(next),
                _ => out.push(at),
            }
        }
        out
    }

    fn lead(&self, start: u32) -> Option<Vec<bool>> {
        let mut lead = vec![false; 256];
        for at in self.reachable(start) {
            match self.insts[at as usize] {
                Inst::Set { set, .. } => mark_lead(&mut lead, &self.sets[set as usize]),
                _ => return None,
            }
        }
        Some(lead)
    }

    /// Любой путь от начала проходит через `\A`.
    fn is_anchored(&self, start: u32) -> bool {
        let mut seen = vec![false; self.insts.len()];
        let mut stack = vec![start];
        while let Some(at) = stack.pop() {
            if seen[at as usize] {
                continue;
            }
            seen[at as usize] = true;
            match self.insts[at as usize] {
                Inst::Split { first, second } => {
                    stack.push(second);
                    stack.push(first);
                }
                Inst::Look {
                    look: Look::Start, ..
                } => {}
                Inst::Look { next, .. } => stack.push(next),
                _ => return false,
            }
        }
        true
    }

    fn chain(&self, sets: Vec<u32>) -> Chain {
        let mut lead = vec![false; 256];
        let mut text = String::new();
        let mut single = true;
        for i in 0..sets.len() {
            let ranges = &self.sets[sets[i] as usize];
            if i == 0 {
                mark_lead(&mut lead, ranges);
            }
            if ranges.len() == 1
                && ranges[0].0 == ranges[0].1
                && let Some(c) = char::from_u32(ranges[0].0)
            {
                text.push(c);
            } else {
                single = false;
            }
        }
        Chain {
            sets,
            literal: if single { Some(text) } else { None },
            lead,
        }
    }

    /// Ищет самую длинную цепочку небольших наборов, без которой нет совпадения.
    fn find_required(&mut self, tree: &Tree, node: usize, runs: &mut Runs) {
        match &tree.nodes[node].kind {
            Kind::Empty | Kind::Flags | Kind::Look { .. } => {}
            Kind::Set(ranges) => {
                let mut count = 0u32;
                for &(low, high) in ranges.iter() {
                    count = count.saturating_add((high - low).saturating_add(1));
                }
                if count == 0 || count > REQUIRED_SET {
                    runs.flush();
                    return;
                }
                if runs.current.len() < REQUIRED_LIMIT {
                    let set = self.intern(ranges);
                    runs.current.push(set);
                }
            }
            Kind::Group { sub, .. } => self.find_required(tree, *sub, runs),
            Kind::Concat(items) => {
                for i in 0..items.len() {
                    self.find_required(tree, items[i], runs);
                }
            }
            Kind::Repeat { sub, min, .. } => {
                runs.flush();
                if *min > 0 {
                    self.find_required(tree, *sub, runs);
                    runs.flush();
                }
            }
            Kind::Alternate(_) => runs.flush(),
        }
    }
}

fn split(greedy: bool, body: u32, next: u32) -> Inst {
    if greedy {
        Inst::Split {
            first: body,
            second: next,
        }
    } else {
        Inst::Split {
            first: next,
            second: body,
        }
    }
}

fn look_uses(look: Look, ascii: bool) -> u8 {
    match look {
        Look::Start | Look::End => EDGE,
        Look::StartLine | Look::EndLine => EDGE | NEWLINE,
        Look::StartCrlf | Look::EndCrlf => EDGE | NEWLINE | RETURN,
        _ if ascii => WORD_ASCII,
        _ => WORD,
    }
}

/// Верна ли проверка между символами со свойствами `before` и `after`.
pub fn look_holds(look: Look, ascii: bool, before: u8, after: u8) -> bool {
    let word = if ascii { WORD_ASCII } else { WORD };
    let left = before & word != 0;
    let right = after & word != 0;
    match look {
        Look::Start => before & EDGE != 0,
        Look::End => after & EDGE != 0,
        Look::StartLine => before & (EDGE | NEWLINE) != 0,
        Look::EndLine => after & (EDGE | NEWLINE) != 0,
        // между `\r` и `\n` нет ни начала, ни конца строки
        Look::StartCrlf => {
            before & (EDGE | NEWLINE) != 0 || before & RETURN != 0 && after & NEWLINE == 0
        }
        Look::EndCrlf => {
            after & (EDGE | RETURN) != 0 || after & NEWLINE != 0 && before & RETURN == 0
        }
        Look::Word => left != right,
        Look::NotWord => left == right,
        Look::WordStart => !left && right,
        Look::WordEnd => left && !right,
        Look::WordStartHalf => !left,
        Look::WordEndHalf => !right,
    }
}

fn utf8_length(code: u32) -> usize {
    match code {
        0..=0x7F => 1,
        0x80..=0x7FF => 2,
        0x800..=0xFFFF => 3,
        _ => 4,
    }
}

/// Память под набор в оригинале, где он раскладывается по байтам UTF-8. Для наборов
/// вне ASCII это оценка: точное число зависит от того, какие хвосты там совпадут.
fn set_bytes(ranges: &[Range]) -> usize {
    match ranges.last() {
        None => STATE,
        Some(&(low, high)) if ranges.len() == 1 && low == high => utf8_length(low) * STATE,
        Some(&(_, high)) if high < 0x80 => 2 * STATE + 8 * ranges.len(),
        Some(&(_, high)) if high < 0x800 => (ranges.len() + 4) * STATE,
        Some(&(_, high)) if high < 0x10000 => (2 * ranges.len() + 4) * STATE,
        _ => (2 * ranges.len() + 24) * STATE,
    }
}

/// Первые байты UTF-8 символов набора.
fn mark_lead(lead: &mut [bool], ranges: &[Range]) {
    for &(low, high) in ranges {
        for byte in lead_byte(low)..=lead_byte(high) {
            // 0x80..0xC0 — байты продолжения, с них символ не начинается
            if !(0x80..0xC0).contains(&byte) {
                lead[byte as usize] = true;
            }
        }
    }
}

fn lead_byte(code: u32) -> u32 {
    match utf8_length(code) {
        1 => code,
        2 => 0xC0 | code >> 6,
        3 => 0xE0 | code >> 12,
        _ => 0xF0 | code >> 18,
    }
}

/// Делит коды на участки, внутри которых ни один набор не меняется, и сводит
/// участки с одинаковым составом в группы.
fn build_alphabet(sets: &[Vec<Range>], properties: &[Vec<Range>; 4]) -> Result<Alphabet, TooBig> {
    let count = sets.len() + properties.len();
    let words = count / 64 + 1;
    let mut events: Vec<(u32, u32)> = Vec::new();
    for i in 0..count {
        let ranges = if i < sets.len() {
            &sets[i]
        } else {
            &properties[i - sets.len()]
        };
        for &(low, high) in ranges.iter() {
            events.push((low, i as u32));
            if high < MAX_CODE {
                events.push((high + 1, i as u32));
            }
        }
    }
    if events.len().saturating_mul(words) > ALPHABET_LIMIT {
        return Err(TooBig);
    }
    events.sort_unstable();
    let mut row = vec![0u64; words];
    let mut known: BTreeMap<Vec<u64>, u16> = BTreeMap::new();
    let mut out = Alphabet {
        low: vec![0; LOW],
        starts: Vec::new(),
        groups: Vec::new(),
        words,
        bits: Vec::new(),
        properties: Vec::new(),
    };
    let mut at = 0;
    let mut start = 0;
    loop {
        while at < events.len() && events[at].0 == start {
            let set = events[at].1 as usize;
            row[set / 64] ^= 1 << (set % 64);
            at += 1;
        }
        let group = match known.get(&row) {
            Some(&group) => group,
            None => {
                if out.properties.len() >= u16::MAX as usize {
                    return Err(TooBig);
                }
                let group = out.properties.len() as u16;
                known.insert(row.clone(), group);
                out.bits.extend_from_slice(&row);
                out.properties.push(row_properties(&row, sets.len()));
                group
            }
        };
        let end = if at < events.len() {
            events[at].0
        } else {
            MAX_CODE + 1
        };
        for code in start as usize..(end as usize).min(LOW) {
            out.low[code] = group;
        }
        out.starts.push(start);
        out.groups.push(group);
        if at >= events.len() {
            break;
        }
        start = end;
    }
    out.properties.push(EDGE);
    Ok(out)
}

fn row_properties(row: &[u64], first: usize) -> u8 {
    let mut out = 0;
    let flags = [NEWLINE, RETURN, WORD, WORD_ASCII];
    for i in 0..flags.len() {
        let bit = first + i;
        if row[bit / 64] >> (bit % 64) & 1 != 0 {
            out |= flags[i];
        }
    }
    out
}
