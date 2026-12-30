//! Вызовы: цепочка первичного выражения и сбор найденного.
//!
//! Во всех трёх языках вызов — это `(` сразу после первичного выражения.
//! Приоритеты операций для этого не нужны: любой знак обрывает цепочку, а
//! начало вызова — начало цепочки (`a.b().c()` — два вызова с одним началом).

use crate::token::{MAX_OWNER, NONE, cut, slice};
use ci_base::lines::LineIndex;
use ci_base::types::{ParsedCall, ParsedFunction};

/// Границы имени в байтах.
pub type Span = (usize, usize);

/// Цепочка первичного выражения на одном уровне скобок.
#[derive(Clone, Copy)]
pub struct Chain {
    /// Цепочка начата и ещё не оборвана.
    pub active: bool,
    /// Байт её начала.
    pub start: usize,
    /// Имя, которое вызовет следующая `(`: последнее звено, если это имя.
    pub name: Option<Span>,
    /// Последней лексемой была точка.
    pub dot: bool,
    /// Последним звеном была строка (в Python соседние строки склеиваются).
    pub text: bool,
    /// Сколько имён через точку подряд от начала; 99 — было что-то ещё.
    pub links: usize,
    /// На уровне ещё ничего не было.
    pub fresh: bool,
    /// На уровне пока ровно одна цепочка и больше ничего.
    pub single: bool,
}

impl Chain {
    pub fn new() -> Chain {
        Chain {
            active: false,
            start: 0,
            name: None,
            dot: false,
            text: false,
            links: 99,
            fresh: true,
            single: false,
        }
    }

    /// Начинает новую цепочку; прежняя, если была, кончилась.
    pub fn begin(&mut self, start: usize, name: Option<Span>) {
        self.single = self.fresh;
        self.fresh = false;
        self.active = true;
        self.start = start;
        self.name = name;
        self.dot = false;
        self.text = false;
        self.links = 99;
    }

    /// Начинает цепочку с имени.
    pub fn begin_name(&mut self, start: usize, end: usize) {
        self.begin(start, Some((start, end)));
        self.links = 1;
    }

    /// Знак, запятая или ключевое слово: цепочка оборвана.
    pub fn stop(&mut self) {
        self.active = false;
        self.dot = false;
        self.text = false;
        self.name = None;
        self.fresh = false;
        self.single = false;
    }

    /// Имя после точки.
    pub fn member(&mut self, start: usize, end: usize) {
        self.name = Some((start, end));
        self.dot = false;
        self.text = false;
        if self.links < 99 {
            self.links += 1;
        }
    }

    /// Звено без имени: вызов, индекс, приведение.
    pub fn value(&mut self) {
        self.name = None;
        self.dot = false;
        self.text = false;
        self.links = 99;
    }

    /// Имя, которое видно сквозь скобки: `(name)(...)` вызывает `name`.
    pub fn group_name(&self) -> Option<Span> {
        if self.active && self.single {
            self.name
        } else {
            None
        }
    }
}

/// Найденный вызов, ещё не упорядоченный.
#[derive(Clone, Copy)]
pub struct RawCall {
    pub start: usize,
    pub end: usize,
    /// Номер функции в `ParseResult::functions` или `NONE`.
    pub caller: usize,
    pub name: Span,
}

/// Годится ли строка на роль имени функции — `callee::is_plain_name` оригинала.
fn is_plain_name(text: &str) -> bool {
    let core = text.trim_end_matches(|c: char| c == '?' || c == '!');
    if core.is_empty() {
        return false;
    }
    for c in core.chars() {
        if !(c.is_alphanumeric() || c == '_' || c == '$') {
            return false;
        }
    }
    true
}

/// Упорядочивает вызовы, как обход дерева: по началу, внешний раньше
/// внутреннего, — и переводит их в записи результата.
pub fn finish_calls(
    source: &str,
    lines: &LineIndex,
    functions: &[ParsedFunction],
    mut raw: Vec<RawCall>,
) -> Vec<ParsedCall> {
    raw.sort_by(|a, b| a.start.cmp(&b.start).then(b.end.cmp(&a.end)));
    let mut calls = Vec::with_capacity(raw.len());
    for call in &raw {
        let callee = slice(source, call.name.0, call.name.1);
        if !is_plain_name(callee) {
            continue;
        }
        let caller = match functions.get(call.caller) {
            Some(function) if call.caller != NONE => {
                String::from(cut(function.name.as_str(), MAX_OWNER))
            }
            _ => String::from("<module>"),
        };
        calls.push(ParsedCall {
            caller,
            callee: String::from(callee),
            line: lines.line_of(call.start),
        });
    }
    calls
}
