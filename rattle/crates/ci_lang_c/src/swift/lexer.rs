//! Лексер Swift: вложенные комментарии, строки со вставками `\(…)`, строки с
//! решётками, регулярные выражения, имена в обратных кавычках, директивы `#if`.

use crate::text::{
    at, is_name_byte, is_name_start, is_space, line_end, name_end, next_char, slice, starts_at,
    wide_space,
};
use crate::tokens::{AND_AND, ARROW, COALESCE, Comment, ELLIPSIS, Kind, OPERATOR, Token};

pub const FUNC: u8 = 1;
pub const INIT: u8 = 2;
pub const DEINIT: u8 = 3;
pub const SUBSCRIPT: u8 = 4;
/// `class`, `struct`, `protocol`.
pub const CLASS: u8 = 5;
pub const ENUM: u8 = 6;
pub const EXTENSION: u8 = 7;
pub const IMPORT: u8 = 8;
/// `let`, `var`.
pub const LET: u8 = 9;
/// `if`, `while`, `for`, `switch`, `guard`, `catch`: дальше условие и блок.
pub const CONTROL: u8 = 10;
pub const CASE: u8 = 11;
pub const ELSE: u8 = 12;
pub const WHERE: u8 = 13;
pub const IN: u8 = 14;
/// `throws`, `rethrows`, `async`, `reasync` в заголовке функции.
pub const EFFECT: u8 = 15;
/// `as`.
pub const AS: u8 = 16;
/// `default`.
pub const DEFAULT: u8 = 17;
/// `try`, `await`, `return`, `is`, `do`…
pub const KEYWORD: u8 = 18;
/// Модификаторы, которыми нельзя назвать функцию.
pub const MODIFIER: u8 = 19;
/// `macro`.
pub const MACRO: u8 = 21;
/// `is`.
pub const IS: u8 = 22;
/// `precedencegroup`.
pub const PRECEDENCE: u8 = 20;
/// `try`, `await`.
pub const TRY: u8 = 23;
/// `self`, `Self`, `super`.
pub const SELF: u8 = 100;
/// `true`, `false`, `nil`.
pub const LITERAL: u8 = 101;
/// Слова, которые бывают и модификатором, и обычным именем: `open`, `lazy`…
pub const CONTEXTUAL: u8 = 102;
/// `actor`: и объявление, и обычное имя.
pub const ACTOR: u8 = 103;
/// Код Punct: строка `#if …`, `#else`, `#endif`.
pub const DIRECTIVE: u8 = 250;

#[derive(Debug, Clone, Default)]
pub struct Lexed {
    pub tokens: Vec<Token>,
    pub comments: Vec<Comment>,
    /// Перед токеном был перевод строки.
    pub breaks: Vec<bool>,
    /// Ветки `#if`: номер следующего токена и событие.
    pub branches: Vec<(usize, u8)>,
}

/// Незакрытая строка со вставками.
#[derive(Debug, Clone, Copy)]
struct Open {
    hashes: usize,
    triple: bool,
    /// Глубина `(` внутри вставки.
    depth: usize,
}

struct Lexer {
    out: Lexed,
    strings: Vec<Open>,
    broken: bool,
    /// Последняя измеренная строка файла: файл бывает и в одну строку.
    line: (usize, usize),
    /// Конец последней череды `#`.
    hashes: usize,
    /// Где уже искали конец `/…/` и `#/…/#` и не нашли.
    no_regex: (usize, usize),
    no_raw_regex: (usize, usize),
    /// Где уже искали конец `#"…"#` и не нашли, и сколько в нём решёток.
    no_close: (usize, usize, usize),
}

fn within(range: (usize, usize), i: usize) -> bool {
    range.0 <= i && i < range.1
}

