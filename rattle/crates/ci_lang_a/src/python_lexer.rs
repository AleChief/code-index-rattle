//! Лексер Python: логические строки, отступы, f-строки.
//!
//! Правила отступов и строк повторяют внешний сканер tree-sitter-python
//! (scanner.c): табуляция — 8 колонок, `\r` и `\f` обнуляют отступ.

use crate::token::{
    ARROW, AUGMENTED, Builder, DEFINE, ELLIPSIS, Kind, OTHER, Tokens, byte, char_len, ident_end,
    number_end, slice, starts_ident, wide_space,
};

/// f-строка, внутри которой сейчас лексер.
struct Mode {
    quote: u8,
    triple: bool,
    raw: bool,
    /// Описание формата после `:` в подстановке, а не сама строка.
    format: bool,
    /// Глубина скобок, на которой идёт текст строки.
    depth: usize,
}

struct Lexer {
    at: usize,
    /// До сих пор на строке были одни пробелы.
    line_start: bool,
    indent: usize,
    /// В логической строке уже есть лексемы.
    filled: bool,
    modes: Vec<Mode>,
    out: Builder,
}

impl Lexer {
    fn push(&mut self, kind: Kind, op: u8, end: usize) {
        self.out.push(kind, op, self.at, end, self.indent);
        self.at = end;
        self.line_start = false;
        self.filled = true;
    }

    /// Текст f-строки лексером не разбирается, пока не начнётся подстановка.
    fn in_text(&self) -> bool {
        match self.modes.last() {
            Some(mode) => mode.depth == self.out.depth(),
            None => false,
        }
    }

    /// Мы прямо внутри подстановки `{...}`, не глубже.
    fn in_substitution(&self) -> bool {
        match self.modes.last() {
            Some(mode) => !mode.format && mode.depth + 1 == self.out.depth(),
            None => false,
        }
    }
}

pub fn lex(source: &str) -> Tokens {
    let bytes = source.as_bytes();
    let mut lexer = Lexer {
        at: 0,
        line_start: true,
        indent: 0,
        filled: false,
        modes: Vec::new(),
        out: Builder::new(),
    };
    while lexer.at < bytes.len() {
        if lexer.in_text() {
            text_part(bytes, &mut lexer);
        } else {
            step(source, bytes, &mut lexer);
        }
    }
    if lexer.filled {
        lexer.push(Kind::Newline, 0, bytes.len());
    }
    lexer.out.finish(bytes.len())
}

/// Одна лексема или пробел вне строк.
fn step(source: &str, bytes: &[u8], lexer: &mut Lexer) {
    let at = lexer.at;
    let c = bytes[at];
    match c {
        b'\n' => {
            if lexer.out.depth() == 0 && lexer.filled {
                lexer.push(Kind::Newline, 0, at + 1);
                lexer.filled = false;
            }
            lexer.at = at + 1;
            lexer.line_start = true;
            lexer.indent = 0;
        }
        b' ' | b'\t' | b'\r' | 0x0c | 0x0b => {
            if lexer.line_start {
                match c {
                    b' ' => lexer.indent += 1,
                    b'\t' => lexer.indent += 8,
                    _ => lexer.indent = 0,
                }
            }
            lexer.at = at + 1;
        }
        b'#' => comment(bytes, lexer),
        b'\\' => {
            let next = byte(bytes, at + 1);
            if next == b'\n' || next == b'\r' {
                lexer.at = at + 2;
                if next == b'\r' && byte(bytes, at + 2) == b'\n' {
                    lexer.at = at + 3;
                }
            } else {
                lexer.push(Kind::Punct, OTHER, at + 1);
            }
        }
        b'"' | b'\'' | b'`' => string(bytes, lexer, at),
        b'(' | b'[' | b'{' => lexer.push(Kind::Open, c, at + 1),
        b')' | b']' | b'}' => lexer.push(Kind::Close, c, at + 1),
        _ => word_or_sign(source, bytes, lexer),
    }
}

