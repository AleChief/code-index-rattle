//! Лексер для Go и Java: у них общие комментарии, скобки и знаки.

use crate::token::{
    ARROW, AUGMENTED, Builder, DEFINE, ELLIPSIS, Kind, OTHER, RECEIVE, REFERENCE, Tokens, byte,
    char_len, ident_end, number_end, slice, starts_ident, wide_space,
};

struct Lexer {
    go: bool,
    at: usize,
    /// Go: перевод строки здесь означает `;`.
    ends: bool,
    out: Builder,
}

impl Lexer {
    fn push(&mut self, kind: Kind, op: u8, end: usize, ends: bool) {
        self.out.push(kind, op, self.at, end, 0);
        self.at = end;
        self.ends = ends;
    }
}

pub fn lex(source: &str, go: bool) -> Tokens {
    let bytes = source.as_bytes();
    let mut lexer = Lexer {
        go,
        at: 0,
        ends: false,
        out: Builder::new(),
    };
    while lexer.at < bytes.len() {
        step(source, bytes, &mut lexer);
    }
    if go && lexer.ends {
        lexer.push(Kind::Newline, 0, bytes.len(), false);
    }
    lexer.out.finish(bytes.len())
}

fn step(source: &str, bytes: &[u8], lexer: &mut Lexer) {
    let at = lexer.at;
    let c = bytes[at];
    let next = byte(bytes, at + 1);
    match c {
        b'\n' if lexer.go && lexer.ends => lexer.push(Kind::Newline, 0, at + 1, false),
        b'\n' | b' ' | b'\t' | b'\r' | 0x0b | 0x0c => lexer.at = at + 1,
        b'/' if next == b'/' || next == b'*' => comment(bytes, lexer, next == b'*'),
        b'"' | b'\'' => {
            let end = string_end(bytes, at, lexer.go);
            lexer.push(Kind::Text, 0, end, true);
        }
        b'`' if lexer.go => {
            let mut end = at + 1;
            while end < bytes.len() && bytes[end] != b'`' {
                end += 1;
            }
            if end < bytes.len() {
                end += 1;
            }
            lexer.push(Kind::Text, 0, end, true);
        }
        b'(' | b'[' | b'{' => lexer.push(Kind::Open, c, at + 1, false),
        b')' | b']' | b'}' => lexer.push(Kind::Close, c, at + 1, true),
        _ => {
            if c >= 0x80 && wide_space(bytes, at) {
                lexer.at = at + char_len(c);
            } else if c.is_ascii_digit() || (c == b'.' && next.is_ascii_digit()) {
                lexer.push(Kind::Number, 0, number_end(bytes, at), true);
            } else if starts_ident(c, !lexer.go) {
                let end = ident_end(bytes, at, !lexer.go);
                word(source, bytes, lexer, end);
            } else {
                sign(bytes, lexer);
            }
        }
    }
}

fn comment(bytes: &[u8], lexer: &mut Lexer, block: bool) {
    let mut end = lexer.at + 2;
    if block {
        while end < bytes.len() && !(bytes[end] == b'*' && byte(bytes, end + 1) == b'/') {
            end += 1;
        }
        end = if end < bytes.len() {
            end + 2
        } else {
            bytes.len()
        };
    } else {
        while end < bytes.len() && bytes[end] != b'\n' {
            end += 1;
        }
    }
    // `ends` остаётся: комментарий не отменяет `;` в конце строки.
    lexer.out.note(lexer.at, end);
    lexer.at = end;
}

/// Конец строки или символа в кавычках. Незакрытые кончаются с концом строки
/// файла, текстовый блок Java — с концом файла.
fn string_end(bytes: &[u8], start: usize, go: bool) -> usize {
    let quote = bytes[start];
    let block =
        !go && quote == b'"' && byte(bytes, start + 1) == b'"' && byte(bytes, start + 2) == b'"';
    let mut at = if block { start + 3 } else { start + 1 };
    while at < bytes.len() {
        let c = bytes[at];
        if c == b'\\' {
            at += 2;
            continue;
        }
        if block {
            if c == b'"' && byte(bytes, at + 1) == b'"' && byte(bytes, at + 2) == b'"' {
                return at + 3;
            }
        } else if c == quote {
            return at + 1;
        } else if c == b'\n' {
            return at;
        }
        at += 1;
    }
    bytes.len()
}

