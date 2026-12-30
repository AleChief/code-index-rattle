//! Лексер SQLite (`tokenize.c`). Слово различается по тексту: решение, ключевое
//! оно или имя, принимает разбор.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Слово без кавычек: имя или ключевое слово.
    Word,
    /// Имя в `"…"`, `` `…` `` или `[…]`.
    Quoted,
    /// `'…'`.
    Str,
    /// `x'…'`.
    Blob,
    Int,
    Float,
    /// Число с разделителями `_`.
    Separated,
    /// `?`, `?1`, `:a`, `@a`, `$a`.
    Param,
    /// Знак: `(`, `<=`, `->>`…
    Punct,
    Illegal,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token {
    pub kind: Kind,
    pub start: usize,
    pub end: usize,
}

fn at(bytes: &[u8], i: usize) -> u8 {
    match bytes.get(i) {
        Some(b) => *b,
        None => 0,
    }
}

/// Символ, из которого состоят имена.
pub fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80
}

/// Цифры с разделителями; второе значение — встретился ли разделитель.
fn skip_digits(bytes: &[u8], mut i: usize) -> (usize, bool) {
    let mut separated = false;
    loop {
        let b = at(bytes, i);
        if b == b'_' {
            separated = true;
        } else if !b.is_ascii_digit() {
            return (i, separated);
        }
        i += 1;
    }
}

fn number(bytes: &[u8], start: usize) -> (Kind, usize) {
    let mut kind = Kind::Int;
    let mut separated = false;
    let mut i = start;
    let second = at(bytes, start + 1);
    if at(bytes, start) == b'0'
        && (second == b'x' || second == b'X')
        && at(bytes, start + 2).is_ascii_hexdigit()
    {
        i = start + 3;
        loop {
            let b = at(bytes, i);
            if b == b'_' {
                separated = true;
            } else if !b.is_ascii_hexdigit() {
                break;
            }
            i += 1;
        }
    } else {
        let (next, found) = skip_digits(bytes, i);
        i = next;
        separated = separated || found;
        if at(bytes, i) == b'.' {
            kind = Kind::Float;
            let (next, found) = skip_digits(bytes, i + 1);
            i = next;
            separated = separated || found;
        }
        let e = at(bytes, i);
        if e == b'e' || e == b'E' {
            let sign = at(bytes, i + 1);
            let digits = if sign == b'+' || sign == b'-' {
                i + 2
            } else {
                i + 1
            };
            if at(bytes, digits).is_ascii_digit() {
                kind = Kind::Float;
                let (next, found) = skip_digits(bytes, digits);
                i = next;
                separated = separated || found;
            }
        }
    }
    if separated {
        kind = Kind::Separated;
    }
    while is_word_byte(at(bytes, i)) {
        kind = Kind::Illegal;
        i += 1;
    }
    (kind, i)
}

fn quoted(bytes: &[u8], start: usize) -> (Kind, usize) {
    let quote = bytes[start];
    let mut i = start + 1;
    while i < bytes.len() && bytes[i] != 0 {
        if bytes[i] == quote {
            if at(bytes, i + 1) != quote {
                let kind = if quote == b'\'' {
                    Kind::Str
                } else {
                    Kind::Quoted
                };
                return (kind, i + 1);
            }
            i += 1;
        }
        i += 1;
    }
    (Kind::Illegal, i)
}

fn bracketed(bytes: &[u8], start: usize) -> (Kind, usize) {
    let mut i = start + 1;
    while i < bytes.len() && bytes[i] != 0 {
        i += 1;
        if bytes[i - 1] == b']' {
            return (Kind::Quoted, i);
        }
    }
    (Kind::Illegal, i)
}

fn blob(bytes: &[u8], start: usize) -> (Kind, usize) {
    let mut i = start + 2;
    while at(bytes, i).is_ascii_hexdigit() {
        i += 1;
    }
    let mut kind = Kind::Blob;
    if at(bytes, i) != b'\'' || (i - start) % 2 == 1 {
        kind = Kind::Illegal;
        while i < bytes.len() && bytes[i] != b'\'' {
            i += 1;
        }
    }
    if i < bytes.len() {
        i += 1;
    }
    (kind, i)
}

fn parameter(bytes: &[u8], start: usize) -> (Kind, usize) {
    let mut i = start + 1;
    if bytes[start] == b'?' {
        while at(bytes, i).is_ascii_digit() {
            i += 1;
        }
        return (Kind::Param, i);
    }
    let mut count = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if is_word_byte(b) {
            count += 1;
        } else if b == b'(' && count > 0 {
            while i < bytes.len() && bytes[i] != b')' && !crate::number::is_space(bytes[i]) {
                i += 1;
            }
            if at(bytes, i) == b')' {
                return (Kind::Param, i + 1);
            }
            return (Kind::Illegal, i);
        } else if b == b':' && at(bytes, i + 1) == b':' {
            i += 1;
        } else {
            break;
        }
        i += 1;
    }
    (
        if count == 0 {
            Kind::Illegal
        } else {
            Kind::Param
        },
        i,
    )
}