fn comment(bytes: &[u8], lexer: &mut Lexer) {
    let mut end = lexer.at;
    while end < bytes.len() && bytes[end] != b'\n' {
        end += 1;
    }
    if lexer.out.depth() > 0 {
        // Внутри скобок комментарий ни на что не влияет.
        lexer.out.note(lexer.at, end);
        lexer.at = end;
        return;
    }
    // Комментарий на своей строке не начинает логическую строку.
    let filled = lexer.filled;
    lexer.push(Kind::Comment, u8::from(!filled), end);
    lexer.filled = filled;
}

fn word_or_sign(source: &str, bytes: &[u8], lexer: &mut Lexer) {
    let at = lexer.at;
    let c = bytes[at];
    if c >= 0x80 && wide_space(bytes, at) {
        lexer.at = at + char_len(c);
        return;
    }
    if c.is_ascii_digit() || (c == b'.' && byte(bytes, at + 1).is_ascii_digit()) {
        let end = number_end(bytes, at);
        lexer.push(Kind::Number, 0, end);
        return;
    }
    if starts_ident(c, false) {
        let end = ident_end(bytes, at, false);
        let quote = byte(bytes, end);
        if (quote == b'"' || quote == b'\'' || quote == b'`') && is_prefix(bytes, at, end) {
            string(bytes, lexer, end);
            return;
        }
        if lexer.line_start && lexer.out.depth() > 0 && never_in_brackets(slice(source, at, end)) {
            // Слово начинает новую инструкцию, значит, скобка выше не закрыта.
            lexer.out.reset();
            lexer.modes.clear();
            let indent = lexer.indent;
            lexer.out.push(Kind::Newline, 0, at, at, indent);
        }
        lexer.push(Kind::Ident, 0, end);
        return;
    }
    sign(bytes, lexer);
}

/// Все буквы до кавычки — приставки строки (`rb"..."`, `f'...'`).
fn is_prefix(bytes: &[u8], start: usize, end: usize) -> bool {
    let mut at = start;
    while at < end {
        match bytes[at] | 0x20 {
            b'f' | b't' | b'r' | b'b' | b'u' => {}
            _ => return false,
        }
        at += 1;
    }
    true
}

/// Слова, которые в исправном коде не бывают внутри скобок.
fn never_in_brackets(word: &str) -> bool {
    match word {
        "def" | "class" | "return" | "import" | "while" | "try" | "except" | "finally"
        | "raise" | "with" | "elif" | "pass" | "break" | "continue" | "global" | "nonlocal"
        | "del" | "assert" => true,
        _ => false,
    }
}

fn sign(bytes: &[u8], lexer: &mut Lexer) {
    let at = lexer.at;
    let c = bytes[at];
    let second = byte(bytes, at + 1);
    let third = byte(bytes, at + 2);
    if lexer.in_substitution() {
        if c == b':' && second != b'=' {
            let depth = lexer.out.depth();
            lexer.push(Kind::Punct, OTHER, at + 1);
            let (quote, triple) = match lexer.modes.last() {
                Some(mode) => (mode.quote, mode.triple),
                None => (b'"', false),
            };
            lexer.modes.push(Mode {
                quote,
                triple,
                raw: true,
                format: true,
                depth,
            });
            return;
        }
        if c == b'!' && second.is_ascii_lowercase() {
            lexer.push(Kind::Punct, OTHER, at + 2);
            return;
        }
    }
    let (op, size) = match (c, second, third) {
        (b'.', b'.', b'.') => (ELLIPSIS, 3),
        (b':', b'=', _) => (DEFINE, 2),
        (b'-', b'>', _) => (ARROW, 2),
        (b'=', b'=', _) | (b'!', b'=', _) | (b'<', b'=', _) | (b'>', b'=', _) => (OTHER, 2),
        (b'*', b'*', b'=') | (b'/', b'/', b'=') | (b'<', b'<', b'=') | (b'>', b'>', b'=') => {
            (AUGMENTED, 3)
        }
        (b'+' | b'-' | b'*' | b'/' | b'%' | b'@' | b'&' | b'|' | b'^', b'=', _) => (AUGMENTED, 2),
        (b'*', b'*', _) | (b'/', b'/', _) | (b'<', b'<', _) | (b'>', b'>', _) => (OTHER, 2),
        (b'<', b'>', _) => (OTHER, 2),
        (b'=' | b':' | b';' | b',' | b'.' | b'*' | b'@', _, _) => (c, 1),
        _ => (OTHER, 1),
    };
    lexer.push(Kind::Punct, op, at + size);
}

