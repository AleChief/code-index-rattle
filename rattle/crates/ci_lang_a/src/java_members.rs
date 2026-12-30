//! Java: пропуск модификаторов, аннотаций и типов по лексемам.

use crate::token::{Kind, Token, Tokens, is_word, text};

/// Предел лексем в `<...>`: длиннее аргументы типа не бывают, а предел оставляет
/// время линейным на файле из одних `<`.
const MAX_ANGLE: usize = 512;

/// Слова, которые не могут быть именем типа или переменной.
pub fn is_keyword(word: &str) -> bool {
    match word {
        "abstract" | "assert" | "break" | "case" | "catch" | "class" | "continue" | "default"
        | "do" | "else" | "extends" | "final" | "finally" | "for" | "if" | "implements"
        | "import" | "instanceof" | "interface" | "native" | "new" | "package" | "private"
        | "protected" | "public" | "return" | "static" | "strictfp" | "super" | "switch"
        | "synchronized" | "this" | "throw" | "throws" | "transient" | "try" | "volatile"
        | "while" | "goto" | "true" | "false" | "null" => true,
        _ => false,
    }
}

/// Имя: слово, но не ключевое.
pub fn is_name(source: &str, token: Token) -> bool {
    token.kind == Kind::Ident && !is_keyword(text(source, token))
}

/// Конец аннотации `@a.B(...)`, которая начинается в `at`.
pub fn skip_annotation(tokens: &Tokens, at: usize) -> usize {
    let mut next = at + 1;
    if tokens.at(next).kind == Kind::Ident {
        next += 1;
        while tokens.at(next).is_punct(b'.') && tokens.at(next + 1).kind == Kind::Ident {
            next += 2;
        }
    }
    if tokens.at(next).is_open(b'(') {
        return tokens.after(next);
    }
    next
}

/// Пропускает аннотации. Без них возвращает `from`.
pub fn skip_annotations(source: &str, tokens: &Tokens, from: usize) -> usize {
    let mut at = from;
    loop {
        if !tokens.at(at).is_punct(b'@') || is_word(source, tokens.at(at + 1), "interface") {
            return at;
        }
        at = skip_annotation(tokens, at);
    }
}

fn is_modifier(source: &str, tokens: &Tokens, at: usize) -> bool {
    let token = tokens.at(at);
    if token.kind != Kind::Ident {
        return false;
    }
    let next = tokens.at(at + 1);
    match text(source, token) {
        "public" | "protected" | "private" | "abstract" | "static" | "final" | "strictfp"
        | "native" | "transient" | "volatile" => true,
        // `synchronized (x) {` и `default:` — не модификаторы.
        "synchronized" => !next.is_open(b'('),
        "default" => next.kind == Kind::Ident || next.is_punct(b'@') || next.is_punct(b'<'),
        "sealed" => next.kind == Kind::Ident,
        _ => false,
    }
}

/// Лексема за модификаторами и аннотациями; `from`, если их нет.
pub fn skip_modifiers(source: &str, tokens: &Tokens, from: usize) -> usize {
    let mut at = from;
    loop {
        if tokens.at(at).is_punct(b'@') && !is_word(source, tokens.at(at + 1), "interface") {
            at = skip_annotation(tokens, at);
        } else if is_modifier(source, tokens, at) {
            at += 1;
        } else if is_word(source, tokens.at(at), "non")
            && tokens.at(at + 1).is_punct(b'-')
            && is_word(source, tokens.at(at + 2), "sealed")
        {
            at += 3;
        } else {
            return at;
        }
    }
}

/// Лексема за `<...>`; `at`, если это не аргументы типа.
pub fn skip_angle(tokens: &Tokens, at: usize) -> usize {
    let mut depth = 0;
    let mut next = at;
    while next < at + MAX_ANGLE {
        let token = tokens.at(next);
        match token.kind {
            Kind::Ident => {}
            Kind::Open => {
                next = tokens.after(next);
                continue;
            }
            Kind::Punct => match token.op {
                b'<' => depth += 1,
                b'>' => {
                    depth -= 1;
                    if depth == 0 {
                        return next + 1;
                    }
                }
                b',' | b'.' | b'?' | b'&' | b'@' => {}
                _ => return at,
            },
            _ => return at,
        }
        next += 1;
    }
    at
}

