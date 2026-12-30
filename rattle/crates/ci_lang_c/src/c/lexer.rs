//! Лексер C и C++: слова, знаки, строки, комментарии и директивы препроцессора.

use crate::text::{
    at, is_name_byte, is_name_start, is_space, line_end, name_end, next_char, slice, starts_at,
    wide_space,
};
use crate::tokens::{
    AND_AND, ARROW, Comment, ELLIPSIS, GREATER_EQUAL, Kind, OPERATOR, SCOPE, Token,
};

/// Спецификаторы, которые пропускаются перед типом и после него.
pub const MODIFIER: u8 = 1;
pub const PRIMITIVE: u8 = 2;
/// `signed`, `unsigned`, `long`, `short`.
pub const SIZED: u8 = 3;
pub const STRUCT: u8 = 4;
pub const ENUM: u8 = 5;
pub const TYPEDEF: u8 = 6;
pub const EXTERN: u8 = 7;
/// `if`, `while`, `switch`: за скобками идёт оператор.
pub const CONDITION: u8 = 8;
/// `for`, `catch`: то же, но в скобках сразу объявление.
pub const LOOP: u8 = 42;
/// `else`, `do`, `try`: дальше сразу оператор.
pub const LEAD: u8 = 9;
/// `return`, `goto`, `throw`… — начинают оператор, но не объявление.
pub const STATEMENT: u8 = 10;
pub const CASE: u8 = 11;
/// `sizeof`, `alignof`, `offsetof`: похоже на вызов, но не вызов.
pub const SIZEOF: u8 = 12;
/// `__attribute__`, `__declspec`, `alignas`.
pub const ATTRIBUTE: u8 = 13;
pub const ASM: u8 = 14;
/// `NULL`, `true`, `this`…
pub const LITERAL: u8 = 15;
pub const TEMPLATE: u8 = 20;
pub const NAMESPACE: u8 = 21;
pub const USING: u8 = 22;
pub const FRIEND: u8 = 23;
pub const EXPLICIT: u8 = 24;
/// Имя `operator+` целиком.
pub const OPERATOR_NAME: u8 = 25;
/// `operator` перед типом: `operator bool()`.
pub const OPERATOR_CAST: u8 = 26;
pub const NEW: u8 = 27;
pub const TYPENAME: u8 = 28;
pub const DECLTYPE: u8 = 29;
/// `noexcept`, `throw` после параметров.
pub const NOEXCEPT: u8 = 30;
/// `override`, `final`.
pub const VIRTUAL: u8 = 31;
pub const ACCESS: u8 = 32;
pub const STATIC_ASSERT: u8 = 33;
pub const CONCEPT: u8 = 34;
pub const REQUIRES: u8 = 35;
pub const AUTO: u8 = 36;
/// `and`, `or`, `not`…
pub const WORD_OPERATOR: u8 = 37;
pub const DEFAULT: u8 = 38;
pub const DELETE: u8 = 39;
pub const TRY: u8 = 40;
/// `__cdecl` и другие соглашения о вызове.
pub const CALL_MODIFIER: u8 = 41;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Directive {
    Include,
    If,
    Ifdef,
    Elif,
    Else,
    Endif,
    Other,
}

/// Директива: вид, границы логической строки и номер следующего за ней токена.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirectiveLine {
    pub kind: Directive,
    pub start: usize,
    pub end: usize,
    /// Начало текста после имени директивы.
    pub argument: usize,
    pub before: usize,
}

#[derive(Debug, Clone, Default)]
pub struct Lexed {
    pub tokens: Vec<Token>,
    pub comments: Vec<Comment>,
    pub directives: Vec<DirectiveLine>,
}