fn word_code(word: &str) -> u8 {
    match word {
        "func" => FUNC,
        "init" => INIT,
        "deinit" => DEINIT,
        "subscript" => SUBSCRIPT,
        "class" | "struct" | "protocol" => CLASS,
        "actor" => ACTOR,
        "macro" => MACRO,
        "enum" => ENUM,
        "extension" => EXTENSION,
        "import" => IMPORT,
        "let" | "var" => LET,
        "if" | "while" | "for" | "switch" | "guard" | "catch" => CONTROL,
        "case" => CASE,
        "else" => ELSE,
        "where" => WHERE,
        "in" => IN,
        "throws" | "rethrows" | "async" | "reasync" => EFFECT,
        "as" => AS,
        "is" => IS,
        "default" => DEFAULT,
        "try" | "await" => TRY,
        "return" | "throw" | "yield" | "do" | "break" | "continue" | "fallthrough" | "repeat"
        | "inout" | "typealias" | "associatedtype" | "operator" => KEYWORD,
        "public" | "private" | "fileprivate" | "internal" | "static" => MODIFIER,
        "precedencegroup" => PRECEDENCE,
        "self" | "Self" | "super" => SELF,
        "true" | "false" | "nil" => LITERAL,
        "some" | "any" | "open" | "package" | "final" | "override" | "required" | "convenience"
        | "mutating" | "nonmutating" | "lazy" | "weak" | "unowned" | "optional" | "dynamic"
        | "indirect" | "prefix" | "postfix" | "infix" | "nonisolated" | "isolated"
        | "borrowing" | "consuming" | "sending" | "distributed" => CONTEXTUAL,
        _ => 0,
    }
}

fn number_end(bytes: &[u8], from: usize) -> usize {
    let mut i = from;
    let hex = at(bytes, from + 1) | 0x20 == b'x';
    while i < bytes.len() {
        let b = bytes[i];
        let sign = (b == b'+' || b == b'-')
            && !hex
            && i > from
            && bytes[i - 1] | 0x20 == b'e'
            && at(bytes, i + 1).is_ascii_digit();
        let dot = b == b'.' && at(bytes, i + 1).is_ascii_digit();
        if b.is_ascii_alphanumeric() || b == b'_' || sign || dot {
            i += 1;
        } else {
            break;
        }
    }
    i.max(from + 1)
}

/// Конец `/* … */` с вложенностью.
fn block_comment_end(bytes: &[u8], from: usize) -> usize {
    let mut depth = 0;
    let mut i = from;
    while i + 1 < bytes.len() {
        if bytes[i] == b'/' && bytes[i + 1] == b'*' {
            depth += 1;
            i += 2;
        } else if bytes[i] == b'*' && bytes[i + 1] == b'/' {
            depth -= 1;
            i += 2;
            if depth == 0 {
                return i;
            }
        } else {
            i += 1;
        }
    }
    bytes.len()
}

fn is_operator(b: u8) -> bool {
    matches!(
        b,
        b'=' | b'-'
            | b'+'
            | b'!'
            | b'%'
            | b'<'
            | b'>'
            | b'&'
            | b'|'
            | b'^'
            | b'?'
            | b'~'
            | b'*'
            | b'/'
    )
}

/// Знак. `<`, `>`, `?`, `!`, `&` и `.` — всегда по одному, если они не часть
/// известной операции: `Foo<[Int?]>`, `a?.b!`.
fn punct(bytes: &[u8], i: usize) -> (u8, usize) {
    let a = at(bytes, i);
    let b = at(bytes, i + 1);
    let c = at(bytes, i + 2);
    match (a, b) {
        (b'-', b'>') => (ARROW, 2),
        (b'&', b'&') if !is_operator(c) => (AND_AND, 2),
        (b'?', b'?') => (COALESCE, 2),
        (b'.', b'.') if c == b'.' => (ELLIPSIS, 3),
        (b'.', b'.') if c == b'<' => (OPERATOR, 3),
        (b'=', b'=') | (b'!', b'=') => (OPERATOR, if c == b'=' { 3 } else { 2 }),
        (b'|', b'|') | (b'+', b'+') | (b'-', b'-') => (OPERATOR, 2),
        (b'<', b'<') => (OPERATOR, if c == b'=' { 3 } else { 2 }),
        (b'&', b'+') | (b'&', b'-') | (b'&', b'*') => (OPERATOR, 2),
        (b'>', b'=') if c == b'=' => (a, 1),
        (_, b'=')
            if matches!(
                a,
                b'<' | b'>' | b'+' | b'-' | b'*' | b'/' | b'%' | b'^' | b'|' | b'&' | b'~'
            ) =>
        {
            (OPERATOR, 2)
        }
        _ => (a, 1),
    }
}