/// Имя типа с точками и аргументами: `a.B<C>.D`. Без `[]`.
pub fn skip_named(source: &str, tokens: &Tokens, from: usize) -> usize {
    if !is_name(source, tokens.at(from)) {
        return from;
    }
    let mut at = from + 1;
    loop {
        let token = tokens.at(at);
        if token.is_punct(b'<') {
            let end = skip_angle(tokens, at);
            if end == at {
                return at;
            }
            at = end;
        } else if token.is_punct(b'.') {
            let next = skip_annotations(source, tokens, at + 1);
            if !is_name(source, tokens.at(next)) {
                return at;
            }
            at = next + 1;
        } else {
            return at;
        }
    }
}

/// Последнее имя в `a.B<C>.D`; `from`, если имени здесь нет.
pub fn last_name(source: &str, tokens: &Tokens, from: usize) -> usize {
    let mut last = from;
    while is_name(source, tokens.at(last)) {
        let mut dot = last + 1;
        if tokens.at(dot).is_punct(b'<') {
            dot = skip_angle(tokens, dot);
        }
        if !tokens.at(dot).is_punct(b'.') {
            return last;
        }
        let next = skip_annotations(source, tokens, dot + 1);
        if !is_name(source, tokens.at(next)) {
            return last;
        }
        last = next;
    }
    last
}

/// Пустые `[]` после типа или имени, в том числе с аннотациями.
pub fn skip_dimensions(source: &str, tokens: &Tokens, from: usize) -> usize {
    let mut at = from;
    loop {
        let next = skip_annotations(source, tokens, at);
        if !tokens.at(next).is_open(b'[') || !tokens.at(next + 1).is_close(b']') {
            return at;
        }
        at = next + 2;
    }
}

/// Тип целиком; `from`, если типа здесь нет.
pub fn skip_type(source: &str, tokens: &Tokens, from: usize) -> usize {
    let at = skip_named(source, tokens, from);
    if at == from {
        return from;
    }
    skip_dimensions(source, tokens, at)
}

/// Типы через запятую, каждый может начинаться с аннотаций.
pub fn skip_type_list(source: &str, tokens: &Tokens, from: usize) -> usize {
    let mut at = from;
    loop {
        let start = skip_annotations(source, tokens, at);
        let end = skip_type(source, tokens, start);
        if end == start {
            return at;
        }
        let comma = end;
        if !tokens.at(comma).is_punct(b',') {
            return end;
        }
        at = comma + 1;
    }
}

/// Конец инструкции или поля: `;`, чужая закрывающая скобка или конец файла.
pub fn statement_end(tokens: &Tokens, from: usize) -> usize {
    let mut at = from;
    loop {
        let token = tokens.at(at);
        match token.kind {
            Kind::End | Kind::Close => return at,
            Kind::Punct if token.op == b';' => return at,
            Kind::Open => at = tokens.after(at),
            _ => at += 1,
        }
    }
}

/// С этой лексемы (после модификаторов) начинается объявление типа?
pub fn declares_type(source: &str, tokens: &Tokens, at: usize) -> bool {
    let token = tokens.at(at);
    if token.is_punct(b'@') {
        return is_word(source, tokens.at(at + 1), "interface");
    }
    if token.kind != Kind::Ident || tokens.at(at + 1).kind != Kind::Ident {
        return false;
    }
    match text(source, token) {
        "class" | "interface" | "enum" => true,
        "record" => {
            let after = tokens.at(at + 2);
            after.is_open(b'(') || after.is_punct(b'<')
        }
        _ => false,
    }
}
