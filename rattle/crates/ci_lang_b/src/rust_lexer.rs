//! Лексер Rust: токены с парами скобок и отдельный список комментариев.

use crate::text::{byte_at, char_at, is_space, slice};
use crate::tree::NONE;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum T {
    Eof,
    Unknown,
    Ident,
    Lifetime,
    /// Строка, символ или число с точкой.
    Literal,
    /// Целое число: бывает именем поля (`self.0`).
    Integer,
    // Слова.
    As,
    Async,
    Await,
    Break,
    Const,
    Continue,
    Crate,
    Default,
    Dyn,
    Else,
    Enum,
    Extern,
    False,
    Fn,
    For,
    If,
    Impl,
    In,
    Let,
    Loop,
    Match,
    Mod,
    Move,
    Mut,
    Pub,
    Raw,
    Ref,
    Return,
    SelfValue,
    Static,
    Struct,
    Super,
    Trait,
    True,
    Try,
    Type,
    Union,
    Unsafe,
    Use,
    Where,
    While,
    Yield,
    // Скобки.
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    // Знаки. `<` и `>` всегда по одному, соседние складывает разбор.
    Lt,
    Gt,
    LtEq,
    GtEq,
    Comma,
    Semi,
    Colon,
    PathSep,
    Dot,
    /// `..`, `..=`, `...`
    Range,
    Arrow,
    FatArrow,
    Eq,
    AssignOp,
    EqEq,
    AndAnd,
    OrOr,
    And,
    Or,
    Caret,
    Plus,
    Minus,
    Star,
    /// `/` или `%`
    Slash,
    Bang,
    Question,
    Hash,
    Dollar,
    At,
    Tilde,
}