fn c_word(word: &str) -> u8 {
    match word {
        "static" | "register" | "inline" | "__inline" | "__inline__" | "__forceinline"
        | "thread_local" | "__thread" | "const" | "constexpr" | "volatile" | "restrict"
        | "__restrict__" | "__extension__" | "_Atomic" | "_Noreturn" | "noreturn" | "_Nonnull" => {
            MODIFIER
        }
        "bool" | "char" | "int" | "float" | "double" | "void" | "size_t" | "ssize_t"
        | "ptrdiff_t" | "intptr_t" | "uintptr_t" | "charptr_t" | "nullptr_t" | "max_align_t"
        | "int8_t" | "int16_t" | "int32_t" | "int64_t" | "uint8_t" | "uint16_t" | "uint32_t"
        | "uint64_t" | "char8_t" | "char16_t" | "char32_t" | "char64_t" => PRIMITIVE,
        "signed" | "unsigned" | "long" | "short" => SIZED,
        "struct" | "union" => STRUCT,
        "enum" => ENUM,
        "typedef" => TYPEDEF,
        "extern" => EXTERN,
        "if" | "while" | "switch" => CONDITION,
        "for" => LOOP,
        "__except" => CONDITION,
        "else" | "do" | "__finally" => LEAD,
        "return" | "goto" | "break" | "continue" => STATEMENT,
        "case" => CASE,
        "default" => DEFAULT,
        "sizeof" | "__alignof__" | "__alignof" | "_alignof" | "alignof" | "_Alignof"
        | "offsetof" | "_Generic" => SIZEOF,
        "__attribute__" | "__attribute" | "__declspec" | "alignas" | "_Alignas" | "__based" => {
            ATTRIBUTE
        }
        "asm" | "__asm__" | "__asm" => ASM,
        "TRUE" | "true" | "FALSE" | "false" | "NULL" | "nullptr" => LITERAL,
        "__cdecl" | "__clrcall" | "__stdcall" | "__fastcall" | "__thiscall" | "__vectorcall" => {
            CALL_MODIFIER
        }
        _ => 0,
    }
}

fn cpp_word(word: &str) -> u8 {
    match word {
        "mutable" | "constinit" | "consteval" | "virtual" | "__restrict" | "__sptr" | "__uptr"
        | "_unaligned" | "__unaligned" => MODIFIER,
        "class" => STRUCT,
        "catch" => LOOP,
        "try" => TRY,
        "co_return" | "co_yield" | "co_await" => STATEMENT,
        "throw" | "noexcept" => NOEXCEPT,
        "this" => LITERAL,
        "template" => TEMPLATE,
        "namespace" => NAMESPACE,
        "using" => USING,
        "friend" => FRIEND,
        "explicit" => EXPLICIT,
        "operator" => OPERATOR_CAST,
        "new" => NEW,
        "delete" => DELETE,
        "typename" => TYPENAME,
        "decltype" => DECLTYPE,
        "override" | "final" => VIRTUAL,
        "public" | "private" | "protected" => ACCESS,
        "static_assert" => STATIC_ASSERT,
        "concept" => CONCEPT,
        "requires" => REQUIRES,
        "auto" => AUTO,
        "and" | "or" | "not" | "xor" | "bitand" | "bitor" | "compl" | "and_eq" | "or_eq"
        | "xor_eq" | "not_eq" => WORD_OPERATOR,
        _ => c_word(word),
    }
}

fn word_code(word: &str, cpp: bool) -> u8 {
    if cpp {
        return cpp_word(word);
    }
    if word == "auto" {
        return MODIFIER;
    }
    c_word(word)
}

pub fn is_number_start(bytes: &[u8], offset: usize) -> bool {
    let b = at(bytes, offset);
    b.is_ascii_digit() || (b == b'.' && at(bytes, offset + 1).is_ascii_digit())
}

