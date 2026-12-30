//! Типы Go: пропуск типа в исходнике и отличие списка типов от индекса.

use crate::c_lexer::is_go_keyword;
use crate::token::{Kind, RECEIVE, Tokens, text};

/// Предел лексем в `[...]`, которые проверяются на список типов: длиннее в
/// настоящем коде не бывает, а предел оставляет время линейным.
const MAX_TYPE_LIST: usize = 256;

/// Может ли с этой лексемы начинаться тип.
fn starts_type(source: &str, tokens: &Tokens, at: usize) -> bool {
    let token = tokens.at(at);
    match token.kind {
        Kind::Ident => {
            let word = text(source, token);
            match word {
                "map" | "chan" | "struct" | "interface" | "func" => true,
                _ => !is_go_keyword(word),
            }
        }
        Kind::Open => token.op == b'[' || token.op == b'(',
        Kind::Punct => token.op == b'*' || token.op == RECEIVE || token.op == b'~',
        _ => false,
    }
}

/// Номер лексемы сразу за типом. Если типа здесь нет, возвращает `from`.
pub fn skip_type(source: &str, tokens: &Tokens, from: usize) -> usize {
    let mut at = from;
    loop {
        if !starts_type(source, tokens, at) {
            return at;
        }
        let token = tokens.at(at);
        match token.kind {
            Kind::Punct => at += 1,
            Kind::Open if token.op == b'(' => return tokens.after(at),
            Kind::Open => at = tokens.after(at),
            _ => match text(source, token) {
                "map" => {
                    at += 1;
                    if tokens.at(at).is_open(b'[') {
                        at = tokens.after(at);
                    }
                }
                "chan" => {
                    at += 1;
                    if tokens.at(at).is_punct(RECEIVE) {
                        at += 1;
                    }
                }
                "struct" | "interface" => {
                    at += 1;
                    if tokens.at(at).is_open(b'{') {
                        at = tokens.after(at);
                    }
                    return at;
                }
                "func" => {
                    at = at + 1;
                    if tokens.at(at).is_open(b'(') {
                        at = tokens.after(at);
                    }
                    if tokens.at(at).is_open(b'(') {
                        return tokens.after(at);
                    }
                }
                _ => return skip_named(tokens, at),
            },
        }
    }
}

/// `Name`, `pkg.Name`, `Name[T]`.
fn skip_named(tokens: &Tokens, from: usize) -> usize {
    let mut at = from + 1;
    if tokens.at(at).is_punct(b'.') && tokens.at(at + 1).kind == Kind::Ident {
        at += 2;
    }
    if tokens.at(at).is_open(b'[') {
        at = tokens.after(at);
    }
    at
}

/// В скобках `open` стоит список типов (`[int, T]`), а не индекс (`[i+1]`).
/// Одно имя подходит и туда, и туда; грамматика tree-sitter читает его как тип.
pub fn is_type_list(source: &str, tokens: &Tokens, open: usize) -> bool {
    let close = tokens.partner(open);
    if close <= open + 1 || close > open + MAX_TYPE_LIST || !tokens.at(close).is_close(b']') {
        return false;
    }
    type_list(source, tokens, open + 1, close, 0)
}

/// Видно ли по записи `[...]`, что внутри типы, а не индекс: `f[int](x)`,
/// `f[*Row](x)`, но не `hooks[i](x)`.
pub fn names_types(source: &str, tokens: &Tokens, open: usize) -> bool {
    if !is_type_list(source, tokens, open) {
        return false;
    }
    let close = tokens.partner(open);
    let mut at = open + 1;
    while at < close {
        let token = tokens.at(at);
        if token.kind == Kind::Open {
            return true;
        }
        if token.kind == Kind::Ident {
            let word = text(source, token);
            if word.starts_with(char::is_uppercase) || is_basic_type(word) {
                return true;
            }
        }
        at += 1;
    }
    false
}

/// Предопределённый тип либо слово, с которого начинается запись типа.
fn is_basic_type(word: &str) -> bool {
    matches!(
        word,
        "any"
            | "bool"
            | "byte"
            | "chan"
            | "comparable"
            | "complex128"
            | "complex64"
            | "error"
            | "float32"
            | "float64"
            | "func"
            | "int"
            | "int16"
            | "int32"
            | "int64"
            | "int8"
            | "interface"
            | "map"
            | "rune"
            | "string"
            | "struct"
            | "uint"
            | "uint16"
            | "uint32"
            | "uint64"
            | "uint8"
            | "uintptr"
    )
}

/// Типы через запятую (или `|`) ровно до `end`.
fn type_list(source: &str, tokens: &Tokens, from: usize, end: usize, depth: usize) -> bool {
    let mut at = from;
    loop {
        at = match strict_type(source, tokens, at, end, depth) {
            Some(next) => next,
            None => return false,
        };
        if at == end {
            return true;
        }
        if !(tokens.at(at).is_punct(b',') || tokens.at(at).is_punct(b'|')) {
            return false;
        }
        at += 1;
        if at == end {
            return true;
        }
    }
}

/// Разбирает один тип без допущений; `None` — это не тип.
fn strict_type(
    source: &str,
    tokens: &Tokens,
    from: usize,
    end: usize,
    depth: usize,
) -> Option<usize> {
    if depth > 32 {
        return None;
    }
    let mut at = from;
    loop {
        if at >= end {
            return None;
        }
        let token = tokens.at(at);
        match token.kind {
            Kind::Punct if token.op == b'*' || token.op == b'~' => at += 1,
            Kind::Open if token.op == b'[' => at = tokens.after(at),
            Kind::Open if token.op == b'(' => {
                let close = tokens.partner(at);
                if close >= end || strict_type(source, tokens, at + 1, close, depth + 1)? != close {
                    return None;
                }
                return Some(close + 1);
            }
            Kind::Ident => {
                let word = text(source, token);
                match word {
                    "nil" | "true" | "false" | "iota" | "new" | "make" => return None,
                    "map" | "chan" | "struct" | "interface" | "func" => {
                        return Some(skip_type(source, tokens, at));
                    }
                    _ => {}
                }
                if is_go_keyword(word) {
                    return None;
                }
                return named_type(source, tokens, at, end, depth);
            }
            _ => return None,
        }
    }
}

fn named_type(
    source: &str,
    tokens: &Tokens,
    from: usize,
    end: usize,
    depth: usize,
) -> Option<usize> {
    let mut at = from + 1;
    if tokens.at(at).is_punct(b'.') && tokens.at(at + 1).kind == Kind::Ident {
        at += 2;
    }
    if tokens.at(at).is_open(b'[') {
        let close = tokens.partner(at);
        if close >= end || !type_list(source, tokens, at + 1, close, depth + 1) {
            return None;
        }
        at = close + 1;
    }
    Some(at)
}
