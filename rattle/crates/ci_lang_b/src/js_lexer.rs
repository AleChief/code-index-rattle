//! Лексер JavaScript и TypeScript.
//!
//! Токены читаются за один проход. Регулярное выражение, деление, JSX и конец
//! шаблонной строки различаются по предыдущему токену и стеку открытых скобок.

use crate::text::{byte_at, char_at, is_space, slice};
use crate::tree::NONE;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum T {
    Eof,
    Unknown,
    Ident,
    /// `#имя`
    Private,
    String,
    Number,
    Regex,
    // Зарезервированные слова.
    Break,
    Case,
    Catch,
    Class,
    Const,
    Continue,
    Debugger,
    DefaultWord,
    Delete,
    Do,
    Else,
    Enum,
    Export,
    Extends,
    Finally,
    For,
    Function,
    If,
    Import,
    In,
    Instanceof,
    New,
    Return,
    Super,
    Switch,
    This,
    Throw,
    Try,
    Typeof,
    Var,
    Void,
    While,
    With,
    Yield,
    Await,
    /// `true`, `false`, `null`
    Constant,
    // Контекстные слова: в другом месте это обычные имена.
    Abstract,
    Accessor,
    As,
    Asserts,
    Async,
    Declare,
    From,
    Get,
    Global,
    Implements,
    Infer,
    Interface,
    Is,
    Keyof,
    Let,
    Module,
    Namespace,
    Of,
    Override,
    Private_,
    Protected,
    Public,
    Readonly,
    Satisfies,
    Set,
    Static,
    TypeWord,
    Unique,
    // Скобки.
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    /// `` ` `` в начале и в конце шаблонной строки, `${` внутри неё.
    TemplateStart,
    TemplateEnd,
    TemplateOpen,
    // Знаки. `>` всегда по одному: `>>` складывает разбор.
    Lt,
    Gt,
    LtEq,
    Shl,
    Comma,
    Semi,
    Colon,
    Dot,
    OptionalDot,
    Spread,
    Question,
    Coalesce,
    Arrow,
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
    StarStar,
    Slash,
    Bang,
    Tilde,
    PlusPlus,
    MinusMinus,
    At,
    // JSX.
    /// `<` открывающего тега
    JsxOpen,
    /// `</`
    JsxCloseOpen,
    /// `>` тега
    JsxEnd,
    /// `/>`
    JsxSelfEnd,
}

#[derive(Debug, Clone, Copy)]
pub struct Token {
    pub kind: T,
    pub start: usize,
    pub end: usize,
    /// Парная скобка. У `JsxOpen` — последний токен элемента.
    pub pair: usize,
    /// Перед токеном есть перевод строки.
    pub newline: bool,
    /// У `(` — стоит после `if`, `while`, `for`, `with`; у `{` — это выражение, а не блок;
    /// у `new`, `as` и `satisfies` — слово стоит в операторе, а не внутри скобок.
    pub mark: bool,
    /// Номер последнего комментария прямо перед токеном или `NONE`.
    pub comment: usize,
}

/// Комментарий: границы в байтах.
#[derive(Debug, Clone, Copy)]
pub struct Comment {
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, Default)]
pub struct Lexed {
    pub tokens: Vec<Token>,
    pub comments: Vec<Comment>,
}

/// Что лексер сейчас читает.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Paren,
    Bracket,
    Brace,
    Template,
    /// Внутри `<тег …>`.
    JsxTag,
    /// Внутри `</тег>`.
    JsxClosing,
    /// Между открывающим и закрывающим тегами.
    JsxChildren,
}

#[derive(Debug, Clone, Copy)]
struct Open {
    mode: Mode,
    token: usize,
}

struct Lexer {
    tokens: Vec<Token>,
    comments: Vec<Comment>,
    stack: Vec<Open>,
    parens: usize,
    squares: usize,
    braces: usize,
    at: usize,
    newline: bool,
    comment: usize,
    typescript: bool,
    flow: bool,
    jsx: bool,
    /// До этого смещения регулярное выражение уже искали и не нашли.
    no_regex: usize,
}

