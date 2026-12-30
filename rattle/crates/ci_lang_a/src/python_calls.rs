//! Вызовы в выражениях Python.

use crate::chain::{Chain, RawCall, Span};
use crate::python::State;
use crate::token::{AUGMENTED, DEFINE, ELLIPSIS, Kind, NONE, Token, Tokens, text};

/// Ключевые слова, которые обрывают выражение. `print`, `match` и `type` — имена.
pub fn is_keyword(word: &str) -> bool {
    match word {
        "and" | "as" | "assert" | "async" | "await" | "break" | "class" | "continue" | "def"
        | "del" | "elif" | "else" | "except" | "finally" | "for" | "from" | "global" | "if"
        | "import" | "in" | "is" | "lambda" | "nonlocal" | "not" | "or" | "pass" | "raise"
        | "return" | "try" | "while" | "with" | "yield" => true,
        _ => false,
    }
}

/// Обрывает ли слово выражение: ключевые слова, кроме `async` и `await` на месте
/// имени (`async = 1`, `await.x`) — до Python 3.7 так было можно, и грамматика
/// это принимает.
pub fn ends_operand(source: &str, tokens: &Tokens, at: usize) -> bool {
    let word = text(source, tokens.at(at));
    let next = tokens.at(at + 1);
    match word {
        "async" => next.kind == Kind::Ident,
        "await" => match next.kind {
            Kind::Punct => !matches!(next.op, b'=' | b'.' | b',' | b':' | DEFINE | AUGMENTED),
            Kind::Close | Kind::Newline | Kind::End => false,
            _ => true,
        },
        _ => is_keyword(word),
    }
}

/// Чьи скобки открыли уровень.
#[derive(Clone, Copy, PartialEq)]
enum Role {
    /// Сама инструкция, без скобок.
    Statement,
    Call,
    Subscript,
    /// f-строка.
    Text,
    /// `{ ... }` внутри f-строки.
    Insertion,
    /// Кортеж, список, множество, словарь или просто скобки.
    Display,
}

struct Level {
    role: Role,
    /// Лексема, которая его закроет.
    close: usize,
    chain: Chain,
    /// Начало вызова и имя, если это скобки вызова.
    call: Option<(usize, Span)>,
    /// Сколько `lambda` ещё ждут своего двоеточия.
    lambdas: usize,
}

impl Level {
    fn new(role: Role, close: usize) -> Level {
        Level {
            role,
            close,
            chain: Chain::new(),
            call: None,
            lambdas: 0,
        }
    }

    /// Соседние строки склеиваются в один операнд.
    fn string(&mut self, start: usize) {
        if !(self.chain.active && self.chain.text) {
            self.chain.begin(start, None);
        }
        self.chain.text = true;
    }
}

/// Проходит выражения до конца инструкции (или до двоеточия заголовка) и
/// собирает вызовы. Возвращает номер лексемы, на которой остановился.
pub fn expression(
    source: &str,
    tokens: &Tokens,
    state: &mut State,
    from: usize,
    header: bool,
) -> usize {
    let mut levels = vec![Level::new(Role::Statement, NONE)];
    let mut at = from;
    loop {
        let token = tokens.at(at);
        // Уровни, оборванные чужой скобкой или новой инструкцией.
        while levels.len() > 1 {
            let close = levels[levels.len() - 1].close;
            if close < at || (close == at && token.kind != Kind::Close) {
                levels.pop();
            } else {
                break;
            }
        }
        let top = levels.len() - 1;
        if token.kind == Kind::End || (token.kind == Kind::Newline && top == 0) {
            return at;
        }
        if token.kind == Kind::Punct && top == 0 {
            let ends = token.op == b';' || (token.op == b':' && header && levels[0].lambdas == 0);
            if ends {
                return at;
            }
        }
        state.last_end = token.end;
        match token.kind {
            Kind::Open => open(tokens, &mut levels, at),
            Kind::Close => close(state, &mut levels, at, token),
            Kind::Punct => punct(&mut levels[top], token),
            Kind::Ident => word(source, tokens, &mut levels[top], at, token),
            Kind::Number => levels[top]
                .chain
                .begin(token.start, Some((token.start, token.end))),
            Kind::Text => levels[top].string(token.start),
            _ => {}
        }
        at += 1;
    }
}

fn word(source: &str, tokens: &Tokens, level: &mut Level, at: usize, token: Token) {
    if level.chain.active && level.chain.dot {
        level.chain.member(token.start, token.end);
        return;
    }
    if ends_operand(source, tokens, at) {
        let word = text(source, token);
        if word == "lambda" {
            level.lambdas += 1;
        }
        level.chain.stop();
        return;
    }
    level
        .chain
        .begin(token.start, Some((token.start, token.end)));
}

fn punct(level: &mut Level, token: Token) {
    if token.op == b'.' && level.chain.active {
        level.chain.dot = true;
        return;
    }
    match token.op {
        ELLIPSIS => {
            level.chain.begin(token.start, None);
            return;
        }
        b':' if level.lambdas > 0 => level.lambdas -= 1,
        _ => {}
    }
    level.chain.stop();
}

fn open(tokens: &Tokens, levels: &mut Vec<Level>, at: usize) {
    let token = tokens.at(at);
    let top = levels.len() - 1;
    let level = &mut levels[top];
    let mut next = Level::new(Role::Display, tokens.partner(at));
    next.chain.fresh = !tokens.has_note_before(at + 1);
    if token.op == b'"' {
        level.string(token.start);
        next.role = Role::Text;
    } else if token.op == b'[' && level.chain.active {
        next.role = Role::Subscript;
    } else if token.op == b'(' && level.chain.active && !level.chain.dot {
        next.role = Role::Call;
        next.call = level.chain.name.map(|name: Span| (level.chain.start, name));
    } else {
        if level.role == Role::Text {
            next.role = Role::Insertion;
        }
        level.chain.begin(token.start, None);
    }
    levels.push(next);
}

fn close(state: &mut State, levels: &mut Vec<Level>, at: usize, token: Token) {
    let mut inner: Option<Level> = None;
    while levels.len() > 1 && levels[levels.len() - 1].close == at {
        inner = levels.pop();
    }
    let top = levels.len() - 1;
    let Some(closed) = inner else {
        // Лишняя закрывающая скобка.
        levels[top].chain.stop();
        return;
    };
    if closed.role == Role::Text {
        return;
    }
    let level = &mut levels[top];
    level.chain.value();
    if let Some((start, name)) = closed.call {
        state.calls.push(RawCall {
            start,
            end: token.end,
            caller: state.function,
            name,
        });
    } else if closed.role == Role::Display && token.op == b')' {
        level.chain.name = closed.chain.group_name();
    }
}
