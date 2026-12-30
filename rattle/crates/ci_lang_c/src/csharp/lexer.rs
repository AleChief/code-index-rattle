//! Лексер C#: слова, знаки, все виды строк (со вставками `{…}`), комментарии,
//! директивы.

use crate::c::lexer::{block_comment_end, gap_end};
use crate::text::{
    at, is_name_byte, is_name_start, is_space, line_end, name_end, next_char, slice, starts_at,
    wide_space,
};
use crate::tokens::{
    AND_AND, ARROW, COALESCE, Comment, ELLIPSIS, FAT_ARROW, Kind, OPERATOR, SAFE_DOT, SCOPE, Token,
};

pub const MODIFIER: u8 = 1;
/// Встроенный тип: `int`, `string`, `void`…
pub const PRIMITIVE: u8 = 2;
/// `class`, `struct`, `interface`.
pub const CLASS: u8 = 3;
pub const ENUM: u8 = 4;
pub const NAMESPACE: u8 = 5;
pub const USING: u8 = 6;
pub const DELEGATE: u8 = 7;
pub const EVENT: u8 = 8;
pub const CONST: u8 = 9;
pub const OPERATOR_WORD: u8 = 10;
/// `implicit`, `explicit`.
pub const CONVERSION: u8 = 11;
pub const NEW: u8 = 12;
pub const REF: u8 = 13;
/// За скобками идёт оператор: `if`, `while`, `for`, `foreach`, `lock`, `fixed`, `catch`, `switch`.
pub const CONTROL: u8 = 14;
/// `else`, `do`, `try`, `finally`.
pub const LEAD: u8 = 15;
/// `return`, `throw`, `goto`, `break`, `continue`.
pub const STATEMENT: u8 = 16;
pub const CASE: u8 = 17;
/// `typeof`, `sizeof`, `default`, `checked`, `unchecked`, `stackalloc`.
pub const SPECIAL: u8 = 18;
/// `this`, `base`, `true`, `false`, `null`.
pub const LITERAL: u8 = 19;
/// `is`, `as`, `in`, `out`, `params`.
pub const INFIX: u8 = 20;
pub const STATIC: u8 = 21;
pub const FIXED: u8 = 22;
/// Слова, которые бывают и именами.
pub const CONTEXTUAL: u8 = 100;
pub const ASYNC: u8 = 101;
pub const PARTIAL: u8 = 102;
pub const RECORD: u8 = 103;
pub const AWAIT: u8 = 104;
pub const WHERE: u8 = 105;
/// Слова запросов LINQ и шаблонов: `select`, `orderby`, `and`…
pub const QUERY: u8 = 106;
pub const GLOBAL: u8 = 107;
/// `required`, `file`, `scoped`.
pub const SOFT_MODIFIER: u8 = 108;
/// Имя с `@`: вызовом оригинал его не считает.
pub const VERBATIM: u8 = 109;
pub const VAR: u8 = 110;
pub const EXTERN: u8 = 23;

#[derive(Debug, Clone, Default)]
pub struct Lexed {
    pub tokens: Vec<Token>,
    pub comments: Vec<Comment>,
    /// Директивы: начало, номер токена после неё, вид (1 — `#if`, 2 — `#else`,
    /// 3 — `#endif`, 0 — остальные).
    pub directives: Vec<(usize, usize, u8)>,
    pub branches: Vec<(usize, u8)>,
}

