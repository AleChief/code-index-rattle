//! Лексемы и сопоставление скобок — общее для всех языков группы.

/// Вид лексемы.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Имя или ключевое слово.
    Ident,
    Number,
    /// Строка или символ целиком, без подстановок.
    Text,
    Comment,
    /// Конец логической строки (Python) или автоматическая `;` (Go).
    Newline,
    /// Открывающая скобка; `op` — её символ. `"` — начало f-строки.
    Open,
    /// Закрывающая скобка; `op` — её символ. `"` — конец f-строки.
    Close,
    /// Знак; `op` — его символ или одна из констант ниже.
    Punct,
    /// Конец файла: так отвечает `Tokens::at` за последней лексемой.
    End,
}

/// Знак без значения для разбора: `+`, `==`, `&&`...
pub const OTHER: u8 = 1;
/// `:=`
pub const DEFINE: u8 = 2;
/// `->`
pub const ARROW: u8 = 3;
/// `<-` (Go)
pub const RECEIVE: u8 = 4;
/// `...`
pub const ELLIPSIS: u8 = 5;
/// `::` (Java)
pub const REFERENCE: u8 = 6;
/// Составное присваивание: `+=`, `//=`...
pub const AUGMENTED: u8 = 7;

/// Пары у закрывающей скобки нет.
pub const NONE: usize = usize::MAX;

#[derive(Clone, Copy, Debug)]
pub struct Token {
    pub kind: Kind,
    pub op: u8,
    pub start: usize,
    pub end: usize,
    /// Отступ строки; осмыслен у первой лексемы строки (Python).
    pub indent: usize,
}

impl Token {
    pub fn is_open(&self, op: u8) -> bool {
        self.kind == Kind::Open && self.op == op
    }

    pub fn is_close(&self, op: u8) -> bool {
        self.kind == Kind::Close && self.op == op
    }

    pub fn is_punct(&self, op: u8) -> bool {
        self.kind == Kind::Punct && self.op == op
    }
}

/// Комментарий, который не входит в список лексем.
#[derive(Clone, Copy)]
struct Note {
    start: usize,
    end: usize,
    /// Номер лексемы сразу за ним.
    next: usize,
}

/// Лексемы файла с готовыми парами скобок.
///
/// Комментарии Go, Java и те, что в Python стоят внутри скобок, лежат отдельно
/// (`notes`): они бывают между любыми лексемами, а смысл имеют только перед
/// объявлением. Прочие комментарии Python стоят среди лексем — от них зависит,
/// где кончается тело.
pub struct Tokens {
    list: Vec<Token>,
    notes: Vec<Note>,
    /// Для открывающей скобки — номер лексемы, на которой она кончается; для
    /// закрывающей — номер открывающей или `NONE`.
    partner: Vec<usize>,
    size: usize,
}

impl Tokens {
    pub fn len(&self) -> usize {
        self.list.len()
    }

    /// Лексема по номеру; за концом списка — `End`.
    pub fn at(&self, index: usize) -> Token {
        match self.list.get(index) {
            Some(token) => *token,
            None => Token {
                kind: Kind::End,
                op: 0,
                start: self.size,
                end: self.size,
                indent: 0,
            },
        }
    }

    pub fn partner(&self, index: usize) -> usize {
        match self.partner.get(index) {
            Some(value) => *value,
            None => NONE,
        }
    }

    /// Лексема сразу за скобочной группой, которую открывает `open`.
    pub fn after(&self, open: usize) -> usize {
        let close = self.partner(open);
        if close == NONE || close <= open {
            return open + 1;
        }
        // Незакрытую скобку могла оборвать чужая закрывающая: она не наша.
        if self.closes(open, close) {
            close + 1
        } else {
            close
        }
    }

    /// Конец текста скобочной группы, байт.
    pub fn group_end(&self, open: usize) -> usize {
        let close = self.partner(open);
        if close == NONE || close <= open {
            return self.at(open).end;
        }
        if self.closes(open, close) {
            return self.at(close).end;
        }
        // Группа оборвана: текст кончается на предыдущей лексеме.
        self.at(close - 1).end
    }

    fn closes(&self, open: usize, close: usize) -> bool {
        let token = self.at(close);
        token.kind == Kind::Close && token.op == closer(self.at(open).op)
    }