/// Число: цифры, буквы суффиксов, `'`, точка и знак после экспоненты.
pub fn number_end(bytes: &[u8], offset: usize) -> usize {
    let hex = at(bytes, offset) == b'0' && (at(bytes, offset + 1) | 0x20) == b'x';
    let mut i = offset;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_alphanumeric() || b == b'_' || b == b'.' {
            i += 1;
        } else if b == b'\'' && at(bytes, i + 1).is_ascii_alphanumeric() {
            i += 2;
        } else if (b == b'+' || b == b'-') && i > offset {
            let e = bytes[i - 1] | 0x20;
            if (e == b'e' && !hex) || (e == b'p' && hex) {
                i += 1;
            } else {
                break;
            }
        } else {
            break;
        }
    }
    i
}

/// Литерал в кавычках с экранированием `\`; без закрывающей кавычки кончается
/// вместе со строкой.
pub fn quoted_end(bytes: &[u8], offset: usize) -> usize {
    let quote = at(bytes, offset);
    let mut i = offset + 1;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            i += 2;
            if at(bytes, i - 1) == b'\r' && at(bytes, i) == b'\n' {
                i += 1;
            }
            continue;
        }
        if b == quote {
            return i + 1;
        }
        if b == b'\n' {
            return i;
        }
        i += 1;
    }
    bytes.len()
}

/// `R"метка(…)метка"`: `offset` — позиция кавычки.
fn raw_string_end(bytes: &[u8], offset: usize) -> usize {
    let mut open = offset + 1;
    while open < bytes.len() && open - offset <= 17 && bytes[open] != b'(' {
        open += 1;
    }
    if at(bytes, open) != b'(' {
        return quoted_end(bytes, offset);
    }
    let label = &bytes[offset + 1..open];
    let mut i = open + 1;
    while i < bytes.len() {
        if bytes[i] == b')'
            && starts_at(bytes, i + 1, label)
            && at(bytes, i + 1 + label.len()) == b'"'
        {
            return i + label.len() + 2;
        }
        i += 1;
    }
    bytes.len()
}

/// `/* … */` с позиции `offset`.
pub fn block_comment_end(bytes: &[u8], offset: usize) -> usize {
    let mut i = offset + 2;
    while i < bytes.len() {
        if bytes[i] == b'*' && at(bytes, i + 1) == b'/' {
            return i + 2;
        }
        i += 1;
    }
    bytes.len()
}

/// Составной знак с позиции `offset`: код и длина.
fn punct(bytes: &[u8], offset: usize) -> (u8, usize) {
    let a = at(bytes, offset);
    let b = at(bytes, offset + 1);
    let c = at(bytes, offset + 2);
    match (a, b) {
        (b':', b':') => (SCOPE, 2),
        (b'-', b'>') => (ARROW, if c == b'*' { 3 } else { 2 }),
        (b'&', b'&') => (AND_AND, 2),
        (b'.', b'.') => {
            if c == b'.' {
                (ELLIPSIS, 3)
            } else {
                (b'.', 1)
            }
        }
        (b'>', b'=') => (GREATER_EQUAL, 2),
        (b'<', b'<') => (OPERATOR, if c == b'=' { 3 } else { 2 }),
        (b'<', b'=') => (OPERATOR, if c == b'>' { 3 } else { 2 }),
        (b'|', b'|') | (b'+', b'+') | (b'-', b'-') => (OPERATOR, 2),
        (b'=', b'=')
        | (b'!', b'=')
        | (b'+', b'=')
        | (b'-', b'=')
        | (b'*', b'=')
        | (b'/', b'=')
        | (b'%', b'=')
        | (b'&', b'=')
        | (b'|', b'=')
        | (b'^', b'=') => (OPERATOR, 2),
        _ => (a, 1),
    }
}

struct Lexer {
    out: Lexed,
    cpp: bool,
}

impl Lexer {
    fn push(&mut self, kind: Kind, code: u8, start: usize, end: usize) {
        self.out.tokens.push(Token {
            kind,
            code,
            start,
            end,
        });
    }

    /// C++: конец литерала вместе со своим суффиксом, `"a"_s`.
    fn literal_end(&self, bytes: &[u8], close: usize) -> usize {
        let mut end = close;
        if self.cpp {
            end = name_end(bytes, close);
        }
        end
    }

