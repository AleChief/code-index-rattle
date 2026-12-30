//! Лексер PHP: текст HTML между `?>` и `<?php`, строки со вставками, heredoc,
//! имена с `\`, переменные.

use crate::c::lexer::block_comment_end;
use crate::text::{
    at, is_name_byte, is_name_start, is_space, line_end, name_end, next_char, slice, starts_at,
    wide_space,
};
use crate::tokens::{
    AND_AND, ARROW, COALESCE, Comment, FAT_ARROW, Kind, OPERATOR, SAFE_DOT, SCOPE, Token,
};

pub const MODIFIER: u8 = 1;
/// `class`, `interface`, `trait`, `enum`.
pub const CLASS: u8 = 2;
pub const INTERFACE: u8 = 3;
pub const ENUM: u8 = 4;
pub const FUNCTION: u8 = 5;
pub const EXTENDS: u8 = 6;
pub const IMPLEMENTS: u8 = 7;
pub const USE: u8 = 8;
pub const AS: u8 = 9;
pub const INCLUDE: u8 = 10;
pub const NEW: u8 = 11;
/// `if`, `while`, `for`, `foreach`, `switch`, `declare`: после скобок возможно `:`.
pub const CONTROL: u8 = 12;
/// `endif`, `endwhile`…
pub const END: u8 = 13;
/// Остальные ключевые слова: скобка после них — не вызов.
pub const KEYWORD: u8 = 14;
pub const CONST: u8 = 15;
/// `static`: и модификатор, и имя класса.
pub const STATIC: u8 = 16;
pub const ELSE: u8 = 17;
/// Типы, которые бывают в приведении: `(int)`.
pub const TYPE: u8 = 100;
/// `$name`, `$$name`.
pub const VARIABLE: u8 = 101;
/// Имя с `\`.
pub const PATH: u8 = 102;
/// Код Punct: кусок HTML между `?>` и `<?php`.
pub const INLINE: u8 = 250;

#[derive(Debug, Clone, Default)]
pub struct Lexed {
    pub tokens: Vec<Token>,
    pub comments: Vec<Comment>,
}

fn word_code(word: &str) -> u8 {
    match word {
        "abstract" | "final" | "readonly" | "public" | "protected" | "private" | "var" => MODIFIER,
        "static" => STATIC,
        "class" => CLASS,
        "interface" | "trait" => INTERFACE,
        "enum" => ENUM,
        "function" => FUNCTION,
        "extends" => EXTENDS,
        "implements" => IMPLEMENTS,
        "use" => USE,
        "as" => AS,
        "include" | "include_once" | "require" | "require_once" => INCLUDE,
        "new" => NEW,
        "const" => CONST,
        "if" | "while" | "for" | "foreach" | "switch" | "declare" | "elseif" => CONTROL,
        "else" => ELSE,
        "endif" | "endwhile" | "endfor" | "endforeach" | "endswitch" | "enddeclare" => END,
        "array" | "binary" | "bool" | "boolean" | "double" | "int" | "integer" | "float"
        | "object" | "real" | "string" | "unset" => TYPE,
        "echo" | "exit" | "print" | "return" | "throw" | "try" | "catch" | "finally" | "goto"
        | "continue" | "break" | "do" | "match" | "default" | "case" | "clone" | "yield"
        | "and" | "or" | "xor" | "instanceof" | "insteadof" | "fn" | "list" | "global"
        | "namespace" | "callable" | "from" => KEYWORD,
        _ => 0,
    }
}

/// Незакрытая строка со вставками.
#[derive(Debug, Clone, Copy)]
struct Open {
    /// `"`, `` ` `` либо 0 — heredoc.
    quote: u8,
    /// Метка heredoc в исходнике.
    label: (usize, usize),
    /// Глубина `{` внутри вставки.
    depth: usize,
}

struct Lexer {
    out: Lexed,
    strings: Vec<Open>,
}

fn number_end(bytes: &[u8], offset: usize) -> usize {
    let mut i = offset;
    while i < bytes.len() {
        let b = bytes[i];
        let exponent = (b == b'+' || b == b'-')
            && i > offset + 1
            && bytes[i - 1] | 0x20 == b'e'
            && at(bytes, offset + 1) | 0x20 != b'x';
        if b.is_ascii_alphanumeric()
            || b == b'_'
            || (b == b'.' && at(bytes, i + 1) != b'.')
            || exponent
        {
            i += 1;
        } else {
            break;
        }
    }
    i
}

/// Конец строки в одинарных кавычках (переводы строк допустимы).
fn single_end(bytes: &[u8], quote: usize) -> usize {
    let mut i = quote + 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 1;
        } else if bytes[i] == b'\'' {
            return i + 1;
        }
        i += 1;
    }
    bytes.len()
}