    /// Стоит ли прямо перед лексемой комментарий.
    pub fn has_note_before(&self, index: usize) -> bool {
        self.notes
            .binary_search_by(|note: &Note| note.next.cmp(&index))
            .is_ok()
    }

    /// Границы комментариев, которые стоят прямо перед лексемами с номерами от
    /// `first` до `last` включительно.
    pub fn notes_before(&self, first: usize, last: usize) -> Vec<(usize, usize)> {
        let mut found = Vec::new();
        let mut at = self.notes.len();
        // Номера `next` идут по возрастанию, а нужный кусок бывает в середине:
        // двоичный поиск его конца, дальше — назад по одному.
        let (mut low, mut high) = (0, self.notes.len());
        while low < high {
            let middle = low + (high - low) / 2;
            if self.notes[middle].next <= last {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        if low < at {
            at = low;
        }
        while at > 0 && self.notes[at - 1].next >= first {
            at -= 1;
            found.push((self.notes[at].start, self.notes[at].end));
        }
        found.reverse();
        found
    }

    /// Первая лексема не левее `index`, которая не комментарий (Python).
    pub fn skip_comments(&self, index: usize) -> usize {
        let mut at = index;
        while self.at(at).kind == Kind::Comment {
            at += 1;
        }
        at
    }
}

pub fn closer(op: u8) -> u8 {
    match op {
        b'(' => b')',
        b'[' => b']',
        b'{' => b'}',
        other => other,
    }
}

fn opener(op: u8) -> u8 {
    match op {
        b')' => b'(',
        b']' => b'[',
        b'}' => b'{',
        other => other,
    }
}

/// Накапливает лексемы и на ходу сопоставляет скобки.
pub struct Builder {
    list: Vec<Token>,
    notes: Vec<Note>,
    partner: Vec<usize>,
    /// Номера ещё не закрытых скобок.
    open: Vec<usize>,
    /// Сколько среди них фигурных.
    braces: usize,
}

impl Builder {
    pub fn new() -> Builder {
        Builder {
            list: Vec::new(),
            notes: Vec::new(),
            partner: Vec::new(),
            open: Vec::new(),
            braces: 0,
        }
    }

    /// Комментарий мимо списка лексем.
    pub fn note(&mut self, start: usize, end: usize) {
        self.notes.push(Note {
            start,
            end,
            next: self.list.len(),
        });
    }

    /// Число незакрытых скобок.
    pub fn depth(&self) -> usize {
        self.open.len()
    }

    pub fn push(&mut self, kind: Kind, op: u8, start: usize, end: usize, indent: usize) {
        let index = self.list.len();
        self.list.push(Token {
            kind,
            op,
            start,
            end,
            indent,
        });
        self.partner.push(NONE);
        if kind == Kind::Open {
            self.open.push(index);
            if op == b'{' {
                self.braces += 1;
            }
        } else if kind == Kind::Close {
            self.close(index, opener(op));
        }
    }

    /// Находит пару закрывающей скобке. Скобка без пары остаётся лишней, а
    /// незакрытые `(` и `[` внутри `{ }` обрываются на закрывающей `}`.
    fn close(&mut self, index: usize, wanted: u8) {
        while let Some(top) = self.open.last().copied() {
            let op = self.list[top].op;
            if op != wanted {
                if op == b'{' || op == b'"' {
                    return;
                }
                if wanted == b'{' && self.braces == 0 {
                    return;
                }
            }
            self.open.pop();
            if op == b'{' {
                self.braces -= 1;
            }
            self.partner[top] = index;
            if op == wanted {
                self.partner[index] = top;
                return;
            }
        }
    }

    /// Обрывает все незакрытые скобки на следующей лексеме: в файле точно
    /// началось новое объявление, значит, скобку выше забыли закрыть.
    pub fn reset(&mut self) {
        let index = self.list.len();
        for &open in &self.open {
            self.partner[open] = index;
        }
        self.open.clear();
        self.braces = 0;
    }

    pub fn finish(mut self, size: usize) -> Tokens {
        self.reset();
        Tokens {
            list: self.list,
            notes: self.notes,
            partner: self.partner,
            size,
        }
    }
}

/// Текст между байтами; пусто, если границы неверны.
pub fn slice(source: &str, start: usize, end: usize) -> &str {
    if start > end {
        return "";
    }
    source.get(start..end).unwrap_or("")
}

/// Сколько байт имени повторяют другие записи. Имя функции хранит каждый её вызов,
/// имя класса — каждый метод, модуль — каждое импортированное имя: имя в полфайла
/// заняло бы гигабайты.
pub const MAX_OWNER: usize = 500;
pub const MAX_MODULE: usize = 200;

/// Начало текста не длиннее `limit` байт.
pub fn cut(text: &str, limit: usize) -> &str {
    if text.len() <= limit {
        return text;
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    slice(text, 0, end)
}

pub fn text<'a>(source: &'a str, token: Token) -> &'a str {
    slice(source, token.start, token.end)
}

/// Лексема — именно это слово.
pub fn is_word(source: &str, token: Token, word: &str) -> bool {
    token.kind == Kind::Ident && text(source, token) == word
}

/// Первые 200 символов значения переменной, как в оригинале.
pub fn value_text(text: &str) -> String {
    if text.len() <= 200 {
        return String::from(text);
    }
    let mut out = String::new();
    let mut count = 0;
    for c in text.chars() {
        if count == 200 {
            break;
        }
        out.push(c);
        count += 1;
    }
    out
}

/// Байт с позиции `at`; за концом — 0.
pub fn byte(bytes: &[u8], at: usize) -> u8 {
    match bytes.get(at) {
        Some(value) => *value,
        None => 0,
    }
}

/// Длина символа UTF-8 по первому байту.
pub fn char_len(first: u8) -> usize {
    if first < 0x80 {
        1
    } else if first >= 0xf0 {
        4
    } else if first >= 0xe0 {
        3
    } else {
        2
    }
}

/// Символ вне ASCII, который грамматики оригинала пропускают как пробел: U+00A0,
/// U+0085, U+1680, U+180E, U+2000–U+200B, U+2028, U+2029, U+202F, U+205F, U+2060,
/// U+3000, BOM посреди файла.
pub fn wide_space(bytes: &[u8], at: usize) -> bool {
    let (a, b, c) = (byte(bytes, at), byte(bytes, at + 1), byte(bytes, at + 2));
    match a {
        0xc2 => b == 0xa0 || b == 0x85,
        0xe1 => (b == 0x9a && c == 0x80) || (b == 0xa0 && c == 0x8e),
        0xe2 if b == 0x80 => (0x80..=0x8b).contains(&c) || matches!(c, 0xa8 | 0xa9 | 0xaf),
        0xe2 => b == 0x81 && (c == 0x9f || c == 0xa0),
        0xe3 => b == 0x80 && c == 0x80,
        0xef => b == 0xbb && c == 0xbf,
        _ => false,
    }
}

fn is_ident_byte(value: u8) -> bool {
    value.is_ascii_alphanumeric() || value == b'_' || value >= 0x80
}

/// Может ли байт начинать имя. `dollar` — разрешён ли `$`.
pub fn starts_ident(value: u8, dollar: bool) -> bool {
    value.is_ascii_alphabetic() || value == b'_' || value >= 0x80 || (dollar && value == b'$')
}

/// Конец имени, которое начинается в `at`.
pub fn ident_end(bytes: &[u8], at: usize, dollar: bool) -> usize {
    let mut end = at;
    while end < bytes.len() {
        let value = bytes[end];
        if value >= 0x80 {
            if wide_space(bytes, end) {
                break;
            }
            end += char_len(value);
        } else if is_ident_byte(value) || (dollar && value == b'$') {
            end += 1;
        } else {
            break;
        }
    }
    if end > bytes.len() { bytes.len() } else { end }
}

/// Конец числа, которое начинается в `at`. Знак входит в число только после
/// показателя степени: `1e-5`, `0x1p+3`.
pub fn number_end(bytes: &[u8], at: usize) -> usize {
    let second = byte(bytes, at + 1);
    let hex = bytes[at] == b'0' && (second == b'x' || second == b'X');
    let mut end = at;
    let mut dot = false;
    while end < bytes.len() {
        let value = bytes[end];
        if value == b'.' {
            if dot || hex && byte(bytes, end + 1) == b'.' {
                break;
            }
            dot = true;
        } else if value == b'+' || value == b'-' {
            let before = bytes[end - 1] | 0x20;
            let exponent = if hex { before == b'p' } else { before == b'e' };
            if end == at || !exponent {
                break;
            }
        } else if !value.is_ascii_alphanumeric() && value != b'_' {
            break;
        }
        end += 1;
    }
    end
}