#[derive(Debug, Clone, Copy)]
pub struct Token {
    pub kind: T,
    pub start: usize,
    pub end: usize,
    /// Номер парной скобки или `NONE`.
    pub pair: usize,
    /// Номер последнего комментария прямо перед токеном или `NONE`.
    pub comment: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct Comment {
    pub start: usize,
    pub end: usize,
    /// Строчный (`//`), а не блочный.
    pub line: bool,
    /// Номер токена, перед которым он стоит.
    pub token: usize,
}

#[derive(Debug, Clone, Default)]
pub struct Lexed {
    pub tokens: Vec<Token>,
    pub comments: Vec<Comment>,
}

fn word_kind(word: &str) -> T {
    match word {
        "as" => T::As,
        "async" => T::Async,
        "await" => T::Await,
        "break" => T::Break,
        "const" => T::Const,
        "continue" => T::Continue,
        "crate" => T::Crate,
        "default" => T::Default,
        "dyn" => T::Dyn,
        "else" => T::Else,
        "enum" => T::Enum,
        "extern" => T::Extern,
        "false" => T::False,
        "fn" => T::Fn,
        "for" => T::For,
        "if" => T::If,
        "impl" => T::Impl,
        "in" => T::In,
        "let" => T::Let,
        "loop" => T::Loop,
        "match" => T::Match,
        "mod" => T::Mod,
        "move" => T::Move,
        "mut" => T::Mut,
        "pub" => T::Pub,
        "raw" => T::Raw,
        "ref" => T::Ref,
        "return" => T::Return,
        "self" => T::SelfValue,
        "static" => T::Static,
        "struct" => T::Struct,
        "super" => T::Super,
        "trait" => T::Trait,
        "true" => T::True,
        "try" => T::Try,
        "type" => T::Type,
        "union" => T::Union,
        "unsafe" => T::Unsafe,
        "use" => T::Use,
        "where" => T::Where,
        "while" => T::While,
        "yield" => T::Yield,
        _ => T::Ident,
    }
}

/// Слово, которое годится на роль имени (контекстные слова — тоже имена).
pub fn is_name(kind: T) -> bool {
    matches!(
        kind,
        T::Ident
            | T::Default
            | T::Raw
            | T::Union
            | T::Try
            | T::Await
            | T::Dyn
            | T::Yield
            | T::Async
    )
}

fn is_word_start(found: char) -> bool {
    found == '_' || found.is_alphabetic()
}

fn is_word_part(found: char) -> bool {
    found == '_' || found.is_alphanumeric()
}

/// Конец слова, начатого в `at`.
fn word_end(bytes: &[u8], mut at: usize) -> usize {
    while let Some((found, length)) = char_at(bytes, at) {
        if !is_word_part(found) {
            break;
        }
        at += length;
    }
    at
}

/// Конец строки, открытой кавычкой в `at`.
fn string_end(bytes: &[u8], at: usize) -> usize {
    let mut end = at + 1;
    while end < bytes.len() {
        if bytes[end] == b'\\' {
            end += 2;
        } else if bytes[end] == b'"' {
            return end + 1;
        } else {
            end += 1;
        }
    }
    bytes.len()
}

/// Конец сырой строки: `at` указывает на первую `#` или кавычку. `None` — это не она.
fn raw_string_end(bytes: &[u8], at: usize) -> Option<usize> {
    let mut hashes = 0;
    while byte_at(bytes, at + hashes) == b'#' {
        hashes += 1;
    }
    if byte_at(bytes, at + hashes) != b'"' {
        return None;
    }
    let mut end = at + hashes + 1;
    while end < bytes.len() {
        if bytes[end] == b'"' {
            let mut closing = 0;
            while closing < hashes && byte_at(bytes, end + 1 + closing) == b'#' {
                closing += 1;
            }
            if closing == hashes {
                return Some(end + 1 + hashes);
            }
            end += 1 + closing;
        } else {
            end += 1;
        }
    }
    Some(bytes.len())
}

/// Конец блочного комментария; вложенные считаются.
fn block_comment_end(bytes: &[u8], at: usize) -> usize {
    let mut end = at + 2;
    let mut depth = 1usize;
    while end < bytes.len() {
        if bytes[end] == b'*' && byte_at(bytes, end + 1) == b'/' {
            end += 2;
            depth -= 1;
            if depth == 0 {
                return end;
            }
        } else if bytes[end] == b'/' && byte_at(bytes, end + 1) == b'*' {
            end += 2;
            depth += 1;
        } else {
            end += 1;
        }
    }
    bytes.len()
}

/// Символ или время жизни: `at` указывает на апостроф.
fn quote_token(bytes: &[u8], at: usize) -> (T, usize) {
    if byte_at(bytes, at + 1) == b'\\' {
        // Экранированный символ: `'\''`, `'\n'`, `'\u{1F600}'`.
        let mut end = at + 3;
        let limit = at + 16;
        while end < bytes.len() && end < limit {
            if bytes[end] == b'\'' {
                return (T::Literal, end + 1);
            }
            end += 1;
        }
        return (T::Unknown, at + 1);
    }
    match char_at(bytes, at + 1) {
        Some((found, length)) => {
            if byte_at(bytes, at + 1 + length) == b'\'' && found != '\'' {
                (T::Literal, at + 2 + length)
            } else if is_word_start(found) {
                (T::Lifetime, word_end(bytes, at + 1))
            } else {
                (T::Unknown, at + 1)
            }
        }
        None => (T::Unknown, at + 1),
    }
}

fn is_digit_part(byte: u8) -> bool {
    byte == b'_' || byte.is_ascii_digit()
}

/// Число. После точки (`pair.0.1`) дробная часть не читается.
fn number_token(bytes: &[u8], at: usize, after_dot: bool) -> (T, usize) {
    let mut end = at + 1;
    if after_dot {
        while byte_at(bytes, end).is_ascii_digit() {
            end += 1;
        }
        return (T::Integer, end);
    }
    let second = byte_at(bytes, at + 1);
    if bytes[at] == b'0' && (second == b'x' || second == b'o' || second == b'b') {
        return (T::Integer, word_end(bytes, at));
    }
    let mut kind = T::Integer;
    while is_digit_part(byte_at(bytes, end)) {
        end += 1;
    }
    if byte_at(bytes, end) == b'.' {
        let next = byte_at(bytes, end + 1);
        if next != b'.' && next != b'_' && !next.is_ascii_alphabetic() && next < 0x80 {
            kind = T::Literal;
            end += 1;
            while is_digit_part(byte_at(bytes, end)) {
                end += 1;
            }
        }
    }
    let exponent = byte_at(bytes, end);
    if exponent == b'e' || exponent == b'E' {
        let sign = byte_at(bytes, end + 1);
        let digits = if sign == b'+' || sign == b'-' {
            end + 2
        } else {
            end + 1
        };
        if byte_at(bytes, digits).is_ascii_digit() {
            kind = T::Literal;
            end = digits;
        }
    }
    (kind, word_end(bytes, end))
}

/// Знак препинания: вид и длина.
fn sign_token(bytes: &[u8], at: usize) -> (T, usize) {
    let second = byte_at(bytes, at + 1);
    let third = byte_at(bytes, at + 2);
    match bytes[at] {
        b'(' => (T::LParen, 1),
        b')' => (T::RParen, 1),
        b'[' => (T::LBracket, 1),
        b']' => (T::RBracket, 1),
        b'{' => (T::LBrace, 1),
        b'}' => (T::RBrace, 1),
        b',' => (T::Comma, 1),
        b';' => (T::Semi, 1),
        b':' if second == b':' => (T::PathSep, 2),
        b':' => (T::Colon, 1),
        b'.' if second == b'.' && (third == b'=' || third == b'.') => (T::Range, 3),
        b'.' if second == b'.' => (T::Range, 2),
        b'.' => (T::Dot, 1),
        b'-' if second == b'>' => (T::Arrow, 2),
        b'=' if second == b'>' => (T::FatArrow, 2),
        b'=' if second == b'=' => (T::EqEq, 2),
        b'=' => (T::Eq, 1),
        b'!' if second == b'=' => (T::EqEq, 2),
        b'!' => (T::Bang, 1),
        b'<' if second == b'=' => (T::LtEq, 2),
        b'<' => (T::Lt, 1),
        b'>' if second == b'=' => (T::GtEq, 2),
        b'>' => (T::Gt, 1),
        b'&' if second == b'&' => (T::AndAnd, 2),
        b'|' if second == b'|' => (T::OrOr, 2),
        b'+' | b'-' | b'*' | b'/' | b'%' | b'^' | b'&' | b'|' if second == b'=' => (T::AssignOp, 2),
        b'&' => (T::And, 1),
        b'|' => (T::Or, 1),
        b'^' => (T::Caret, 1),
        b'+' => (T::Plus, 1),
        b'-' => (T::Minus, 1),
        b'*' => (T::Star, 1),
        b'/' | b'%' => (T::Slash, 1),
        b'?' => (T::Question, 1),
        b'#' => (T::Hash, 1),
        b'$' => (T::Dollar, 1),
        b'@' => (T::At, 1),
        b'~' => (T::Tilde, 1),
        _ => (T::Unknown, 1),
    }
}

/// Открытые скобки: номера токенов и счётчики по видам. Счётчики избавляют от
/// поиска по стеку, когда парной скобки в нём нет.
#[derive(Debug, Clone, Default)]
struct Brackets {
    open: Vec<usize>,
    parens: usize,
    squares: usize,
    braces: usize,
}

impl Brackets {
    fn count(&self, kind: T) -> usize {
        match kind {
            T::LParen => self.parens,
            T::LBracket => self.squares,
            _ => self.braces,
        }
    }