fn word_kind(word: &str) -> T {
    match word {
        "break" => T::Break,
        "case" => T::Case,
        "catch" => T::Catch,
        "class" => T::Class,
        "const" => T::Const,
        "continue" => T::Continue,
        "debugger" => T::Debugger,
        "default" => T::DefaultWord,
        "delete" => T::Delete,
        "do" => T::Do,
        "else" => T::Else,
        "enum" => T::Enum,
        "export" => T::Export,
        "extends" => T::Extends,
        "finally" => T::Finally,
        "for" => T::For,
        "function" => T::Function,
        "if" => T::If,
        "import" => T::Import,
        "in" => T::In,
        "instanceof" => T::Instanceof,
        "new" => T::New,
        "return" => T::Return,
        "super" => T::Super,
        "switch" => T::Switch,
        "this" => T::This,
        "throw" => T::Throw,
        "try" => T::Try,
        "typeof" => T::Typeof,
        "var" => T::Var,
        "void" => T::Void,
        "while" => T::While,
        "with" => T::With,
        "yield" => T::Yield,
        "await" => T::Await,
        "true" | "false" | "null" => T::Constant,
        _ => contextual_kind(word),
    }
}

fn contextual_kind(word: &str) -> T {
    match word {
        "abstract" => T::Abstract,
        "accessor" => T::Accessor,
        "as" => T::As,
        "asserts" => T::Asserts,
        "async" => T::Async,
        "declare" => T::Declare,
        "from" => T::From,
        "get" => T::Get,
        "global" => T::Global,
        "implements" => T::Implements,
        "infer" => T::Infer,
        "interface" => T::Interface,
        "is" => T::Is,
        "keyof" => T::Keyof,
        "let" => T::Let,
        "module" => T::Module,
        "namespace" => T::Namespace,
        "of" => T::Of,
        "override" => T::Override,
        "private" => T::Private_,
        "protected" => T::Protected,
        "public" => T::Public,
        "readonly" => T::Readonly,
        "satisfies" => T::Satisfies,
        "set" => T::Set,
        "static" => T::Static,
        "type" => T::TypeWord,
        "unique" => T::Unique,
        _ => T::Ident,
    }
}

/// Имя: идентификатор или контекстное слово.
pub fn is_name(kind: T) -> bool {
    matches!(
        kind,
        T::Ident
            | T::Abstract
            | T::Accessor
            | T::As
            | T::Asserts
            | T::Async
            | T::Declare
            | T::From
            | T::Get
            | T::Global
            | T::Implements
            | T::Infer
            | T::Interface
            | T::Is
            | T::Keyof
            | T::Let
            | T::Module
            | T::Namespace
            | T::Of
            | T::Override
            | T::Private_
            | T::Protected
            | T::Public
            | T::Readonly
            | T::Satisfies
            | T::Set
            | T::Static
            | T::TypeWord
            | T::Unique
    )
}

