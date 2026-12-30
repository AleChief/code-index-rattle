//! Шаблоны git: `*`, `?`, `[…]`, `**`. Сравнение идёт по байтам, как в git.
//!
//! Вместо возвратов шаблон исполняется множеством достижимых позиций, поэтому
//! время линейно по произведению длин и не растёт экспоненциально.

use crate::clock::{Clock, Meter};

/// `/` не проходит через `*`, `?` и `[…]`, а `**` между косыми — любое число папок.
pub const PATHNAME: u32 = 1;
/// Регистр латиницы не важен.
pub const CASEFOLD: u32 = 2;

enum Token {
    Byte(u8),
    /// Любой байт; `false` — кроме косой черты.
    Any(bool),
    Class(Vec<bool>),
    /// Любая последовательность; `false` — без косых черт.
    Star(bool),
    /// `**/`: ничего или любые папки.
    Folders,
}

pub fn wildmatch(pattern: &[u8], text: &[u8], flags: u32) -> bool {
    wildmatch_until(pattern, text, flags, &mut Meter::new(Clock::default()))
}

/// То же, но не дольше срока: после него ответ — «не подходит».
pub fn wildmatch_until(pattern: &[u8], text: &[u8], flags: u32, meter: &mut Meter) -> bool {
    let tokens = match compile(pattern, flags) {
        Some(tokens) => tokens,
        None => return false,
    };
    let mut now = vec![false; text.len() + 1];
    now[0] = true;
    for token in tokens.iter() {
        if meter.spend(text.len() + 1) {
            return false;
        }
        let mut next = vec![false; text.len() + 1];
        let mut any = false;
        match token {
            Token::Byte(expected) => {
                for at in 0..text.len() {
                    if now[at] && fold(text[at], flags) == *expected {
                        next[at + 1] = true;
                        any = true;
                    }
                }
            }
            Token::Any(slash) => {
                for at in 0..text.len() {
                    if now[at] && (*slash || text[at] != b'/') {
                        next[at + 1] = true;
                        any = true;
                    }
                }
            }
            Token::Class(allowed) => {
                for at in 0..text.len() {
                    if now[at] && allowed[fold(text[at], flags) as usize] {
                        next[at + 1] = true;
                        any = true;
                    }
                }
            }
            Token::Star(slash) => {
                let mut open = false;
                for at in 0..text.len() + 1 {
                    open = open || now[at];
                    if open {
                        next[at] = true;
                        any = true;
                    }
                    if at < text.len() && !*slash && text[at] == b'/' {
                        open = false;
                    }
                }
            }
            Token::Folders => {
                let mut open = false;
                for at in 0..text.len() + 1 {
                    if now[at] || (open && at > 0 && text[at - 1] == b'/') {
                        next[at] = true;
                        any = true;
                    }
                    open = open || now[at];
                }
            }
        }
        if !any {
            return false;
        }
        now = next;
    }
    now[text.len()]
}

fn fold(byte: u8, flags: u32) -> u8 {
    if flags & CASEFOLD != 0 {
        byte.to_ascii_lowercase()
    } else {
        byte
    }
}

/// `None` — шаблон с ошибкой: он не совпадает ни с чем.
fn compile(pattern: &[u8], flags: u32) -> Option<Vec<Token>> {
    let pathname = flags & PATHNAME != 0;
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < pattern.len() {
        match pattern[at] {
            b'\\' => {
                // Байт после обратной черты git сравнивает как есть, без приведения регистра.
                tokens.push(Token::Byte(*pattern.get(at + 1)?));
                at += 2;
            }
            b'?' => {
                tokens.push(Token::Any(!pathname));
                at += 1;
            }
            b'[' => {
                let (class, next) = class(pattern, at + 1, flags)?;
                tokens.push(Token::Class(class));
                at = next;
            }
            b'*' => {
                let start = at;
                while at < pattern.len() && pattern[at] == b'*' {
                    at += 1;
                }
                if !pathname {
                    tokens.push(Token::Star(true));
                    continue;
                }
                let bounded = (start == 0 || pattern[start - 1] == b'/')
                    && (at == pattern.len()
                        || pattern[at] == b'/'
                        || (pattern[at] == b'\\' && pattern.get(at + 1) == Some(&b'/')));
                if at - start < 2 || !bounded {
                    tokens.push(Token::Star(false));
                } else if at < pattern.len() && pattern[at] == b'/' {
                    tokens.push(Token::Folders);
                    at += 1;
                } else {
                    tokens.push(Token::Star(true));
                }
            }
            byte => {
                tokens.push(Token::Byte(fold(byte, flags)));
                at += 1;
            }
        }
    }
    Some(tokens)
}