/// Длина своей операции `=>`, `|>`, `.+`, если вокруг неё пробелы; иначе 0:
/// `Foo<[Int?]>` из тех же знаков.
fn custom_operator(bytes: &[u8], from: usize) -> usize {
    if from > 0 && !is_space(bytes[from - 1]) {
        return 0;
    }
    let dotted = at(bytes, from) == b'.';
    let mut i = from;
    let mut closes = true;
    while is_operator(at(bytes, i)) || (dotted && at(bytes, i) == b'.') {
        let next = at(bytes, i + 1);
        if at(bytes, i) == b'/' && (next == b'/' || next == b'*') {
            return 0;
        }
        closes = closes && matches!(bytes[i], b'>' | b'?' | b'!');
        i += 1;
    }
    let len = i - from;
    if len < 2 || !is_space(at(bytes, i)) || (closes && len < 3) {
        return 0;
    }
    len
}

impl Lexer {
    fn push(&mut self, kind: Kind, code: u8, start: usize, end: usize) {
        self.out.tokens.push(Token {
            kind,
            code,
            start,
            end,
        });
        self.out.breaks.push(self.broken);
        self.broken = false;
    }

    /// Кончается ли предыдущим токеном выражение: `/` после него — деление.
    fn after_value(&self) -> bool {
        match self.out.tokens.last() {
            Some(last) => match last.kind {
                Kind::Word => last.code == 0 || last.code >= SELF,
                Kind::Number | Kind::Str => true,
                Kind::Punct => matches!(last.code, b')' | b']' | b'}' | b'?' | b'!'),
                Kind::Other => false,
            },
            None => false,
        }
    }

    /// Текст строки с позиции `from`: до вставки либо до конца.
    fn text(&mut self, bytes: &[u8], start: usize, from: usize) -> usize {
        let top = match self.strings.last() {
            Some(value) => *value,
            None => return from,
        };
        let mut i = from;
        while i < bytes.len() {
            let b = bytes[i];
            if b == b'\\' {
                let mut k = i + 1;
                while k < i + 1 + top.hashes && at(bytes, k) == b'#' {
                    k += 1;
                }
                if k == i + 1 + top.hashes {
                    if at(bytes, k) == b'(' {
                        self.push(Kind::Str, b'"', start, i);
                        self.push(Kind::Punct, b'(', i, k + 1);
                        return k + 1;
                    }
                    i = k + 1;
                    continue;
                }
            } else if b == b'"' {
                let len = if top.triple { 3 } else { 1 };
                let closed = !top.triple || starts_at(bytes, i, b"\"\"\"");
                let mut k = i + len;
                while closed && k < i + len + top.hashes && at(bytes, k) == b'#' {
                    k += 1;
                }
                if closed && k == i + len + top.hashes {
                    i = k;
                    break;
                }
            } else if b == b'\n' && !top.triple {
                // Незакрытая строка кончается вместе со строкой файла.
                break;
            }
            i += 1;
        }
        let end = i.min(bytes.len());
        let _ = self.strings.pop();
        self.push(Kind::Str, b'"', start, end);
        end
    }