fn word_code(word: &str) -> u8 {
    match word {
        "public" | "private" | "protected" | "internal" | "readonly" | "sealed" | "abstract"
        | "virtual" | "override" | "unsafe" | "volatile" => MODIFIER,
        "static" => STATIC,
        "extern" => EXTERN,
        "bool" | "byte" | "sbyte" | "short" | "ushort" | "int" | "uint" | "long" | "ulong"
        | "nint" | "nuint" | "float" | "double" | "decimal" | "char" | "string" | "object"
        | "void" => PRIMITIVE,
        "class" | "struct" | "interface" => CLASS,
        "enum" => ENUM,
        "namespace" => NAMESPACE,
        "using" => USING,
        "delegate" => DELEGATE,
        "event" => EVENT,
        "const" => CONST,
        "operator" => OPERATOR_WORD,
        "implicit" | "explicit" => CONVERSION,
        "new" => NEW,
        "ref" => REF,
        "fixed" => FIXED,
        "if" | "while" | "for" | "foreach" | "lock" | "catch" | "switch" => CONTROL,
        "else" | "do" | "try" | "finally" => LEAD,
        "return" | "throw" | "goto" | "break" | "continue" => STATEMENT,
        "case" => CASE,
        "typeof" | "sizeof" | "default" | "checked" | "unchecked" | "stackalloc" => SPECIAL,
        "this" | "base" | "true" | "false" | "null" => LITERAL,
        "is" | "as" | "in" | "out" | "params" => INFIX,
        "async" => ASYNC,
        "partial" => PARTIAL,
        "record" => RECORD,
        "await" => AWAIT,
        "where" => WHERE,
        "global" => GLOBAL,
        "var" => VAR,
        "required" | "file" | "scoped" => SOFT_MODIFIER,
        "when" | "and" | "or" | "not" | "select" | "orderby" | "group" | "by" | "into" | "join"
        | "on" | "equals" | "let" | "from" | "ascending" | "descending" | "yield" | "with" => QUERY,
        _ => 0,
    }
}

/// Незакрытая интерполированная строка.
#[derive(Debug, Clone, Copy)]
struct Interpolated {
    verbatim: bool,
    /// Число кавычек (1 либо 3 и больше у «сырых»).
    quotes: usize,
    /// Число `$`: столько же `{` открывают вставку в «сырой» строке.
    dollars: usize,
    /// Глубина фигурных и круглых скобок внутри вставки.
    depth: usize,
}

struct Lexer {
    out: Lexed,
    strings: Vec<Interpolated>,
}

fn count(bytes: &[u8], from: usize, byte: u8) -> usize {
    let mut i = from;
    while at(bytes, i) == byte && i < bytes.len() {
        i += 1;
    }
    i - from
}

fn number_end(bytes: &[u8], offset: usize) -> usize {
    let hex = at(bytes, offset) == b'0' && (at(bytes, offset + 1) | 0x20) == b'x';
    let mut i = offset;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_alphanumeric() || b == b'_' {
            i += 1;
        } else if b == b'.' && at(bytes, i + 1).is_ascii_digit() {
            i += 1;
        } else if (b == b'+' || b == b'-') && i > offset && !hex && bytes[i - 1] | 0x20 == b'e' {
            i += 1;
        } else {
            break;
        }
    }
    i
}