    fn word(&mut self, bytes: &[u8], source: &str, start: usize) -> usize {
        let mut end = name_end(bytes, start);
        while at(bytes, end) == b'$' {
            end = name_end(bytes, end + 1);
        }
        let word = slice(source, start, end);
        let next = at(bytes, end);
        if next == b'"' || next == b'\'' {
            let prefix = word == "L" || word == "u" || word == "U" || word == "u8";
            if prefix {
                let close = self.literal_end(bytes, quoted_end(bytes, end));
                self.push(Kind::Str, next, start, close);
                return close;
            }
            let raw = word == "R" || word == "LR" || word == "uR" || word == "UR" || word == "u8R";
            if raw && self.cpp && next == b'"' {
                let close = self.literal_end(bytes, raw_string_end(bytes, end));
                self.push(Kind::Str, next, start, close);
                return close;
            }
        }
        let mut code = if word.len() > 16 {
            0
        } else {
            word_code(word, self.cpp)
        };
        if code == PRIMITIVE {
            // `std::size_t` — обычное имя.
            if let Some(last) = self.out.tokens.last() {
                if last.kind == Kind::Punct && last.code == SCOPE {
                    code = 0;
                }
            }
        }
        if code == OPERATOR_CAST {
            let name = operator_name_end(bytes, end);
            if name > end {
                self.push(Kind::Word, OPERATOR_NAME, start, name);
                return name;
            }
        }
        self.push(Kind::Word, code, start, end);
        end
    }

    /// Директива до конца логической строки: `\` в конце её продолжает, а
    /// комментарий `/* … */` может перейти на следующие строки.
    fn directive(&mut self, bytes: &[u8], source: &str, start: usize) -> usize {
        let mut word = start + 1;
        while at(bytes, word) == b' ' || at(bytes, word) == b'\t' {
            word += 1;
        }
        let argument = name_end(bytes, word);
        let kind = match slice(source, word, argument) {
            "include" => Directive::Include,
            "if" => Directive::If,
            "ifdef" | "ifndef" => Directive::Ifdef,
            "elif" | "elifdef" | "elifndef" => Directive::Elif,
            "else" => Directive::Else,
            "endif" => Directive::Endif,
            _ => Directive::Other,
        };
        let mut i = argument;
        let mut line_comment = false;
        while i < bytes.len() && bytes[i] != b'\n' {
            if bytes[i] == b'\\' {
                i += if at(bytes, i + 1) == b'\r' && at(bytes, i + 2) == b'\n' {
                    3
                } else {
                    2
                };
            } else if !line_comment && bytes[i] == b'/' && at(bytes, i + 1) == b'/' {
                line_comment = true;
                i += 2;
            } else if !line_comment && bytes[i] == b'/' && at(bytes, i + 1) == b'*' {
                i = block_comment_end(bytes, i);
            } else {
                i += 1;
            }
        }
        let end = i.min(bytes.len());
        let before = self.out.tokens.len();
        self.out.directives.push(DirectiveLine {
            kind,
            start,
            end,
            argument,
            before,
        });
        end
    }