/// Любое слово, в том числе зарезервированное: годится на роль имени свойства.
pub fn is_word(kind: T) -> bool {
    is_name(kind)
        || matches!(
            kind,
            T::Break
                | T::Case
                | T::Catch
                | T::Class
                | T::Const
                | T::Continue
                | T::Debugger
                | T::DefaultWord
                | T::Delete
                | T::Do
                | T::Else
                | T::Enum
                | T::Export
                | T::Extends
                | T::Finally
                | T::For
                | T::Function
                | T::If
                | T::Import
                | T::In
                | T::Instanceof
                | T::New
                | T::Return
                | T::Super
                | T::Switch
                | T::This
                | T::Throw
                | T::Try
                | T::Typeof
                | T::Var
                | T::Void
                | T::While
                | T::With
                | T::Yield
                | T::Await
                | T::Constant
        )
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

/// Конец идентификатора; понимает `\u0041` и `\u{41}`.
fn word_end(bytes: &[u8], mut at: usize) -> usize {
    loop {
        let byte = byte_at(bytes, at);
        if is_word_byte(byte) {
            at += 1;
        } else if byte == b'\\' && byte_at(bytes, at + 1) == b'u' {
            at += 2;
            if byte_at(bytes, at) == b'{' {
                while at < bytes.len() && is_escape_part(bytes[at]) {
                    at += 1;
                }
                if byte_at(bytes, at) == b'}' {
                    at += 1;
                }
            }
        } else if byte >= 0x80 {
            match char_at(bytes, at) {
                Some((found, length)) if !is_space(found) => at += length,
                _ => return at,
            }
        } else {
            return at;
        }
    }
}

fn is_escape_part(byte: u8) -> bool {
    byte == b'{' || byte.is_ascii_hexdigit()
}

/// Конец строки в кавычках; незакрытая кончается вместе со строкой файла.
fn string_end(bytes: &[u8], at: usize) -> usize {
    let quote = bytes[at];
    let mut end = at + 1;
    while end < bytes.len() {
        let byte = bytes[end];
        if byte == quote {
            return end + 1;
        }
        if byte == b'\n' {
            return end;
        }
        if byte == b'\\' {
            // `\` перед CRLF переносит строку.
            end += if byte_at(bytes, end + 1) == b'\r' && byte_at(bytes, end + 2) == b'\n' {
                3
            } else {
                2
            };
        } else {
            end += 1;
        }
    }
    bytes.len()
}

fn number_end(bytes: &[u8], at: usize) -> usize {
    let mut end = at;
    let second = byte_at(bytes, at + 1);
    if bytes[at] == b'0' && matches!(second, b'x' | b'X' | b'o' | b'O' | b'b' | b'B') {
        return word_end(bytes, at);
    }
    let mut dot = false;
    loop {
        let byte = byte_at(bytes, end);
        if byte.is_ascii_digit() || byte == b'_' {
            end += 1;
        } else if byte == b'.' && !dot {
            dot = true;
            end += 1;
        } else if byte == b'e' || byte == b'E' {
            let sign = byte_at(bytes, end + 1);
            let digit = if sign == b'+' || sign == b'-' {
                end + 2
            } else {
                end + 1
            };
            if !byte_at(bytes, digit).is_ascii_digit() {
                return end;
            }
            dot = true;
            end = digit;
        } else if byte == b'n' {
            return end + 1;
        } else {
            return end;
        }
    }
}

/// Знак: вид и длина. Скобки, кавычки, `/` и `<` в начале JSX сюда не попадают.
fn sign_token(bytes: &[u8], at: usize) -> (T, usize) {
    let b1 = byte_at(bytes, at + 1);
    let b2 = byte_at(bytes, at + 2);
    let b3 = byte_at(bytes, at + 3);
    match bytes[at] {
        b',' => (T::Comma, 1),
        b';' => (T::Semi, 1),
        b':' => (T::Colon, 1),
        b'.' if b1 == b'.' && b2 == b'.' => (T::Spread, 3),
        b'.' => (T::Dot, 1),
        b'?' if b1 == b'.' && !b2.is_ascii_digit() => (T::OptionalDot, 2),
        b'?' if b1 == b'?' && b2 == b'=' => (T::AssignOp, 3),
        b'?' if b1 == b'?' => (T::Coalesce, 2),
        b'?' => (T::Question, 1),
        b'=' if b1 == b'>' => (T::Arrow, 2),
        b'=' if b1 == b'=' && b2 == b'=' => (T::EqEq, 3),
        b'=' if b1 == b'=' => (T::EqEq, 2),
        b'=' => (T::Eq, 1),
        b'!' if b1 == b'=' && b2 == b'=' => (T::EqEq, 3),
        b'!' if b1 == b'=' => (T::EqEq, 2),
        b'!' => (T::Bang, 1),
        b'<' if b1 == b'<' && b2 == b'=' => (T::AssignOp, 3),
        b'<' if b1 == b'<' => (T::Shl, 2),
        b'<' if b1 == b'=' => (T::LtEq, 2),
        b'<' => (T::Lt, 1),
        // `>=` собирает разбор: в `x: A<B>= 1` это два разных знака.
        b'>' => (T::Gt, 1),
        b'&' if b1 == b'&' && b2 == b'=' => (T::AssignOp, 3),
        b'&' if b1 == b'&' => (T::AndAnd, 2),
        b'&' if b1 == b'=' => (T::AssignOp, 2),
        b'&' => (T::And, 1),
        b'|' if b1 == b'|' && b2 == b'=' => (T::AssignOp, 3),
        b'|' if b1 == b'|' => (T::OrOr, 2),
        b'|' if b1 == b'=' => (T::AssignOp, 2),
        b'|' => (T::Or, 1),
        b'^' if b1 == b'=' => (T::AssignOp, 2),
        b'^' => (T::Caret, 1),
        b'+' if b1 == b'+' => (T::PlusPlus, 2),
        b'+' if b1 == b'=' => (T::AssignOp, 2),
        b'+' => (T::Plus, 1),
        b'-' if b1 == b'-' => (T::MinusMinus, 2),
        b'-' if b1 == b'=' => (T::AssignOp, 2),
        b'-' => (T::Minus, 1),
        b'*' if b1 == b'*' && b2 == b'=' => (T::AssignOp, 3),
        b'*' if b1 == b'*' => (T::StarStar, 2),
        b'*' if b1 == b'=' => (T::AssignOp, 2),
        b'*' => (T::Star, 1),
        b'/' if b1 == b'=' => (T::AssignOp, 2),
        b'/' => (T::Slash, 1),
        b'%' if b1 == b'=' => (T::AssignOp, 2),
        b'%' => (T::Slash, 1),
        b'~' => (T::Tilde, 1),
        b'@' => (T::At, 1),
        b'#' if is_word_byte(b1) || b1 >= 0x80 || (b1 == b'\\' && b3 > 0) => {
            (T::Private, word_end(bytes, at + 1) - at)
        }
        _ => (T::Unknown, 1),
    }
}

/// После такого токена в JavaScript стоит значение, а не новый оператор.
fn starts_value(kind: T) -> bool {
    matches!(
        kind,
        T::Return
            | T::Typeof
            | T::Case
            | T::In
            | T::Of
            | T::Instanceof
            | T::New
            | T::Void
            | T::Delete
            | T::Throw
            | T::Yield
            | T::Await
            | T::DefaultWord
            | T::LParen
            | T::LBracket
            | T::Comma
            | T::Question
            | T::Coalesce
            | T::Eq
            | T::AssignOp
            | T::EqEq
            | T::AndAnd
            | T::OrOr
            | T::And
            | T::Or
            | T::Caret
            | T::Plus
            | T::Minus
            | T::Star
            | T::StarStar
            | T::Slash
            | T::Bang
            | T::Tilde
            | T::Spread
            | T::TemplateOpen
            | T::Lt
            | T::LtEq
            | T::Shl
    )
}

impl Lexer {
    fn push(&mut self, kind: T, start: usize, end: usize) -> usize {
        self.tokens.push(Token {
            kind,
            start,
            end,
            pair: NONE,
            newline: self.newline,
            mark: false,
            comment: self.comment,
        });
        self.newline = false;
        self.comment = NONE;
        self.at = end;
        self.tokens.len() - 1
    }

    fn mode(&self) -> Option<Mode> {
        match self.stack.last() {
            Some(open) => Some(open.mode),
            None => None,
        }
    }

    fn enter(&mut self, mode: Mode, token: usize) {
        match mode {
            Mode::Paren => self.parens += 1,
            Mode::Bracket => self.squares += 1,
            Mode::Brace => self.braces += 1,
            _ => {}
        }
        self.stack.push(Open { mode, token });
    }

    fn pop(&mut self) -> Option<Open> {
        let open = self.stack.pop()?;
        match open.mode {
            Mode::Paren => self.parens = self.parens.saturating_sub(1),
            Mode::Bracket => self.squares = self.squares.saturating_sub(1),
            Mode::Brace => self.braces = self.braces.saturating_sub(1),
            _ => {}
        }
        Some(open)
    }

    fn link(&mut self, first: usize, second: usize) {
        if first < self.tokens.len() && second < self.tokens.len() {
            self.tokens[first].pair = second;
            self.tokens[second].pair = first;
        }
    }

    /// Закрывает ближайшую скобку вида `mode`, если такая открыта.
    fn close(&mut self, mode: Mode, token: usize) {
        let count = match mode {
            Mode::Paren => self.parens,
            Mode::Bracket => self.squares,
            _ => self.braces,
        };
        if count == 0 {
            return;
        }
        while let Some(open) = self.pop() {
            if open.mode == mode {
                self.link(open.token, token);
                return;
            }
        }
    }

    fn last_kind(&self, back: usize) -> T {
        if self.tokens.len() < back {
            return T::Eof;
        }
        match self.tokens.get(self.tokens.len() - back) {
            Some(token) => token.kind,
            None => T::Eof,
        }
    }

    /// Метка парной скобки последнего токена.
    fn last_pair_mark(&self) -> Option<bool> {
        let last = self.tokens.last()?;
        match self.tokens.get(last.pair) {
            Some(token) => Some(token.mark),
            None => None,
        }
    }

    /// Последний токен `}` закрывает стрелку, функцию или класс внутри выражения:
    /// дальше идёт операция, а не новый оператор.
    fn closes_value(&self) -> bool {
        let open = match self.tokens.last() {
            Some(last) => last.pair,
            None => return false,
        };
        if open == NONE {
            return false;
        }
        let mut at = open;
        match self.kind_before(at) {
            T::Arrow => return true,
            T::RParen => {
                at = self.tokens[at - 1].pair;
                if at == NONE {
                    return false;
                }
                if is_word(self.kind_before(at)) && self.kind_before(at) != T::Function {
                    at -= 1;
                }
                if self.kind_before(at) == T::Star {
                    at -= 1;
                }
                if self.kind_before(at) != T::Function {
                    return false;
                }
                at -= 1;
                if self.kind_before(at) == T::Async {
                    at -= 1;
                }
            }
            T::Class => at -= 1,
            name if is_word(name) && self.kind_before(at - 1) == T::Class => at -= 2,
            _ => return false,
        }
        let before = self.kind_before(at);
        before != T::DefaultWord && starts_value(before)
    }

    fn kind_before(&self, at: usize) -> T {
        if at == 0 {
            return T::Eof;
        }
        match self.tokens.get(at - 1) {
            Some(token) => token.kind,
            None => T::Eof,
        }
    }

    /// Ждёт ли грамматика здесь операнд, а не операцию. От этого зависит, что
    /// значат `/` и `<`.
    fn operand_expected(&self) -> bool {
        let last = self.last_kind(1);
        let member = matches!(self.last_kind(2), T::Dot | T::OptionalDot);
        match last {
            T::Eof => true,
            T::RParen => self.last_pair_mark() == Some(true),
            // После блока начинается оператор, после литерала объекта идёт операция.
            T::RBrace => self.last_pair_mark() == Some(false) && !self.closes_value(),
            T::Ident
            | T::Private
            | T::String
            | T::Number
            | T::Regex
            | T::RBracket
            | T::TemplateEnd
            | T::JsxEnd
            | T::JsxSelfEnd
            | T::PlusPlus
            | T::MinusMinus
            | T::Super
            | T::This
            | T::Constant => false,
            T::Return
            | T::Typeof
            | T::Case
            | T::Do
            | T::Else
            | T::In
            | T::Instanceof
            | T::New
            | T::Void
            | T::Delete
            | T::Throw
            | T::Yield
            | T::Await
            | T::DefaultWord
            | T::Extends => !member,
            T::Bang => {
                // `имя!` в TypeScript — постфиксная операция.
                let before = self.last_kind(2);
                let glued = self.tokens.len() >= 2
                    && self.tokens[self.tokens.len() - 2].end
                        == self.tokens[self.tokens.len() - 1].start;
                !(self.typescript
                    && glued
                    && (is_name(before) || matches!(before, T::RParen | T::RBracket | T::This)))
            }
            other => !is_word(other),
        }
    }

    /// Открывает ли `{` литерал объекта (или иное выражение), а не блок.
    fn brace_is_value(&self) -> bool {
        match self.last_kind(1) {
            T::Colon => match self.stack.last() {
                Some(open) => match open.mode {
                    Mode::Paren | Mode::Bracket => true,
                    _ => match self.tokens.get(open.token) {
                        Some(token) => token.mark,
                        None => false,
                    },
                },
                None => false,
            },
            other => starts_value(other),
        }
    }

    /// Регулярное выражение с начала `/`; `None` — это деление.
    fn regex_end(&mut self, bytes: &[u8]) -> Option<usize> {
        if self.at < self.no_regex {
            return None;
        }
        let mut end = self.at + 1;
        let mut class = false;
        while end < bytes.len() {
            match bytes[end] {
                b'\n' => break,
                b'\\' => end += 1,
                b'[' => class = true,
                b']' => class = false,
                b'/' if !class => {
                    end += 1;
                    while byte_at(bytes, end).is_ascii_lowercase() {
                        end += 1;
                    }
                    return Some(end);
                }
                _ => {}
            }
            end += 1;
        }
        self.no_regex = end;
        None
    }

    /// Пробелы и комментарии. Истина — что-то пропущено.
    fn skip_blank(&mut self, bytes: &[u8]) -> bool {
        let byte = byte_at(bytes, self.at);
        if byte == b'\n' {
            self.newline = true;
            self.at += 1;
            return true;
        }
        if byte == b' ' || (9..=13).contains(&byte) {
            self.at += 1;
            return true;
        }
        if byte >= 0x80 {
            if let Some((found, length)) = char_at(bytes, self.at) {
                if is_space(found) {
                    if found == '\u{2028}' || found == '\u{2029}' {
                        self.newline = true;
                    }
                    self.at += length;
                    return true;
                }
            }
            return false;
        }
        if byte != b'/' {
            return false;
        }
        let start = self.at;
        let second = byte_at(bytes, start + 1);
        let mut end = start + 2;
        if second == b'/' {
            while end < bytes.len() && !ends_line(bytes, end) {
                end += 1;
            }
        } else if second == b'*' {
            loop {
                if end >= bytes.len() {
                    end = bytes.len();
                    break;
                }
                if bytes[end] == b'*' && byte_at(bytes, end + 1) == b'/' {
                    end += 2;
                    break;
                }
                // В TypeScript перевод строки внутри комментария оператор не кончает.
                if bytes[end] == b'\n' && !self.typescript {
                    self.newline = true;
                }
                end += 1;
            }
        } else {
            return false;
        }
        self.comment = self.comments.len();
        self.comments.push(Comment { start, end });
        self.at = end;
        true
    }

    /// Стоим ли в операторе, а не внутри скобок, шаблона или литерала объекта.
    fn in_statement(&self) -> bool {
        match self.stack.last() {
            Some(open) => {
                open.mode == Mode::Brace
                    && matches!(self.tokens.get(open.token), Some(token) if !token.mark)
            }
            None => true,
        }
    }

    /// Наследие браузеров: `<!--` там, где ждут операнд, и `-->` в начале строки
    /// прячут остаток строки.
    fn skip_html_comment(&mut self, bytes: &[u8]) -> bool {
        let rest = match bytes.get(self.at..) {
            Some(rest) => rest,
            None => return false,
        };
        let opens = rest.starts_with(b"<!--") && self.operand_expected();
        // Внутри скобок `n\n--> 0` — это «n-- > 0»: точку с запятой там не вставить.
        let statement = self.in_statement();
        let closes =
            rest.starts_with(b"-->") && ((self.newline && statement) || self.operand_expected());
        if !opens && !closes {
            return false;
        }
        let start = self.at;
        while self.at < bytes.len() && !ends_line(bytes, self.at) {
            self.at += 1;
        }
        self.comment = self.comments.len();
        self.comments.push(Comment {
            start,
            end: self.at,
        });
        true
    }

    fn lex_template(&mut self, bytes: &[u8]) {
        let mut end = self.at;
        while end < bytes.len() {
            match bytes[end] {
                b'\\' => end += 1,
                b'`' => {
                    let token = self.push(T::TemplateEnd, end, end + 1);
                    if let Some(open) = self.pop() {
                        self.link(open.token, token);
                    }
                    return;
                }
                b'$' if byte_at(bytes, end + 1) == b'{' => {
                    let token = self.push(T::TemplateOpen, end, end + 2);
                    self.tokens[token].mark = true;
                    self.enter(Mode::Brace, token);
                    return;
                }
                _ => {}
            }
            end += 1;
        }
        self.at = bytes.len();
    }

    /// Обобщённая функция, а не тег: `<T,>(…)`, `<T extends X>(…)`, `<T>(…) =>`.
    /// Проверка нужна только в .tsx: там `<T>` бывает и тем и другим.
    fn looks_generic(&self, bytes: &[u8]) -> bool {
        let mut at = skip_gaps(bytes, self.at + 1);
        let mut end = word_end(bytes, at);
        if end == at {
            return false;
        }
        if &bytes[at..end] == b"const" {
            at = skip_gaps(bytes, end);
            end = word_end(bytes, at);
            if end > at {
                return true;
            }
        }
        let next = skip_gaps(bytes, end);
        match byte_at(bytes, next) {
            b',' | b'=' => true,
            // Flow: `<T: Object>(a: T) => …`, а не тег `<a:b>`.
            b':' => self.flow && byte_at(bytes, next + 1).is_ascii_whitespace(),
            b'e' => {
                let word = word_end(bytes, next);
                let after = byte_at(bytes, skip_gaps(bytes, word));
                word - next == 7
                    && &bytes[next..word] == b"extends"
                    && after != b'='
                    && after != b'>'
                    && after != b'/'
            }
            b'>' => {
                let paren = skip_gaps(bytes, next + 1);
                if byte_at(bytes, paren) != b'(' {
                    return false;
                }
                let close = skip_gaps(bytes, paren_end(bytes, paren));
                byte_at(bytes, close) == b':'
                    || (byte_at(bytes, close) == b'=' && byte_at(bytes, close + 1) == b'>')
            }
            _ => false,
        }
    }

    fn starts_jsx(&self, bytes: &[u8]) -> bool {
        if !self.jsx || !self.operand_expected() {
            return false;
        }
        let next = byte_at(bytes, skip_gaps(bytes, self.at + 1));
        if !(next.is_ascii_alphabetic()
            || next == b'_'
            || next == b'$'
            || next == b'>'
            || next >= 0x80)
        {
            return false;
        }
        !(self.typescript && self.looks_generic(bytes))
    }

    fn open_jsx(&mut self) {
        let start = self.at;
        let token = self.push(T::JsxOpen, start, start + 1);
        self.enter(Mode::JsxTag, token);
    }

    fn lex_jsx_children(&mut self, bytes: &[u8]) {
        let mut end = self.at;
        while end < bytes.len() && bytes[end] != b'<' && bytes[end] != b'{' {
            end += 1;
        }
        self.at = end;
        if end >= bytes.len() {
            return;
        }
        if bytes[end] == b'{' {
            let token = self.push(T::LBrace, end, end + 1);
            self.tokens[token].mark = true;
            self.enter(Mode::Brace, token);
            return;
        }
        let next = skip_spaces(bytes, end + 1);
        if byte_at(bytes, next) == b'/' {
            let token = self.push(T::JsxCloseOpen, end, next + 1);
            self.enter(Mode::JsxClosing, token);
        } else {
            self.open_jsx();
        }
    }

    fn lex_jsx_tag(&mut self, bytes: &[u8], closing: bool) {
        if self.skip_blank(bytes) {
            return;
        }
        let start = self.at;
        let byte = bytes[start];
        match byte {
            b'>' => {
                let token = self.push(T::JsxEnd, start, start + 1);
                if let Some(open) = self.pop() {
                    if closing {
                        // Закрыт и элемент: под закрывающим тегом лежат его дети.
                        if let Some(element) = self.pop() {
                            self.link(element.token, token);
                        }
                    } else {
                        self.enter(Mode::JsxChildren, open.token);
                    }
                }
            }
            b'/' if byte_at(bytes, skip_spaces(bytes, start + 1)) == b'>' => {
                let end = skip_spaces(bytes, start + 1) + 1;
                let token = self.push(T::JsxSelfEnd, start, end);
                if let Some(open) = self.pop() {
                    self.link(open.token, token);
                }
            }
            b'{' => {
                let token = self.push(T::LBrace, start, start + 1);
                self.tokens[token].mark = true;
                self.enter(Mode::Brace, token);
            }
            b'"' | b'\'' => {
                let mut end = start + 1;
                while end < bytes.len() && bytes[end] != byte {
                    end += 1;
                }
                let end = if end < bytes.len() { end + 1 } else { end };
                self.push(T::String, start, end);
            }
            b'<' if self.last_kind(1) == T::Eq => self.open_jsx(),
            b'<' => self.at = angle_end(bytes, start),
            b'=' => {
                self.push(T::Eq, start, start + 1);
            }
            b'.' => {
                self.push(T::Dot, start, start + 1);
            }
            b':' => {
                self.push(T::Colon, start, start + 1);
            }
            _ => {
                let mut end = word_end(bytes, start);
                while byte_at(bytes, end) == b'-' {
                    end = word_end(bytes, end + 1);
                }
                if end > start {
                    self.push(T::Ident, start, end);
                } else {
                    let length = match char_at(bytes, start) {
                        Some((_, length)) => length,
                        None => 1,
                    };
                    self.push(T::Unknown, start, start + length);
                }
            }
        }
    }

    fn lex_bracket(&mut self, byte: u8) -> bool {
        let start = self.at;
        match byte {
            b'(' => {
                let control = matches!(self.last_kind(1), T::If | T::While | T::For | T::With)
                    && !matches!(self.last_kind(2), T::Dot | T::OptionalDot);
                let wait = self.last_kind(1) == T::Await && self.last_kind(2) == T::For;
                let token = self.push(T::LParen, start, start + 1);
                self.tokens[token].mark = control || wait;
                self.enter(Mode::Paren, token);
            }
            b'[' => {
                let token = self.push(T::LBracket, start, start + 1);
                self.enter(Mode::Bracket, token);
            }
            b'{' => {
                let value = self.brace_is_value();
                let token = self.push(T::LBrace, start, start + 1);
                self.tokens[token].mark = value;
                self.enter(Mode::Brace, token);
            }
            b')' => {
                let token = self.push(T::RParen, start, start + 1);
                self.close(Mode::Paren, token);
            }
            b']' => {
                let token = self.push(T::RBracket, start, start + 1);
                self.close(Mode::Bracket, token);
            }
            b'}' => {
                let token = self.push(T::RBrace, start, start + 1);
                self.close(Mode::Brace, token);
            }
            _ => return false,
        }
        true
    }

    fn lex_code(&mut self, source: &str, bytes: &[u8]) {
        if self.skip_blank(bytes) {
            return;
        }
        let start = self.at;
        let byte = bytes[start];
        if self.lex_bracket(byte) {
            return;
        }
        let next = byte_at(bytes, start + 1);
        if is_word_byte(byte) && !byte.is_ascii_digit()
            || byte >= 0x80
            || (byte == b'\\' && next == b'u')
        {
            let end = word_end(bytes, start);
            let end = if end > start { end } else { start + 1 };
            let token = self.push(word_kind(slice(source, start, end)), start, end);
            if matches!(self.tokens[token].kind, T::New | T::As | T::Satisfies) {
                self.tokens[token].mark = self.in_statement();
            }
        } else if byte.is_ascii_digit() || (byte == b'.' && next.is_ascii_digit()) {
            let end = number_end(bytes, start);
            self.push(T::Number, start, if end > start { end } else { start + 1 });
        } else if byte == b'"' || byte == b'\'' {
            self.push(T::String, start, string_end(bytes, start));
        } else if byte == b'`' {
            let token = self.push(T::TemplateStart, start, start + 1);
            self.enter(Mode::Template, token);
        } else if byte == b'/' && self.operand_expected() {
            match self.regex_end(bytes) {
                Some(end) => {
                    self.push(T::Regex, start, end);
                }
                None => {
                    self.push(T::Slash, start, start + 1);
                }
            }
        } else if byte == b'<' && self.starts_jsx(bytes) {
            self.open_jsx();
        } else if (byte == b'<' || byte == b'-') && self.skip_html_comment(bytes) {
        } else {
            let (kind, length) = sign_token(bytes, start);
            self.push(kind, start, start + if length > 0 { length } else { 1 });
        }
    }
}

/// Конец строки по правилам языка: `\n`, `\r`, U+2028 и U+2029.
fn ends_line(bytes: &[u8], at: usize) -> bool {
    match byte_at(bytes, at) {
        b'\n' | b'\r' => true,
        0xE2 => byte_at(bytes, at + 1) == 0x80 && matches!(byte_at(bytes, at + 2), 0xA8 | 0xA9),
        _ => false,
    }
}

fn skip_spaces(bytes: &[u8], mut at: usize) -> usize {
    while byte_at(bytes, at) == b' ' || (9..=13).contains(&byte_at(bytes, at)) {
        at += 1;
    }
    at
}

/// То же вместе с комментариями. Дальше 4 КиБ не ищет: нужно только для догадки.
fn skip_gaps(bytes: &[u8], at: usize) -> usize {
    let limit = at + 4096;
    let mut at = skip_spaces(bytes, at);
    while byte_at(bytes, at) == b'/' && at < limit {
        let block = match byte_at(bytes, at + 1) {
            b'*' => true,
            b'/' => false,
            _ => return at,
        };
        at += 2;
        while at < bytes.len() && at < limit {
            if block && bytes[at] == b'*' && byte_at(bytes, at + 1) == b'/' {
                at += 2;
                break;
            }
            if !block && bytes[at] == b'\n' {
                break;
            }
            at += 1;
        }
        at = skip_spaces(bytes, at);
    }
    at
}

/// За парной скобкой к `(` в `at`. Дальше 4 КиБ не ищет: это только догадка.
fn paren_end(bytes: &[u8], at: usize) -> usize {
    let mut depth = 0usize;
    let mut end = at;
    let limit = at + 4096;
    while end < bytes.len() && end < limit {
        match bytes[end] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return end + 1;
                }
            }
            _ => {}
        }
        end += 1;
    }
    end
}

