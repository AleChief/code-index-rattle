//! Вызовы внутри макросов Rust: `assert_eq!(f(), 1)`, `vec![f()]`.
//!
//! Дерева выражений внутри макроса нет, поэтому вызов узнаётся по записи: имя, за
//! которым сразу идут круглые скобки. Повторяет `visit_macro_tokens` из
//! `parser/rust_lang.rs` оригинала. Похожее на вызов, но не вызов:
//! - `matches!(v, Some(x))` — имена с заглавной буквы: образец неотличим от конструктора;
//! - `fn name(..)` и `macro_rules! name (..)` — объявления;
//! - `#name(..)` — подстановка в `quote!`;
//! - `#[cfg(any(..))]` — атрибут.

use crate::rust_lexer::{Comment, T, Token};
use crate::text::slice;
use crate::tree::NONE;
use ci_base::types::MAX_VISIT_DEPTH;

/// Что стоит перед токеном; остальное не различается.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Before {
    Other,
    Fn,
    Hash,
    Bang,
    Name,
}

#[derive(Debug, Clone, Copy)]
struct Level {
    close: usize,
    last: Before,
    previous: Before,
}

impl Level {
    fn shift(&mut self, now: Before) {
        self.previous = self.last;
        self.last = now;
    }

    /// `#[…]` или `#![…]`.
    fn is_attribute(&self) -> bool {
        self.last == Before::Hash || (self.last == Before::Bang && self.previous == Before::Hash)
    }

    /// `fn имя(…)`, `macro_rules! имя (…)` или `#имя(…)`.
    fn is_not_call(&self) -> bool {
        self.last == Before::Fn
            || self.last == Before::Hash
            || (self.last == Before::Bang && self.previous == Before::Name)
    }
}

/// Слова, которые внутри макроса грамматика отдаёт своими узлами: встроенные типы.
fn is_primitive(text: &str) -> bool {
    matches!(
        text,
        "u8" | "i8"
            | "u16"
            | "i16"
            | "u32"
            | "i32"
            | "u64"
            | "i64"
            | "u128"
            | "i128"
            | "isize"
            | "usize"
            | "f32"
            | "f64"
            | "bool"
            | "str"
            | "char"
    )
}

/// Имя ли это. `default` и `union` — слова языка только в объявлениях, а
/// `T::default()` и `a.union(b)` — вызовы.
fn is_name(kind: T, text: &str) -> bool {
    match kind {
        T::Default | T::Union | T::Raw | T::Try => true,
        T::Ident => !is_primitive(text),
        _ => false,
    }
}

/// Слова языка, которые бывают после знака `'`: `'static`.
fn is_word_after_quote(text: &str) -> bool {
    matches!(text, "static" | "async" | "await" | "const" | "self" | "")
}

/// Сколько комментариев стоит прямо перед токеном `at`; больше двух не различается.
fn comments_before(tokens: &[Token], comments: &[Comment], at: usize) -> usize {
    let mut last = match tokens.get(at) {
        Some(token) => token.comment,
        None => return 0,
    };
    let mut count = 0;
    while count < 2 {
        match comments.get(last) {
            Some(comment) if comment.token == at => count += 1,
            _ => break,
        }
        if last == 0 {
            break;
        }
        last -= 1;
    }
    count
}

/// Начинаются ли сразу за токеном `at` круглые скобки.
fn has_arguments(tokens: &[Token], comments: &[Comment], at: usize) -> bool {
    match tokens.get(at + 1) {
        Some(next) => next.kind == T::LParen && comments_before(tokens, comments, at + 1) == 0,
        None => false,
    }
}

/// Вызовы внутри скобки `open`: начало и конец каждого имени. Второе значение —
/// часть макроса вложена глубже предела и пропущена. `rules` — это правая часть
/// правила `macro_rules!`: там `$имя` — переменная макроса, а не вызов.
pub fn macro_calls(
    source: &str,
    tokens: &[Token],
    comments: &[Comment],
    open: usize,
    depth: usize,
    rules: bool,
) -> (Vec<(usize, usize)>, bool) {
    let mut calls = Vec::new();
    let mut too_deep = false;
    let mut levels: Vec<Level> = Vec::new();
    let mut at = open;
    while let Some(&token) = tokens.get(at) {
        if let Some(level) = levels.last_mut() {
            if at >= level.close {
                at = level.close + 1;
                levels.pop();
                if levels.is_empty() {
                    break;
                }
                continue;
            }
            for _ in 0..comments_before(tokens, comments, at) {
                level.shift(Before::Other);
            }
        }
        if matches!(token.kind, T::LParen | T::LBracket | T::LBrace) {
            let mut inside = token.pair != NONE;
            let deep = levels.len();
            if let Some(level) = levels.last_mut() {
                if token.kind == T::LBracket && level.is_attribute() {
                    inside = false;
                }
                level.shift(Before::Other);
            }
            if inside && depth + deep > MAX_VISIT_DEPTH {
                too_deep = true;
                inside = false;
            }
            if inside {
                levels.push(Level {
                    close: token.pair,
                    last: Before::Other,
                    previous: Before::Other,
                });
            } else if token.pair != NONE && token.pair > at {
                at = token.pair;
            }
            at += 1;
            if levels.is_empty() {
                break;
            }
            continue;
        }
        let Some(level) = levels.last_mut() else {
            break;
        };
        let quote = usize::from(token.kind == T::Lifetime);
        if quote == 1 {
            // Знак `'` грамматика отдаёт отдельно от имени.
            level.shift(Before::Other);
        }
        let start = token.start + quote;
        let text = slice(source, start, token.end);
        let variable = rules && at > 0 && tokens[at - 1].kind == T::Dollar;
        let named = !variable
            && if quote == 1 {
                !is_word_after_quote(text) && !is_primitive(text)
            } else {
                is_name(token.kind, text)
            };
        if named
            && has_arguments(tokens, comments, at)
            && !text.starts_with(char::is_uppercase)
            && !level.is_not_call()
        {
            calls.push((start, token.end));
        }
        level.shift(match token.kind {
            // `$fn` — переменная макроса, а не слово языка.
            _ if variable => Before::Other,
            T::Fn => Before::Fn,
            T::Hash => Before::Hash,
            T::Bang => Before::Bang,
            _ if named => Before::Name,
            _ => Before::Other,
        });
        at += 1;
    }
    (calls, too_deep)
}