fn word(source: &str, bytes: &[u8], lexer: &mut Lexer, end: usize) {
    let at = lexer.at;
    if !lexer.go {
        lexer.push(Kind::Ident, 0, end, false);
        return;
    }
    let word = slice(source, at, end);
    if word == "func"
        && lexer.out.depth() > 0
        && (at == 0 || bytes[at - 1] == b'\n')
        && declares_function(bytes, end)
    {
        // Объявления функций не вкладываются: скобку выше забыли закрыть.
        lexer.out.reset();
        lexer.push(Kind::Newline, 0, at, false);
    }
    let ends = match word {
        "break" | "continue" | "fallthrough" | "return" => true,
        _ => !is_go_keyword(word),
    };
    lexer.push(Kind::Ident, 0, end, ends);
}

/// После `func` стоит имя функции или получатель метода, а не литерал.
fn declares_function(bytes: &[u8], after_func: usize) -> bool {
    let mut at = skip_spaces(bytes, after_func);
    if byte(bytes, at) == b'(' {
        while at < bytes.len() && bytes[at] != b')' && bytes[at] != b'\n' {
            at += 1;
        }
        if byte(bytes, at) != b')' {
            return false;
        }
        at = skip_spaces(bytes, at + 1);
    }
    if !starts_ident(byte(bytes, at), false) {
        return false;
    }
    let after = byte(bytes, ident_end(bytes, at, false));
    after == b'(' || after == b'['
}

fn skip_spaces(bytes: &[u8], from: usize) -> usize {
    let mut at = from;
    while byte(bytes, at) == b' ' || byte(bytes, at) == b'\t' {
        at += 1;
    }
    at
}

pub fn is_go_keyword(word: &str) -> bool {
    match word {
        "break" | "case" | "chan" | "const" | "continue" | "default" | "defer" | "else"
        | "fallthrough" | "for" | "func" | "go" | "goto" | "if" | "import" | "interface"
        | "map" | "package" | "range" | "return" | "select" | "struct" | "switch" | "type"
        | "var" => true,
        _ => false,
    }
}

fn sign(bytes: &[u8], lexer: &mut Lexer) {
    let at = lexer.at;
    let go = lexer.go;
    let c = bytes[at];
    let second = byte(bytes, at + 1);
    let third = byte(bytes, at + 2);
    let (op, size) = match (c, second, third) {
        (b'.', b'.', b'.') => (ELLIPSIS, 3),
        (b':', b'=', _) if go => (DEFINE, 2),
        (b'<', b'-', _) if go => (RECEIVE, 2),
        (b'-', b'>', _) if !go => (ARROW, 2),
        (b':', b':', _) if !go => (REFERENCE, 2),
        (b'<', b'<', b'=') => (AUGMENTED, 3),
        (b'&', b'^', b'=') if go => (AUGMENTED, 3),
        (b'=' | b'!' | b'<' | b'>', b'=', _) => (OTHER, 2),
        (b'+', b'+', _) | (b'-', b'-', _) => (OTHER, 2),
        (b'&', b'&', _) | (b'|', b'|', _) => (OTHER, 2),
        (b'+' | b'-' | b'*' | b'/' | b'%' | b'&' | b'|' | b'^', b'=', _) => (AUGMENTED, 2),
        (b'=' | b':' | b';' | b',' | b'.' | b'*' | b'@' | b'<' | b'>' | b'&' | b'?', _, _) => {
            (c, 1)
        }
        (b'~' | b'|' | b'-', _, _) => (c, 1),
        _ => (OTHER, 1),
    };
    let ends = size == 2 && op == OTHER && c == second && (c == b'+' || c == b'-');
    lexer.push(Kind::Punct, op, at + size, ends);
}
