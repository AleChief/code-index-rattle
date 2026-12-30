//! Импорты Rust: каждое имя из `use` — отдельный импорт.
//!
//! Группы раскрываются: `use std::{fs, io::{self, Read as R}, path::*};` даёт четыре
//! импорта. Повторяет `collect_use` из `parser/rust_lang.rs` оригинала; вложенность
//! групп держится в явном стеке.

use crate::rust_lexer::{T, Token, is_name};
use crate::text::{MAX_MODULE, cut, slice};
use crate::tree::NONE;

/// Одно имя: путь целиком (`std::io::Read`, `std::path::*`) и псевдоним.
#[derive(Debug, Clone)]
pub struct Import {
    pub path: String,
    pub alias: Option<String>,
}

/// Открытая группа `путь::{…}`.
struct Group {
    close: usize,
    /// Путь перед скобкой. Его повторяет каждое имя группы, поэтому он не длиннее
    /// `MAX_MODULE` байт.
    prefix: String,
}

fn kind_at(tokens: &[Token], at: usize) -> T {
    match tokens.get(at) {
        Some(token) => token.kind,
        None => T::Eof,
    }
}

/// Путь `path` внутри группы; `io::{self}` — это сам `io`.
fn full_path(prefix: &str, path: &str) -> String {
    if prefix.is_empty() {
        return path.to_string();
    }
    if path.is_empty() || path == "self" {
        return prefix.to_string();
    }
    format!("{prefix}::{path}")
}

/// Имена пути `a::b` с токена `at`: где кончается его текст и на каком токене встали.
/// Останавливается перед `::`, за которым не имя.
fn path_end(tokens: &[Token], from: usize) -> (usize, usize) {
    let mut at = from;
    let mut end = match tokens.get(from) {
        Some(token) => token.start,
        None => 0,
    };
    if kind_at(tokens, at) == T::PathSep && is_part(tokens, at + 1) {
        at += 1;
    }
    while is_part(tokens, at) {
        if kind_at(tokens, at) == T::Dollar {
            at += 1;
        }
        end = match tokens.get(at) {
            Some(token) => token.end,
            None => end,
        };
        at += 1;
        if kind_at(tokens, at) != T::PathSep || !is_part(tokens, at + 1) {
            break;
        }
        at += 1;
    }
    (end, at)
}

/// Часть пути: имя, `crate`, `super`, `self` или `$имя`.
fn is_part(tokens: &[Token], at: usize) -> bool {
    let kind = kind_at(tokens, at);
    is_name(kind)
        || matches!(kind, T::Crate | T::Super | T::SelfValue)
        || (kind == T::Dollar
            && (is_name(kind_at(tokens, at + 1)) || kind_at(tokens, at + 1) == T::Crate))
}

/// Импорты из того, что стоит между `use` и `;`: токены от `from` до `to`.
pub fn use_imports(source: &str, tokens: &[Token], from: usize, to: usize) -> Vec<Import> {
    let mut found = Vec::new();
    let mut groups: Vec<Group> = Vec::new();
    let mut at = from;
    while at < to {
        if let Some(group) = groups.last() {
            if at >= group.close {
                at = group.close + 1;
                let _ = groups.pop();
                continue;
            }
        }
        let prefix = match groups.last() {
            Some(group) => group.prefix.as_str(),
            None => "",
        };
        let start = match tokens.get(at) {
            Some(token) => token.start,
            None => return found,
        };
        let (end, mut next) = path_end(tokens, at);
        let path = slice(source, start, end);
        if kind_at(tokens, next) == T::PathSep {
            next += 1;
        }
        match kind_at(tokens, next) {
            T::LBrace => {
                let close = match tokens.get(next) {
                    Some(token) if token.pair != NONE && token.pair < to => token.pair,
                    _ => to,
                };
                let prefix = cut(full_path(prefix, path).as_str(), MAX_MODULE).to_string();
                groups.push(Group { close, prefix });
                at = next + 1;
                continue;
            }
            T::Star => {
                found.push(Import {
                    path: format!("{}::*", full_path(prefix, path)),
                    alias: None,
                });
                next += 1;
            }
            _ if !path.is_empty() => {
                let mut alias = None;
                if kind_at(tokens, next) == T::As {
                    if let Some(name) = tokens.get(next + 1) {
                        if is_name(name.kind) {
                            alias = Some(slice(source, name.start, name.end).to_string());
                        }
                    }
                }
                found.push(Import {
                    path: full_path(prefix, path),
                    alias,
                });
            }
            _ => {}
        }
        // До следующего имени группы: остаток мусора пропускается.
        while next < to && !matches!(kind_at(tokens, next), T::Comma | T::RBrace) {
            next += 1;
        }
        if kind_at(tokens, next) == T::Comma {
            next += 1;
        }
        at = if next > at { next } else { at + 1 };
    }
    found
}