    fn change(&mut self, kind: T, up: bool) {
        let count = match kind {
            T::LParen => &mut self.parens,
            T::LBracket => &mut self.squares,
            _ => &mut self.braces,
        };
        if up {
            *count += 1;
        } else {
            *count = count.saturating_sub(1);
        }
    }

    /// Учитывает токен `at`; у закрывающей скобки находит пару и связывает обе.
    fn visit(&mut self, tokens: &mut [Token], at: usize) {
        let opening = match tokens[at].kind {
            T::LParen | T::LBracket | T::LBrace => {
                self.change(tokens[at].kind, true);
                self.open.push(at);
                return;
            }
            T::RParen => T::LParen,
            T::RBracket => T::LBracket,
            T::RBrace => T::LBrace,
            _ => return,
        };
        if self.count(opening) == 0 {
            return;
        }
        while let Some(found) = self.open.pop() {
            let kind = tokens[found].kind;
            self.change(kind, false);
            if kind == opening {
                tokens[found].pair = at;
                tokens[at].pair = found;
                return;
            }
        }
    }
}

/// Слово, сырая или байтовая строка, `r#имя`.
fn word_token(source: &str, bytes: &[u8], at: usize) -> (T, usize) {
    let first = bytes[at];
    let second = byte_at(bytes, at + 1);
    if first == b'r' && (second == b'"' || second == b'#') {
        if let Some(end) = raw_string_end(bytes, at + 1) {
            return (T::Literal, end);
        }
        if second == b'#' {
            return (T::Ident, word_end(bytes, at + 2));
        }
    }
    if first == b'b' || first == b'c' {
        if second == b'"' {
            return (T::Literal, string_end(bytes, at + 1));
        }
        if second == b'r' {
            if let Some(end) = raw_string_end(bytes, at + 2) {
                return (T::Literal, end);
            }
        }
        if first == b'b' && second == b'\'' {
            let (kind, end) = quote_token(bytes, at + 1);
            if kind == T::Literal {
                return (kind, end);
            }
        }
    }
    let end = word_end(bytes, at);
    (word_kind(slice(source, at, end)), end)
}

/// Начало текста без метки порядка байт и строки `#!`.
fn first_offset(bytes: &[u8]) -> usize {
    let mut at = 0;
    if byte_at(bytes, 0) == 0xEF && byte_at(bytes, 1) == 0xBB && byte_at(bytes, 2) == 0xBF {
        at = 3;
    }
    if byte_at(bytes, at) != b'#' || byte_at(bytes, at + 1) != b'!' {
        return at;
    }
    let mut next = at + 2;
    while byte_at(bytes, next) == b' ' || byte_at(bytes, next) == b'\t' {
        next += 1;
    }
    if byte_at(bytes, next) == b'[' {
        return at;
    }
    while next < bytes.len() && bytes[next] != b'\n' {
        next += 1;
    }
    next
}

pub fn lex(source: &str) -> Lexed {
    let bytes = source.as_bytes();
    let mut tokens: Vec<Token> = Vec::new();
    let mut comments: Vec<Comment> = Vec::new();
    let mut brackets = Brackets::default();
    let mut comment = NONE;
    let mut at = first_offset(bytes);
    while at < bytes.len() {
        let byte = bytes[at];
        if byte == b' ' || (9..=13).contains(&byte) {
            at += 1;
            continue;
        }
        let second = byte_at(bytes, at + 1);
        if byte == b'/' && (second == b'/' || second == b'*') {
            let line = second == b'/';
            let end = if line {
                line_comment_end(bytes, at)
            } else {
                block_comment_end(bytes, at)
            };
            comment = comments.len();
            comments.push(Comment {
                start: at,
                end,
                line,
                token: tokens.len(),
            });
            at = end;
            continue;
        }
        let (kind, end) = if byte.is_ascii_digit() {
            let after_dot = match tokens.last() {
                Some(last) => last.kind == T::Dot,
                None => false,
            };
            number_token(bytes, at, after_dot)
        } else if byte == b'"' {
            (T::Literal, string_end(bytes, at))
        } else if byte == b'\'' {
            quote_token(bytes, at)
        } else if byte.is_ascii_alphabetic() || byte == b'_' {
            word_token(source, bytes, at)
        } else if byte >= 0x80 {
            match char_at(bytes, at) {
                Some((found, _)) if is_word_start(found) => (T::Ident, word_end(bytes, at)),
                Some((found, length)) if is_space(found) => {
                    at += length;
                    continue;
                }
                Some((_, length)) => (T::Unknown, at + length),
                None => (T::Unknown, at + 1),
            }
        } else {
            let (kind, length) = sign_token(bytes, at);
            (kind, at + length)
        };
        let end = if end > bytes.len() { bytes.len() } else { end };
        tokens.push(Token {
            kind,
            start: at,
            end,
            pair: NONE,
            comment,
        });
        comment = NONE;
        let last = tokens.len() - 1;
        brackets.visit(&mut tokens, last);
        at = if end > at { end } else { at + 1 };
    }
    Lexed { tokens, comments }
}

/// Конец строчного комментария. У документирующего (`///`, `//!`) перевод
/// строки входит в текст, как у tree-sitter-rust; у `//` и `////` — нет.
fn line_comment_end(bytes: &[u8], at: usize) -> usize {
    let mut end = at + 2;
    while end < bytes.len() && bytes[end] != b'\n' {
        end += 1;
    }
    let third = byte_at(bytes, at + 2);
    let doc = third == b'!' || (third == b'/' && byte_at(bytes, at + 3) != b'/');
    if doc && end < bytes.len() {
        end + 1
    } else {
        end
    }
}