    fn step(&mut self, bytes: &[u8], source: &str, i: usize) -> usize {
        let b = bytes[i];
        let next = at(bytes, i + 1);
        if b == b'/' && next == b'/' {
            let mut end = line_end(bytes, i);
            // `\` в конце строки продолжает комментарий.
            while end < bytes.len()
                && (bytes[end - 1] == b'\\'
                    || (bytes[end - 1] == b'\r' && at(bytes, end.saturating_sub(2)) == b'\\'))
            {
                end = line_end(bytes, end + 1);
            }
            let before = self.out.tokens.len();
            self.out.comments.push(Comment {
                start: i,
                end,
                before,
            });
            return end;
        }
        if b == b'/' && next == b'*' {
            let end = block_comment_end(bytes, i);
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
        if is_name_start(b) || b == b'$' {
            return self.word(bytes, source, i);
        }
        if is_number_start(bytes, i) {
            let end = number_end(bytes, i);
            // `0` отмечен: `= 0;` бывает у чисто виртуальных методов.
            let zero = u8::from(end == i + 1 && b == b'0');
            self.push(Kind::Number, zero, i, end);
            return end;
        }
        if b == b'"' || b == b'\'' {
            let end = self.literal_end(bytes, quoted_end(bytes, i));
            self.push(Kind::Str, b, i, end);
            return end;
        }
        if b.is_ascii_punctuation() {
            let (code, len) = punct(bytes, i);
            self.push(Kind::Punct, code, i, i + len);
            return i + len;
        }
        let end = next_char(bytes, i);
        self.push(Kind::Other, 0, i, end);
        end
    }
}

/// Конец пробелов и комментариев с позиции `from`.
pub fn gap_end(bytes: &[u8], from: usize) -> usize {
    let mut i = from;
    while i < bytes.len() {
        let space = wide_space(bytes, i);
        if is_space(bytes[i]) {
            i += 1;
        } else if space > 0 {
            i += space;
        } else if bytes[i] == b'/' && at(bytes, i + 1) == b'/' {
            i = line_end(bytes, i);
        } else if bytes[i] == b'/' && at(bytes, i + 1) == b'*' {
            i = block_comment_end(bytes, i);
        } else {
            break;
        }
    }
    i
}

/// Конец имени операторной функции после слова `operator`; без знака (то есть
/// `operator bool`) возвращает `offset`.
fn operator_name_end(bytes: &[u8], offset: usize) -> usize {
    let i = gap_end(bytes, offset);
    for (open, close) in [(b'(', b')'), (b'[', b']')] {
        if at(bytes, i) == open {
            let j = gap_end(bytes, i + 1);
            return if at(bytes, j) == close { j + 1 } else { offset };
        }
    }
    if starts_at(bytes, i, b"\"\"") {
        // `operator ""_km`: слово после кавычек — отдельный токен.
        return i + 2;
    }
    for word in ["new", "delete"] {
        let end = i + word.len();
        if starts_at(bytes, i, word.as_bytes()) && !is_name_byte(at(bytes, end)) {
            let j = gap_end(bytes, end);
            let close = gap_end(bytes, j + 1);
            return if at(bytes, j) == b'[' && at(bytes, close) == b']' {
                close + 1
            } else {
                end
            };
        }
    }
    let b = at(bytes, i);
    if b.is_ascii_punctuation()
        && b != b'_'
        && b != b':'
        && b != b';'
        && b != b')'
        && b != b'}'
        && b != b'{'
    {
        if starts_at(bytes, i, b">>=") {
            return i + 3;
        }
        if starts_at(bytes, i, b">>") {
            return i + 2;
        }
        return i + punct(bytes, i).1;
    }
    offset
}

pub fn tokenize(source: &str, cpp: bool) -> Lexed {
    let bytes = source.as_bytes();
    let mut lexer = Lexer {
        out: Lexed::default(),
        cpp,
    };
    let mut i = if starts_at(bytes, 0, &[0xEF, 0xBB, 0xBF]) {
        3
    } else {
        0
    };
    // Директива начинается с первого непробельного символа строки.
    let mut line_start = true;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' {
            line_start = true;
            i += 1;
        } else if is_space(b) {
            i += 1;
        } else if b == b'\\' && (at(bytes, i + 1) == b'\n' || at(bytes, i + 1) == b'\r') {
            i += 1;
        } else if b == b'#' && line_start {
            i = lexer.directive(bytes, source, i);
        } else {
            let comment = b == b'/' && (at(bytes, i + 1) == b'*' || at(bytes, i + 1) == b'/');
            i = lexer.step(bytes, source, i);
            if !comment {
                line_start = false;
            }
        }
    }
    lexer.out
}