/// Разобрать `[…]`; `at` — сразу после открывающей скобки.
fn class(pattern: &[u8], start: usize, flags: u32) -> Option<(Vec<bool>, usize)> {
    let casefold = flags & CASEFOLD != 0;
    let mut at = start;
    let mut negated = false;
    if matches!(pattern.get(at), Some(b'!') | Some(b'^')) {
        negated = true;
        at += 1;
    }
    let mut set = vec![false; 256];
    let mut previous = 0u8;
    loop {
        let byte = *pattern.get(at)?;
        if byte == b'\\' {
            at += 1;
            let escaped = *pattern.get(at)?;
            set[escaped as usize] = true;
            previous = escaped;
        } else if byte == b'-'
            && previous != 0
            && matches!(pattern.get(at + 1), Some(next) if *next != b']')
        {
            at += 1;
            let mut last = *pattern.get(at)?;
            if last == b'\\' {
                at += 1;
                last = *pattern.get(at)?;
            }
            for value in 0..256usize {
                let byte = value as u8;
                let upper = byte.to_ascii_uppercase();
                let inside = byte >= previous && byte <= last;
                if inside || (casefold && upper >= previous && upper <= last) {
                    set[value] = true;
                }
            }
            previous = 0;
        } else if byte == b'[' && pattern.get(at + 1) == Some(&b':') {
            let name = at + 2;
            let mut end = name;
            while *pattern.get(end)? != b']' {
                end += 1;
            }
            if end > name && pattern[end - 1] == b':' {
                add_named(&mut set, &pattern[name..end - 1], casefold)?;
                at = end;
                previous = 0;
            } else {
                set[b'[' as usize] = true;
                previous = b'[';
            }
        } else {
            set[byte as usize] = true;
            previous = byte;
        }
        at += 1;
        if *pattern.get(at)? == b']' {
            break;
        }
    }
    if negated {
        for value in 0..256 {
            set[value] = !set[value];
        }
    }
    if flags & PATHNAME != 0 {
        set[b'/' as usize] = false;
    }
    Some((set, at + 1))
}

fn add_named(set: &mut Vec<bool>, name: &[u8], casefold: bool) -> Option<()> {
    for value in 0..128usize {
        let byte = value as u8;
        let space = byte == b' ' || byte == b'\t' || byte == b'\n' || byte == b'\r';
        let inside = match name {
            b"alnum" => byte.is_ascii_alphanumeric(),
            b"alpha" => byte.is_ascii_alphabetic(),
            b"blank" => byte == b' ' || byte == b'\t',
            b"cntrl" => byte < 32 || byte == 127,
            b"digit" => byte.is_ascii_digit(),
            b"graph" => byte > 32 && byte < 127,
            b"lower" => byte.is_ascii_lowercase(),
            b"print" => (32..127).contains(&byte),
            b"punct" => byte.is_ascii_punctuation(),
            b"space" => space,
            b"upper" => byte.is_ascii_uppercase() || (casefold && byte.is_ascii_lowercase()),
            b"xdigit" => byte.is_ascii_hexdigit(),
            _ => return None,
        };
        if inside {
            set[value] = true;
        }
    }
    Some(())
}