/// Длина знака; 0 — такого знака нет.
fn punct_len(bytes: &[u8], i: usize) -> usize {
    let next = at(bytes, i + 1);
    match bytes[i] {
        b'(' | b')' | b';' | b'+' | b'*' | b'/' | b'%' | b',' | b'&' | b'~' | b'.' => 1,
        b'-' if next == b'>' => {
            if at(bytes, i + 2) == b'>' {
                3
            } else {
                2
            }
        }
        b'-' => 1,
        b'=' => 1 + (next == b'=') as usize,
        b'<' => 1 + (next == b'=' || next == b'>' || next == b'<') as usize,
        b'>' => 1 + (next == b'=' || next == b'>') as usize,
        b'!' if next == b'=' => 2,
        b'|' => 1 + (next == b'|') as usize,
        _ => 0,
    }
}

/// Пропустить пробелы и комментарии.
fn skip_blank(bytes: &[u8], mut i: usize) -> usize {
    loop {
        let b = at(bytes, i);
        if crate::number::is_space(b) {
            i += 1;
        } else if b == b'-' && at(bytes, i + 1) == b'-' {
            while i < bytes.len() && bytes[i] != b'\n' && bytes[i] != 0 {
                i += 1;
            }
        } else if b == b'/' && at(bytes, i + 1) == b'*' && at(bytes, i + 2) != 0 {
            i += 3;
            while i < bytes.len() && !(bytes[i - 1] == b'*' && bytes[i] == b'/') {
                i += 1;
            }
            i = (i + 1).min(bytes.len());
        } else if b == 0xef && at(bytes, i + 1) == 0xbb && at(bytes, i + 2) == 0xbf {
            i += 3;
        } else {
            return i;
        }
    }
}

/// Разбить текст на лексемы. Последняя — `End`; NUL заканчивает запрос.
pub fn tokenize(sql: &str) -> Vec<Token> {
    let bytes = sql.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    loop {
        i = skip_blank(bytes, i);
        let b = at(bytes, i);
        if b == 0 {
            out.push(Token {
                kind: Kind::End,
                start: i,
                end: i,
            });
            return out;
        }
        let second = at(bytes, i + 1);
        let (kind, end) = if b.is_ascii_digit() || (b == b'.' && second.is_ascii_digit()) {
            number(bytes, i)
        } else if b == b'\'' || b == b'"' || b == b'`' {
            quoted(bytes, i)
        } else if b == b'[' {
            bracketed(bytes, i)
        } else if (b == b'x' || b == b'X') && second == b'\'' {
            blob(bytes, i)
        } else if matches!(b, b'?' | b':' | b'@' | b'$' | b'#') {
            parameter(bytes, i)
        } else if is_word_byte(b) {
            let mut end = i + 1;
            while is_word_byte(at(bytes, end)) {
                end += 1;
            }
            (Kind::Word, end)
        } else {
            match punct_len(bytes, i) {
                0 => (Kind::Illegal, i + 1),
                len => (Kind::Punct, i + len),
            }
        };
        out.push(Token {
            kind,
            start: i,
            end,
        });
        i = end;
    }
}

/// Снять кавычки: `'it''s'` -> `it's`.
pub fn unquote(text: &str) -> String {
    let first = match text.chars().next() {
        Some(c) => c,
        None => return String::new(),
    };
    let last = match first {
        '\'' | '"' | '`' => first,
        '[' => ']',
        _ => return text.to_string(),
    };
    let mut out = String::new();
    let mut skip = false;
    let mut opened = false;
    for c in text.chars() {
        if !opened {
            opened = true;
        } else if c == last && !skip {
            skip = true;
        } else {
            out.push(c);
            skip = false;
        }
    }
    out
}

/// Слова, которые нельзя использовать как имя без кавычек.
const RESERVED: [&str; 58] = [
    "ADD",
    "ALL",
    "ALTER",
    "AND",
    "AS",
    "AUTOINCREMENT",
    "BETWEEN",
    "CASE",
    "CHECK",
    "COLLATE",
    "COMMIT",
    "CONSTRAINT",
    "CREATE",
    "DEFAULT",
    "DEFERRABLE",
    "DELETE",
    "DISTINCT",
    "DROP",
    "ELSE",
    "ESCAPE",
    "EXCEPT",
    "EXISTS",
    "FOREIGN",
    "FROM",
    "GROUP",
    "HAVING",
    "IN",
    "INDEX",
    "INSERT",
    "INTERSECT",
    "INTO",
    "IS",
    "ISNULL",
    "JOIN",
    "LIMIT",
    "NOT",
    "NOTHING",
    "NOTNULL",
    "NULL",
    "ON",
    "OR",
    "ORDER",
    "PRIMARY",
    "REFERENCES",
    "RETURNING",
    "SELECT",
    "SET",
    "TABLE",
    "THEN",
    "TO",
    "TRANSACTION",
    "UNION",
    "UNIQUE",
    "UPDATE",
    "USING",
    "VALUES",
    "WHEN",
    "WHERE",
];

pub fn is_reserved(word: &str) -> bool {
    RESERVED.iter().any(|k| k.eq_ignore_ascii_case(word))
}

/// Слова соединений: именем столбца могут быть, псевдонимом — нет.
pub fn is_join_word(word: &str) -> bool {
    let words = [
        "CROSS", "FULL", "INNER", "LEFT", "NATURAL", "OUTER", "RIGHT",
    ];
    words.iter().any(|k| k.eq_ignore_ascii_case(word))
}