fn punct(bytes: &[u8], offset: usize) -> (u8, usize) {
    let a = at(bytes, offset);
    let b = at(bytes, offset + 1);
    let c = at(bytes, offset + 2);
    match (a, b) {
        (b':', b':') => (SCOPE, 2),
        (b'-', b'>') => (ARROW, 2),
        (b'=', b'>') => (FAT_ARROW, 2),
        (b'&', b'&') => (AND_AND, 2),
        (b'?', b'?') => (COALESCE, if c == b'=' { 3 } else { 2 }),
        (b'?', b'.') if !c.is_ascii_digit() => (SAFE_DOT, 2),
        (b'.', b'.') => (ELLIPSIS, 2),
        (b'|', b'|') | (b'+', b'+') | (b'-', b'-') | (b'<', b'<') => (OPERATOR, 2),
        (b'=', b'=')
        | (b'!', b'=')
        | (b'>', b'=')
        | (b'<', b'=')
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

/// Знаков `$` и `@` перед кавычкой: длиннее приставок не бывает.
const MAX_PREFIX: usize = 32;

impl Lexer {
    fn push(&mut self, kind: Kind, code: u8, start: usize, end: usize) {
        self.out.tokens.push(Token {
            kind,
            code,
            start,
            end,
        });
    }

    /// Строка с позиции `i` (там `$`, `@` или `"`). 0 — это не строка.
    fn string(&mut self, bytes: &[u8], i: usize) -> usize {
        let mut k = i;
        let mut dollars = 0;
        let mut verbatim = false;
        while k < i + MAX_PREFIX && (at(bytes, k) == b'$' || at(bytes, k) == b'@') {
            if bytes[k] == b'$' {
                dollars += 1;
            } else {
                verbatim = true;
            }
            k += 1;
        }
        if at(bytes, k) != b'"' {
            return 0;
        }
        let quotes = count(bytes, k, b'"');
        if quotes >= 3 && !verbatim {
            if dollars > 0 {
                self.strings.push(Interpolated {
                    verbatim: true,
                    quotes,
                    dollars,
                    depth: 0,
                });
                return self.text(bytes, i, k + quotes);
            }
            let mut end = k + quotes;
            while end < bytes.len() {
                if bytes[end] == b'"' {
                    let run = count(bytes, end, b'"');
                    end += run;
                    if run >= quotes {
                        break;
                    }
                } else {
                    end += 1;
                }
            }
            self.push(Kind::Str, b'"', i, end);
            return end;
        }
        if dollars > 0 {
            self.strings.push(Interpolated {
                verbatim,
                quotes: 1,
                dollars: 1,
                depth: 0,
            });
            return self.text(bytes, i, k + 1);
        }
        let end = if verbatim {
            verbatim_end(bytes, k)
        } else {
            quoted_end(bytes, k)
        };
        self.push(Kind::Str, b'"', i, end);
        end
    }

    /// Текст интерполированной строки с позиции `from` до вставки либо до конца
    /// строки. Вставка открывается токеном `(`.
    fn text(&mut self, bytes: &[u8], start: usize, from: usize) -> usize {
        let top = match self.strings.last() {
            Some(value) => *value,
            None => return from,
        };
        let mut i = from;
        while i < bytes.len() {
            let b = bytes[i];
            if b == b'"' {
                if top.quotes == 1 {
                    if top.verbatim && at(bytes, i + 1) == b'"' {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                let run = count(bytes, i, b'"');
                i += run;
                if run >= top.quotes {
                    break;
                }
                continue;
            }
            if b == b'\\' && !top.verbatim {
                i += 2;
                continue;
            }
            if b == b'\n' && !top.verbatim {
                break;
            }
            if b == b'{' {
                if top.quotes == 1 && at(bytes, i + 1) == b'{' {
                    i += 2;
                    continue;
                }
                let run = count(bytes, i, b'{');
                if run < top.dollars {
                    i += run;
                    continue;
                }
                i += run;
                self.push(Kind::Str, b'"', start, i);
                self.push(Kind::Punct, b'(', i - 1, i);
                return i;
            }
            i += 1;
        }
        let end = i.min(bytes.len());
        self.push(Kind::Str, b'"', start, end);
        let _ = self.strings.pop();
        end
    }

    /// Знак внутри вставки: `}` её закрывает, `:` начинает формат.
    /// Возвращает новую позицию либо 0, если это обычный знак.
    fn hole(&mut self, bytes: &[u8], i: usize) -> usize {
        let last = self.strings.len();
        if last == 0 {
            return 0;
        }
        let depth = self.strings[last - 1].depth;
        match bytes[i] {
            b'(' | b'[' | b'{' => {
                self.strings[last - 1].depth = depth + 1;
                0
            }
            b')' | b']' => {
                self.strings[last - 1].depth = depth.saturating_sub(1);
                0
            }
            b'}' if depth > 0 => {
                self.strings[last - 1].depth = depth - 1;
                0
            }
            b':' if depth == 0 && at(bytes, i + 1) != b':' && (i == 0 || bytes[i - 1] != b':') => {
                let mut end = i;
                while end < bytes.len()
                    && bytes[end] != b'}'
                    && bytes[end] != b'"'
                    && bytes[end] != b'\n'
                {
                    end += 1;
                }
                if at(bytes, end) != b'}' {
                    let _ = self.strings.pop();
                }
                end
            }
            b'}' => {
                let run = count(bytes, i, b'}').min(self.strings[last - 1].dollars);
                self.push(Kind::Punct, b')', i, i + 1);
                self.text(bytes, i + run, i + run)
            }
            _ => 0,
        }
    }

    fn step(&mut self, bytes: &[u8], source: &str, i: usize) -> usize {
        let b = bytes[i];
        let next = at(bytes, i + 1);
        if b == b'/' && (next == b'/' || next == b'*') {
            let mut end = if next == b'/' {
                line_end(bytes, i)
            } else {
                block_comment_end(bytes, i)
            };
            if next == b'/' && end > i && bytes[end - 1] == b'\r' {
                end -= 1;
            }
            let before = self.out.tokens.len();
            self.out.comments.push(Comment {
                start: i,
                end,
                before,
            });
            return end;
        }
        if b == b'"' || b == b'$' || b == b'@' {
            let end = self.string(bytes, i);
            if end > i {
                return end;
            }
        }
        if b >= 0xC2 {
            let space = wide_space(bytes, i);
            if space > 0 {
                return i + space;
            }
        }
        if is_name_start(b) || (b == b'@' && is_name_start(next)) {
            let end = name_end(bytes, i + 1);
            let word = slice(source, i, end);
            let code = if b == b'@' {
                VERBATIM
            } else if word.len() > 10 {
                0
            } else {
                word_code(word)
            };
            self.push(Kind::Word, code, i, end);
            return end;
        }
        if b.is_ascii_digit() || (b == b'.' && next.is_ascii_digit()) {
            let end = number_end(bytes, i);
            self.push(Kind::Number, 0, i, end.max(i + 1));
            return end.max(i + 1);
        }
        if b == b'\'' {
            let end = quoted_end(bytes, i);
            self.push(Kind::Str, b, i, end);
            return end;
        }
        let end = self.hole(bytes, i);
        if end > 0 {
            return end;
        }
        if b.is_ascii_punctuation() {
            let (code, len) = punct(bytes, i);
            if code == b'?' {
                // `a? // c` и `.b` на следующей строке — тот же `?.`.
                let dot = gap_end(bytes, i + 1);
                if at(bytes, dot) == b'.' && !at(bytes, dot + 1).is_ascii_digit() {
                    self.push(Kind::Punct, SAFE_DOT, i, dot + 1);
                    return dot + 1;
                }
            }
            self.push(Kind::Punct, code, i, i + len);
            return i + len;
        }
        let end = next_char(bytes, i);
        self.push(Kind::Other, 0, i, end);
        end
    }

    fn directive(&mut self, bytes: &[u8], source: &str, i: usize) -> usize {
        let end = line_end(bytes, i);
        let mut word = i + 1;
        while at(bytes, word) == b' ' || at(bytes, word) == b'\t' {
            word += 1;
        }
        let mut stop = word;
        while stop < end && is_name_byte(bytes[stop]) {
            stop += 1;
        }
        let before = self.out.tokens.len();
        let kind = match slice(source, word, stop) {
            "if" => 1,
            "elif" | "else" => 2,
            "endif" => 3,
            _ => 0,
        };
        self.out.directives.push((i, before, kind));
        if kind > 0 {
            self.out.branches.push((before, kind));
        }
        // `/* … */` в строке директивы может кончиться и ниже неё. Комментарий в
        // строке условия — сосед следующего объявления, как и обычный.
        let mut k = stop;
        let mut end = end;
        while k < end {
            let line = bytes[k] == b'/' && at(bytes, k + 1) == b'/';
            if line || (bytes[k] == b'/' && at(bytes, k + 1) == b'*') {
                let start = k;
                k = if line {
                    end
                } else {
                    block_comment_end(bytes, k)
                };
                if k >= bytes.len() {
                    return end;
                }
                if kind > 0 {
                    let cr = line && bytes[k - 1] == b'\r';
                    self.out.comments.push(Comment {
                        start,
                        end: if cr { k - 1 } else { k },
                        before,
                    });
                }
                if k > end {
                    end = line_end(bytes, k);
                }
            } else {
                k += 1;
            }
        }
        end
    }
}

/// `@"…"`: кавычка удваивается, `\` — обычный символ.
fn verbatim_end(bytes: &[u8], quote: usize) -> usize {
    let mut i = quote + 1;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            if at(bytes, i + 1) != b'"' {
                return i + 1;
            }
            i += 1;
        }
        i += 1;
    }
    bytes.len()
}

fn quoted_end(bytes: &[u8], quote: usize) -> usize {
    crate::c::lexer::quoted_end(bytes, quote).min(bytes.len())
}

pub fn tokenize(source: &str) -> Lexed {
    let bytes = source.as_bytes();
    let mut lexer = Lexer {
        out: Lexed::default(),
        strings: Vec::new(),
    };
    let mut i = if starts_at(bytes, 0, &[0xEF, 0xBB, 0xBF]) {
        3
    } else {
        0
    };
    let mut line_start = true;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' {
            line_start = true;
            i += 1;
        } else if is_space(b) {
            i += 1;
        } else if b == b'#' && line_start && lexer.strings.is_empty() {
            i = lexer.directive(bytes, source, i);
        } else {
            i = lexer.step(bytes, source, i).max(i + 1);
            line_start = false;
        }
    }
    lexer.out
}