/// За `>` к `<` в `at`: аргументы типа у тега JSX. Дальше 4 КиБ не ищет.
fn angle_end(bytes: &[u8], at: usize) -> usize {
    let mut depth = 0usize;
    let mut end = at;
    let limit = at + 4096;
    while end < bytes.len() && end < limit {
        match bytes[end] {
            b'<' => depth += 1,
            b'>' if end > 0 && bytes[end - 1] != b'=' => {
                depth -= 1;
                if depth == 0 {
                    return end + 1;
                }
            }
            b';' => return at + 1,
            _ => {}
        }
        end += 1;
    }
    at + 1
}

/// Разбивает текст на токены. `jsx` — понимать ли `<тег>`.
pub fn lex(source: &str, typescript: bool, jsx: bool, flow: bool) -> Lexed {
    let bytes = source.as_bytes();
    let mut lexer = Lexer {
        tokens: Vec::new(),
        comments: Vec::new(),
        stack: Vec::new(),
        parens: 0,
        squares: 0,
        braces: 0,
        at: 0,
        newline: false,
        comment: NONE,
        typescript,
        flow,
        jsx,
        no_regex: 0,
    };
    if source.starts_with("#!") {
        while lexer.at < bytes.len() && bytes[lexer.at] != b'\n' {
            lexer.at += 1;
        }
    }
    while lexer.at < bytes.len() {
        match lexer.mode() {
            Some(Mode::Template) => lexer.lex_template(bytes),
            Some(Mode::JsxTag) => lexer.lex_jsx_tag(bytes, false),
            Some(Mode::JsxClosing) => lexer.lex_jsx_tag(bytes, true),
            Some(Mode::JsxChildren) => lexer.lex_jsx_children(bytes),
            _ => lexer.lex_code(source, bytes),
        }
    }
    Lexed {
        tokens: lexer.tokens,
        comments: lexer.comments,
    }
}