/// `//` и `#` кончаются на конце строки либо перед `?>`.
fn comment_end(bytes: &[u8], from: usize) -> usize {
    let end = line_end(bytes, from);
    let mut i = from;
    while i + 1 < end {
        if bytes[i] == b'?' && bytes[i + 1] == b'>' {
            return i;
        }
        i += 1;
    }
    if end > from && bytes[end - 1] == b'\r' {
        end - 1
    } else {
        end
    }
}

fn punct(bytes: &[u8], offset: usize) -> (u8, usize) {
    let a = at(bytes, offset);
    let b = at(bytes, offset + 1);
    let c = at(bytes, offset + 2);
    match (a, b) {
        (b':', b':') => (SCOPE, 2),
        (b'-', b'>') => (ARROW, 2),
        (b'?', b'-') if c == b'>' => (SAFE_DOT, 3),
        (b'=', b'>') => (FAT_ARROW, 2),
        (b'&', b'&') => (AND_AND, 2),
        (b'?', b'?') => (COALESCE, if c == b'=' { 3 } else { 2 }),
        (b'=', b'=') | (b'!', b'=') => (OPERATOR, if c == b'=' { 3 } else { 2 }),
        (b'<', b'=') => (OPERATOR, if c == b'>' { 3 } else { 2 }),
        (b'.', b'.') if c == b'.' => (OPERATOR, 3),
        (b'<', b'<') | (b'>', b'>') | (b'*', b'*') => (OPERATOR, if c == b'=' { 3 } else { 2 }),
        (b'|', b'|') | (b'+', b'+') | (b'-', b'-') | (b'>', b'=') | (b'<', b'>') => (OPERATOR, 2),
        (_, b'=')
            if matches!(
                a,
                b'+' | b'-' | b'*' | b'/' | b'%' | b'.' | b'&' | b'|' | b'^'
            ) =>
        {
            (OPERATOR, 2)
        }
        _ => (a, 1),
    }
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

    /// Текст HTML с позиции `from` до кода: позиция после `<?php`, `<?=`, `<?`.
    fn inline(&mut self, bytes: &[u8], source: &str, from: usize) -> usize {
        let mut i = from;
        while i < bytes.len() {
            if bytes[i] == b'<' && at(bytes, i + 1) == b'?' {
                let mut end = 0;
                if at(bytes, i + 2) == b'=' {
                    end = i + 3;
                } else if i + 5 <= bytes.len()
                    && slice(source, i + 2, i + 5).eq_ignore_ascii_case("php")
                {
                    end = i + 5;
                } else if is_space(at(bytes, i + 2)) || i + 2 >= bytes.len() {
                    end = i + 2;
                }
                if end > 0 {
                    self.push(Kind::Punct, INLINE, from, end);
                    return end;
                }
            }
            i += 1;
        }
        self.push(Kind::Punct, INLINE, from, bytes.len());
        bytes.len()
    }

    /// Кончается ли heredoc с меткой на строке, которая начинается с `line`.
    fn heredoc_end(&self, bytes: &[u8], line: usize, label: (usize, usize)) -> usize {
        let mut i = line;
        while at(bytes, i) == b' ' || at(bytes, i) == b'\t' {
            i += 1;
        }
        let len = label.1 - label.0;
        if i + len > bytes.len()
            || bytes[i..i + len] != bytes[label.0..label.1]
            || is_name_byte(at(bytes, i + len))
        {
            return 0;
        }
        i + len
    }

    /// Текст строки со вставками с позиции `from`: до вставки `{$` либо до конца.
    fn text(&mut self, bytes: &[u8], start: usize, from: usize) -> usize {
        let top = match self.strings.last() {
            Some(value) => *value,
            None => return from,
        };
        let mut i = from;
        while i < bytes.len() {
            let b = bytes[i];
            if b == b'\\' {
                i += 2;
                continue;
            }
            if top.quote != 0 && b == top.quote {
                i += 1;
                break;
            }
            if top.quote == 0 && b == b'\n' {
                let end = self.heredoc_end(bytes, i + 1, top.label);
                if end > 0 {
                    i = end;
                    break;
                }
            }
            if b == b'{' && at(bytes, i + 1) == b'$' {
                self.push(Kind::Str, b'"', start, i);
                self.push(Kind::Punct, b'(', i, i + 1);
                return i + 1;
            }
            i += 1;
        }
        let end = i.min(bytes.len());
        self.push(Kind::Str, b'"', start, end);
        let _ = self.strings.pop();
        end
    }

    /// `<<<ID`, `<<<"ID"`, `<<<'ID'`: конец токена либо 0.
    fn heredoc(&mut self, bytes: &[u8], start: usize) -> usize {
        let mut i = start + 3;
        while at(bytes, i) == b' ' || at(bytes, i) == b'\t' {
            i += 1;
        }
        let quote = at(bytes, i);
        if quote == b'\'' || quote == b'"' {
            i += 1;
        }
        let end = name_end(bytes, i);
        if end == i || !is_name_start(bytes[i]) {
            return 0;
        }
        let label = (i, end);
        let line = line_end(bytes, end);
        if quote != b'\'' {
            self.strings.push(Open {
                quote: 0,
                label,
                depth: 0,
            });
            return self.text(bytes, start, line);
        }
        let mut i = line;
        while i < bytes.len() {
            let close = self.heredoc_end(bytes, i + 1, label);
            if close > 0 {
                self.push(Kind::Str, b'\'', start, close);
                return close;
            }
            i = line_end(bytes, i + 1);
        }
        self.push(Kind::Str, b'\'', start, bytes.len());
        bytes.len()
    }

    fn step(&mut self, bytes: &[u8], source: &str, i: usize) -> usize {
        let b = bytes[i];
        let next = at(bytes, i + 1);
        if b == b'?' && next == b'>' {
            return self.inline(bytes, source, i);
        }
        if (b == b'/' && (next == b'/' || next == b'*')) || (b == b'#' && next != b'[') {
            let end = if next == b'*' && b == b'/' {
                block_comment_end(bytes, i)
            } else {
                comment_end(bytes, i)
            };
            let before = self.out.tokens.len();
            self.out.comments.push(Comment {
                start: i,
                end,
                before,
            });
            return end;
        }
        if b == b'\'' {
            let end = single_end(bytes, i);
            self.push(Kind::Str, b, i, end);
            return end;
        }
        if b == b'"' || b == b'`' {
            self.strings.push(Open {
                quote: b,
                label: (0, 0),
                depth: 0,
            });
            return self.text(bytes, i, i + 1);
        }
        if b == b'<' && next == b'<' && at(bytes, i + 2) == b'<' {
            let end = self.heredoc(bytes, i);
            if end > 0 {
                return end;
            }
        }
        if b == b'$' {
            // `$name`, `$$name`; прочие `$` — отдельные знаки, `${…}`.
            let mut end = i + 1;
            while at(bytes, end) == b'$' {
                end += 1;
            }
            if is_name_start(at(bytes, end)) {
                let end = name_end(bytes, end);
                self.push(Kind::Word, VARIABLE, i, end);
                return end;
            }
            let mut k = i;
            while k < end {
                self.push(Kind::Punct, b'$', k, k + 1);
                k += 1;
            }
            return end;
        }
        if b >= 0xC2 {
            let space = wide_space(bytes, i);
            if space > 0 {
                return i + space;
            }
        }
        if is_name_start(b) || (b == b'\\' && is_name_start(next)) {
            let mut end = name_end(bytes, i + 1);
            let mut path = b == b'\\';
            while at(bytes, end) == b'\\' && is_name_start(at(bytes, end + 1)) {
                path = true;
                end = name_end(bytes, end + 1);
            }
            let word = slice(source, i, end);
            let code = if path {
                PATH
            } else if word.len() > 12 {
                0
            } else {
                word_code(word.to_ascii_lowercase().as_str())
            };
            self.push(Kind::Word, code, i, end);
            return end;
        }
        if b.is_ascii_digit() || (b == b'.' && next.is_ascii_digit()) {
            let end = number_end(bytes, i).max(i + 1);
            self.push(Kind::Number, 0, i, end);
            return end;
        }
        if let Some(open) = self.strings.last_mut() {
            if b == b'{' {
                open.depth += 1;
            } else if b == b'}' {
                if open.depth == 0 {
                    self.push(Kind::Punct, b')', i, i + 1);
                    return self.text(bytes, i + 1, i + 1);
                }
                open.depth -= 1;
            }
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

pub fn tokenize(source: &str) -> Lexed {
    let bytes = source.as_bytes();
    let mut lexer = Lexer {
        out: Lexed::default(),
        strings: Vec::new(),
    };
    let bom = if starts_at(bytes, 0, &[0xEF, 0xBB, 0xBF]) {
        3
    } else {
        0
    };
    let mut i = lexer.inline(bytes, source, bom);
    while i < bytes.len() {
        if is_space(bytes[i]) {
            i += 1;
        } else {
            i = lexer.step(bytes, source, i).max(i + 1);
        }
    }
    lexer.out
}