/// Строка, кавычка которой стоит в `quote_at`; приставка начинается в `lexer.at`.
fn string(bytes: &[u8], lexer: &mut Lexer, quote_at: usize) {
    let quote = bytes[quote_at];
    let mut raw = false;
    let mut format = false;
    let mut at = lexer.at;
    while at < quote_at {
        match bytes[at] | 0x20 {
            b'r' => raw = true,
            b'f' | b't' => format = true,
            _ => {}
        }
        at += 1;
    }
    let triple =
        quote != b'`' && byte(bytes, quote_at + 1) == quote && byte(bytes, quote_at + 2) == quote;
    let body = if triple { quote_at + 3 } else { quote_at + 1 };
    if format {
        lexer.push(Kind::Open, b'"', body);
        let depth = lexer.out.depth();
        lexer.modes.push(Mode {
            quote,
            triple,
            raw,
            format: false,
            depth,
        });
        return;
    }
    let end = plain_end(bytes, body, quote, triple);
    lexer.push(Kind::Text, 0, end);
}

/// Конец обычной строки. Незакрытая кончается с концом строки файла.
fn plain_end(bytes: &[u8], body: usize, quote: u8, triple: bool) -> usize {
    let mut at = body;
    while at < bytes.len() {
        let c = bytes[at];
        if c == b'\\' {
            at += 2;
            if byte(bytes, at - 1) == b'\r' && byte(bytes, at) == b'\n' {
                at += 1;
            }
            continue;
        }
        if c == quote {
            if !triple {
                return at + 1;
            }
            if byte(bytes, at + 1) == quote && byte(bytes, at + 2) == quote {
                return at + 3;
            }
        }
        if c == b'\n' && !triple {
            return at;
        }
        at += 1;
    }
    bytes.len()
}

/// Кусок текста f-строки: до подстановки, до закрывающей кавычки или до конца.
fn text_part(bytes: &[u8], lexer: &mut Lexer) {
    let (quote, triple, raw, format) = match lexer.modes.last() {
        Some(mode) => (mode.quote, mode.triple, mode.raw, mode.format),
        None => return,
    };
    let mut at = lexer.at;
    while at < bytes.len() {
        let c = bytes[at];
        let next = byte(bytes, at + 1);
        if c == b'{' {
            if next == b'{' && !format {
                at += 2;
                continue;
            }
            lexer.at = at;
            lexer.push(Kind::Open, b'{', at + 1);
            return;
        }
        if c == b'}' {
            if format {
                lexer.at = at;
                lexer.modes.pop();
                return;
            }
            at += if next == b'}' { 2 } else { 1 };
            continue;
        }
        if c == b'\\' {
            at += escape_len(bytes, at, quote, raw);
            continue;
        }
        if c == b'\n' && (format || !triple) {
            break;
        }
        if c == quote {
            let long = next == quote && byte(bytes, at + 2) == quote;
            if format || !triple || long {
                lexer.at = at;
                lexer.modes.pop();
                if !format {
                    lexer.push(Kind::Close, b'"', if triple { at + 3 } else { at + 1 });
                }
                return;
            }
        }
        at += 1;
    }
    // Строка не закрыта: оборвать здесь.
    if at > bytes.len() {
        at = bytes.len();
    }
    lexer.at = at;
    lexer.modes.pop();
    if !format {
        lexer.push(Kind::Close, b'"', at);
    }
}

/// Сколько байт пропустить от `\` в f-строке. Скобка после `\` остаётся
/// началом подстановки, кроме `\N{...}`.
fn escape_len(bytes: &[u8], at: usize, quote: u8, raw: bool) -> usize {
    let next = byte(bytes, at + 1);
    if raw {
        return if next == quote || next == b'\\' { 2 } else { 1 };
    }
    if next == b'{' || next == b'}' {
        return 1;
    }
    if next == b'N' && byte(bytes, at + 2) == b'{' {
        let mut end = at + 3;
        while end < bytes.len() && bytes[end] != b'}' && bytes[end] != b'\n' && bytes[end] != quote
        {
            end += 1;
        }
        if byte(bytes, end) == b'}' {
            return end + 1 - at;
        }
        return 2;
    }
    2
}