    fn line_end(&mut self, bytes: &[u8], from: usize) -> usize {
        if !within(self.line, from) {
            self.line = (from, line_end(bytes, from));
        }
        self.line.1
    }

    /// Есть ли до конца строки файла кавычка, за которой `hashes` решёток.
    fn closes_here(&mut self, bytes: &[u8], from: usize, hashes: usize) -> bool {
        let (start, end, count) = self.no_close;
        if within((start, end), from) && hashes >= count {
            return false;
        }
        let end = self.line_end(bytes, from);
        let mut i = from;
        while i < end {
            if bytes[i] == b'"' {
                let mut k = i + 1;
                while k < i + 1 + hashes && at(bytes, k) == b'#' {
                    k += 1;
                }
                if k == i + 1 + hashes {
                    return true;
                }
            }
            i += 1;
        }
        self.no_close = (from, end, hashes);
        false
    }

    /// `#if`, `#"…"#`, `#name`: конец либо 0, если это просто `#`.
    fn hash(&mut self, bytes: &[u8], source: &str, start: usize) -> usize {
        if start >= self.hashes {
            self.hashes = start;
            while at(bytes, self.hashes) == b'#' {
                self.hashes += 1;
            }
        }
        let i = self.hashes;
        if at(bytes, i) == b'"' {
            // `#"""#` и `#"""a""#` в одну строку — обычная строка, которая начинается с кавычек.
            let hashes = i - start;
            let triple = starts_at(bytes, i, b"\"\"\"") && !self.closes_here(bytes, i + 1, hashes);
            self.strings.push(Open {
                hashes,
                triple,
                depth: 0,
            });
            return self.text(bytes, start, if triple { i + 3 } else { i + 1 });
        }
        if at(bytes, start + 1) == b'/' && !is_space(at(bytes, start + 2)) {
            // `#/…/#`.
            let end = self.line_end(bytes, start);
            let mut k = if within(self.no_raw_regex, start + 2) {
                end
            } else {
                start + 2
            };
            while k + 1 < end {
                if bytes[k] == b'/' && bytes[k + 1] == b'#' {
                    self.push(Kind::Str, b'/', start, k + 2);
                    return k + 2;
                }
                k += 1;
            }
            if !within(self.no_raw_regex, start + 2) {
                self.no_raw_regex = (start + 2, end);
            }
        }
        let end = name_end(bytes, start + 1);
        let event = match slice(source, start + 1, end) {
            "if" => 1,
            "elseif" | "else" => 2,
            "endif" => 3,
            _ => return 0,
        };
        let mut stop = self.line_end(bytes, start);
        let mut k = end;
        while k + 1 < stop {
            if bytes[k] == b'/' && (bytes[k + 1] == b'/' || bytes[k + 1] == b'*') {
                stop = k;
            }
            k += 1;
        }
        while stop > end && is_space(bytes[stop - 1]) {
            stop -= 1;
        }
        self.push(Kind::Punct, DIRECTIVE, start, stop);
        self.out.branches.push((self.out.tokens.len(), event));
        self.broken = true;
        stop
    }

    /// `/…/` на одной строке: конец либо 0.
    fn regex(&mut self, bytes: &[u8], start: usize) -> usize {
        let from = start + 1;
        if self.after_value()
            || is_space(at(bytes, from))
            || at(bytes, from) == 0
            || within(self.no_regex, from)
        {
            return 0;
        }
        let end = self.line_end(bytes, start);
        let mut i = from;
        while i < end {
            if bytes[i] == b'\\' {
                i += 1;
            } else if bytes[i] == b'/' {
                if !is_space(bytes[i - 1]) {
                    return i + 1;
                }
                break;
            }
            i += 1;
        }
        self.no_regex = (from, i.min(end));
        0
    }

    fn step(&mut self, bytes: &[u8], source: &str, i: usize) -> usize {
        let b = bytes[i];
        let next = at(bytes, i + 1);
        if b == b'/' && (next == b'/' || next == b'*') {
            let end = if next == b'/' {
                line_end(bytes, i)
            } else {
                block_comment_end(bytes, i)
            };
            let before = self.out.tokens.len();
            self.out.comments.push(Comment {
                start: i,
                end,
                before,
            });
            return end;
        }
        if b >= 0xC2 {
            let space = wide_space(bytes, i);
            if space > 0 {
                return i + space;
            }
        }
        if is_name_start(b) || (b == b'$' && is_name_byte(next)) {
            let end = name_end(bytes, i + 1);
            let member = match self.out.tokens.last() {
                Some(last) => last.kind == Kind::Punct && last.code == b'.',
                None => false,
            };
            let word = slice(source, i, end);
            let code = if word.len() > 15 || (member && word != "init" && word != "self") {
                0
            } else {
                word_code(word)
            };
            self.push(
                Kind::Word,
                if member && code == INIT { 0 } else { code },
                i,
                end,
            );
            return end;
        }
        if b == b'`' {
            let mut end = i + 1;
            while end < bytes.len() && bytes[end] != b'`' && bytes[end] != b'\n' {
                end += 1;
            }
            let end = (end + 1).min(bytes.len());
            self.push(Kind::Word, 0, i, end);
            return end;
        }
        if b.is_ascii_digit() {
            let member = match self.out.tokens.last() {
                Some(last) => last.kind == Kind::Punct && last.code == b'.' && last.end == i,
                None => false,
            };
            // `pair.0.1` — два имени, а не дробь.
            let end = if member {
                name_end(bytes, i)
            } else {
                number_end(bytes, i)
            };
            self.push(Kind::Number, 0, i, end);
            return end;
        }
        if b == b'"' {
            let triple = starts_at(bytes, i, b"\"\"\"");
            self.strings.push(Open {
                hashes: 0,
                triple,
                depth: 0,
            });
            return self.text(bytes, i, if triple { i + 3 } else { i + 1 });
        }
        if b == b'#' {
            let end = self.hash(bytes, source, i);
            if end > 0 {
                return end;
            }
        }
        if b == b'/' {
            let end = self.regex(bytes, i);
            if end > 0 {
                self.push(Kind::Str, b'/', i, end);
                return end;
            }
        }
        if let Some(open) = self.strings.last_mut() {
            if b == b'(' {
                open.depth += 1;
            } else if b == b')' {
                if open.depth == 0 {
                    self.push(Kind::Punct, b')', i, i + 1);
                    return self.text(bytes, i + 1, i + 1);
                }
                open.depth -= 1;
            }
        }
        if b.is_ascii_punctuation() {
            let (code, len) = punct(bytes, i);
            let run = custom_operator(bytes, i);
            if run > len {
                self.push(Kind::Punct, OPERATOR, i, i + run);
                return i + run;
            }
            self.push(Kind::Punct, code, i, i + len);
            return i + len;
        }
        let end = next_char(bytes, i);
        self.push(Kind::Other, 0, i, end);
        end
    }
}

pub fn tokenize(source: &str) -> Lexed {
    let bytes = source.as_bytes();
    let mut lexer = Lexer {
        out: Lexed::default(),
        strings: Vec::new(),
        broken: false,
        line: (0, 0),
        hashes: 0,
        no_regex: (0, 0),
        no_raw_regex: (0, 0),
        no_close: (0, 0, 0),
    };
    let mut i = if starts_at(bytes, 0, &[0xEF, 0xBB, 0xBF]) {
        3
    } else {
        0
    };
    if starts_at(bytes, i, b"#!") {
        i = line_end(bytes, i);
    }
    while i < bytes.len() {
        let b = bytes[i];
        if is_space(b) || b == 0 {
            if b == b'\n' {
                lexer.broken = true;
            }
            i += 1;
        } else {
            i = lexer.step(bytes, source, i).max(i + 1);
        }
    }
    lexer.out
}
