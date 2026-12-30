//! Лексер BSL (язык 1С и OneScript).
//!
//! Оригинал сначала подправляет исходник под дефекты грамматики tree-sitter-bsl
//! (буква «ё», неразрывный пробел, `? (`, `# Если`, соседние литералы…). Здесь
//! лексер понимает эти формы сразу, поэтому подправлять нечего.

use crate::text::{at, line_end, next_char, slice};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kw {
    If,
    Then,
    Elsif,
    Else,
    EndIf,
    For,
    Each,
    In,
    To,
    While,
    Do,
    EndDo,
    Goto,
    Return,
    Break,
    Continue,
    Procedure,
    Function,
    EndProcedure,
    EndFunction,
    Var,
    Export,
    Val,
    True,
    False,
    Undefined,
    Null,
    Try,
    Except,
    Raise,
    EndTry,
    Async,
    Await,
    New,
    AddHandler,
    RemoveHandler,
    And,
    Or,
    Not,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pre {
    If,
    Elsif,
    Else,
    EndIf,
    Region,
    EndRegion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Ident,
    Kw(Kw),
    Number,
    Date,
    /// Строковый литерал целиком, вместе с продолжениями `|`.
    Str,
    /// Незакрытый строковый литерал (до конца строки).
    BadStr,
    /// Аннотация, известная грамматике: `&НаСервере`, `&Вместо`.
    Annotation,
    Pre(Pre),
    Punct(u8),
    /// То, чего в языке нет: пропускается.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token {
    pub kind: Kind,
    pub start: usize,
    pub end: usize,
}

/// Комментарий: нужен, чтобы знать, где кончается незакрытая процедура.
#[derive(Debug, Clone, Default)]
pub struct Lexed {
    pub tokens: Vec<Token>,
    /// Конец последнего комментария перед токеном с этим номером (0 — нет).
    pub comment_end: Vec<usize>,
}

/// Слово в нижнем регистре; «ё» приводится к «е», как в нормализации оригинала.
pub fn lower_key(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        out.push(lower_char(c));
    }
    out
}

fn lower_char(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    let code = c as u32;
    if (0x410..=0x42F).contains(&code) {
        return char::from_u32(code + 0x20).unwrap_or(c);
    }
    if code == 0x401 || code == 0x451 {
        return 'е';
    }
    c
}

/// Регистр не важен; «ё» и «е» — одно и то же.
fn keyword(lower: &str) -> Option<Kw> {
    let kw = match lower {
        "если" | "if" => Kw::If,
        "тогда" | "then" => Kw::Then,
        "иначеесли" | "elsif" => Kw::Elsif,
        "иначе" | "else" => Kw::Else,
        "конецесли" | "endif" => Kw::EndIf,
        "для" | "for" => Kw::For,
        "каждого" | "each" => Kw::Each,
        "из" | "in" => Kw::In,
        "по" | "to" => Kw::To,
        "пока" | "while" => Kw::While,
        "цикл" | "do" => Kw::Do,
        "конеццикла" | "enddo" => Kw::EndDo,
        "перейти" | "goto" => Kw::Goto,
        "возврат" | "return" => Kw::Return,
        "прервать" | "break" => Kw::Break,
        "продолжить" | "continue" => Kw::Continue,
        "процедура" | "procedure" => Kw::Procedure,
        "функция" | "function" => Kw::Function,
        "конецпроцедуры" | "endprocedure" => Kw::EndProcedure,
        "конецфункции" | "endfunction" => Kw::EndFunction,
        "перем" | "var" => Kw::Var,
        "экспорт" | "export" => Kw::Export,
        "знач" | "val" => Kw::Val,
        _ => return keyword_rest(lower),
    };
    Some(kw)
}

fn keyword_rest(lower: &str) -> Option<Kw> {
    let kw = match lower {
        "истина" | "true" => Kw::True,
        "ложь" | "false" => Kw::False,
        "неопределено" | "undefined" => Kw::Undefined,
        "null" => Kw::Null,
        "попытка" | "try" => Kw::Try,
        "исключение" | "except" => Kw::Except,
        "вызватьисключение" | "raise" => Kw::Raise,
        "конецпопытки" | "endtry" => Kw::EndTry,
        "асинх" | "async" => Kw::Async,
        "ждать" | "await" => Kw::Await,
        "новый" | "new" => Kw::New,
        "добавитьобработчик" | "addhandler" => Kw::AddHandler,
        "удалитьобработчик" | "removehandler" => Kw::RemoveHandler,
        "и" | "and" => Kw::And,
        "или" | "or" => Kw::Or,
        "не" | "not" => Kw::Not,
        _ => return None,
    };
    Some(kw)
}

/// Аннотации, известные грамматике (без `&`, в нижнем регистре).
const ANNOTATIONS: [&str; 18] = [
    "перед",
    "before",
    "после",
    "after",
    "вместо",
    "around",
    "изменениеиконтроль",
    "changeandvalidate",
    "наклиенте",
    "atclient",
    "насервере",
    "atserver",
    "насерверебезконтекста",
    "atservernocontext",
    "наклиентенасерверебезконтекста",
    "atclientatservernocontext",
    "наклиентенасервере",
    "atclientatserver",
];

const DIRECTIVES: [(&str, Pre); 12] = [
    ("если", Pre::If),
    ("if", Pre::If),
    ("иначеесли", Pre::Elsif),
    ("elsif", Pre::Elsif),
    ("иначе", Pre::Else),
    ("else", Pre::Else),
    ("конецесли", Pre::EndIf),
    ("endif", Pre::EndIf),
    ("область", Pre::Region),
    ("region", Pre::Region),
    ("конецобласти", Pre::EndRegion),
    ("endregion", Pre::EndRegion),
];

/// Буква имени: латиница, `_`, цифра, `А`–`я`, `Ё`, `ё`. Остальное грамматика
/// в имя не пускает.
fn ident_len(bytes: &[u8], offset: usize) -> usize {
    let first = at(bytes, offset);
    if first.is_ascii_alphanumeric() || first == b'_' {
        return 1;
    }
    let second = at(bytes, offset + 1);
    if first == 0xD0 && (0x90..=0xBF).contains(&second) {
        return 2;
    }
    if first == 0xD1 && (0x80..=0x8F).contains(&second) {
        return 2;
    }
    // Ё = D0 81, ё = D1 91
    if (first == 0xD0 && second == 0x81) || (first == 0xD1 && second == 0x91) {
        return 2;
    }
    0
}

fn ident_end(bytes: &[u8], offset: usize) -> usize {
    let mut i = offset;
    loop {
        let len = ident_len(bytes, i);
        if len == 0 {
            return i;
        }
        i += len;
    }
}

/// Пробел: ASCII и неразрывный (оригинал меняет его на два обычных), а также
/// прочие пробелы Юникода из `\s` грамматики.
fn space_len(bytes: &[u8], offset: usize) -> usize {
    let first = at(bytes, offset);
    if first == b' ' || (0x09..=0x0D).contains(&first) {
        return if offset < bytes.len() { 1 } else { 0 };
    }
    if first == 0xC2 && at(bytes, offset + 1) == 0xA0 {
        return 2;
    }
    let second = at(bytes, offset + 1);
    let third = at(bytes, offset + 2);
    if first == 0xE2 && second == 0x80 && ((0x80..=0x8B).contains(&third) || third == 0xAF) {
        return 3;
    }
    if first == 0xEF && second == 0xBB && third == 0xBF {
        return 3;
    }
    if first == 0xE3 && second == 0x80 && third == 0x80 {
        return 3;
    }
    0
}

/// Дата `'20200101'`, `'2020-01-01 10:00:00'`: конец литерала либо 0.
fn date_end(bytes: &[u8], offset: usize) -> usize {
    let mut i = offset + 1;
    let mut digits = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\'' {
            return if digits == 8 || digits == 12 || digits == 14 {
                i + 1
            } else {
                0
            };
        }
        if b == b'\n' || b == b'\r' {
            return 0;
        }
        if b.is_ascii_digit() {
            digits += 1;
        } else if digits < 4 {
            return 0;
        }
        i += 1;
    }
    0
}

/// Литерал с кавычки `offset`: конец и признак того, что он закрыт. Литерал
/// продолжается строкой с `|`; пустые строки и комментарии между продолжениями
/// его не прерывают, строки препроцессора — тоже (оригинал на них сбивается).
/// `skipped` — границы последнего пройденного подряд препроцессора: если кавычки
/// стоят в нём самом, второй раз его не просматриваем.
fn string_end(bytes: &[u8], offset: usize, skipped: &mut (usize, usize)) -> (usize, bool) {
    let mut i = offset + 1;
    let mut last_line = i;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' {
            if at(bytes, i + 1) == b'"' {
                i += 2;
                continue;
            }
            return (i + 1, true);
        }
        if b != b'\n' && b != b'\r' {
            i += 1;
            continue;
        }
        last_line = i;
        i = skip_blank(bytes, i);
        if at(bytes, i) == b'|' {
            i += 1;
            continue;
        }
        if i < bytes.len() && bytes[i] == b'"' {
            return (i + 1, true);
        }
        // Внутри многострочного литерала 1С допускает `#Если … #КонецЕсли`.
        if at(bytes, i) == b'#' {
            if i < skipped.0 || i >= skipped.1 {
                skipped.0 = i;
                skipped.1 = i;
                while at(bytes, skipped.1) == b'#' {
                    skipped.1 = skip_blank(bytes, line_end(bytes, skipped.1));
                }
            }
            i = skipped.1;
        }
        if at(bytes, i) == b'|' {
            i += 1;
            continue;
        }
        return (last_line, false);
    }
    if last_line <= offset {
        last_line = bytes.len();
    }
    (last_line, false)
}

/// Пропустить пробелы, переводы строк и комментарии.
fn skip_blank(bytes: &[u8], offset: usize) -> usize {
    let mut i = offset;
    loop {
        let len = space_len(bytes, i);
        if len > 0 {
            i += len;
            continue;
        }
        if at(bytes, i) == b'/' && at(bytes, i + 1) == b'/' {
            i = crate::text::line_end(bytes, i);
            continue;
        }
        return if i < bytes.len() { i } else { bytes.len() };
    }
}

struct Lexer {
    out: Lexed,
    comment: usize,
}

impl Lexer {
    fn push(&mut self, kind: Kind, start: usize, end: usize) {
        self.out.tokens.push(Token { kind, start, end });
        self.out.comment_end.push(self.comment);
        self.comment = 0;
    }

    fn last(&self) -> Kind {
        match self.out.tokens.last() {
            Some(token) => token.kind,
            None => Kind::Unknown,
        }
    }

    fn word(&mut self, bytes: &[u8], source: &str, start: usize) -> usize {
        let end = ident_end(bytes, start);
        // После точки имя члена может совпадать с ключевым словом.
        if self.last() == Kind::Punct(b'.') {
            self.push(Kind::Ident, start, end);
            return end;
        }
        let mut digits = start;
        while digits < end && bytes[digits].is_ascii_digit() {
            digits += 1;
        }
        if digits == end {
            return self.number(bytes, start, end);
        }
        // Длиннее самого длинного ключевого слова — точно имя.
        let kind = if end - start > 40 {
            Kind::Ident
        } else {
            match keyword(lower_key(slice(source, start, end)).as_str()) {
                Some(kw) => Kind::Kw(kw),
                None => Kind::Ident,
            }
        };
        self.push(kind, start, end);
        end
    }

    fn number(&mut self, bytes: &[u8], start: usize, end: usize) -> usize {
        let mut i = end;
        if at(bytes, i) == b'.' && at(bytes, i + 1).is_ascii_digit() {
            i += 1;
            while at(bytes, i).is_ascii_digit() {
                i += 1;
            }
        }
        self.push(Kind::Number, start, i);
        i
    }

    /// `&Имя`: аннотация 1С — токен; чужая (`&Пластилин` в OneScript) — одно
    /// неизвестное слово, чтобы её скобки не сошли за вызов.
    fn annotation(&mut self, bytes: &[u8], source: &str, start: usize) -> usize {
        let end = ident_end(bytes, start + 1);
        let word = lower_key(slice(source, start + 1, end));
        for name in ANNOTATIONS {
            if word.as_str() == name {
                self.push(Kind::Annotation, start, end);
                return end;
            }
        }
        self.push(Kind::Unknown, start, end);
        end
    }

    /// `#Имя`: директива препроцессора; пробелы после `#` допустимы. Неизвестная
    /// (`#Использовать`, `#!`) пропускается до конца строки.
    fn directive(&mut self, bytes: &[u8], source: &str, start: usize) -> usize {
        let mut word = start + 1;
        while at(bytes, word) == b' ' || at(bytes, word) == b'\t' {
            word += 1;
        }
        let end = ident_end(bytes, word);
        let key = lower_key(slice(source, word, end));
        for (name, directive) in DIRECTIVES {
            if key.as_str() == name {
                self.push(Kind::Pre(directive), start, end);
                return end;
            }
        }
        let mut stop = start + 1;
        if first_on_line(bytes, start) {
            stop = crate::text::line_end(bytes, start).max(stop);
        }
        self.push(Kind::Unknown, start, stop);
        stop
    }
}

fn first_on_line(bytes: &[u8], offset: usize) -> bool {
    let mut i = offset;
    while i > 0 && (bytes[i - 1] == b' ' || bytes[i - 1] == b'\t') {
        i -= 1;
    }
    i == 0 || bytes[i - 1] == b'\n' || bytes[i - 1] == b'\r' || (i == 3 && bytes[0] == 0xEF)
}

pub fn tokenize(source: &str) -> Lexed {
    let bytes = source.as_bytes();
    let mut lexer = Lexer {
        out: Lexed::default(),
        comment: 0,
    };
    let mut skipped = (0, 0);
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let space = space_len(bytes, i);
        if space > 0 {
            i += space;
        } else if b == b'/' && at(bytes, i + 1) == b'/' {
            i = crate::text::line_end(bytes, i);
            lexer.comment = i;
        } else if ident_len(bytes, i) > 0 {
            i = lexer.word(bytes, source, i);
        } else if b == b'"' {
            let (end, closed) = string_end(bytes, i, &mut skipped);
            lexer.push(if closed { Kind::Str } else { Kind::BadStr }, i, end);
            i = end;
        } else if b == b'\'' {
            let end = date_end(bytes, i);
            if end > 0 {
                lexer.push(Kind::Date, i, end);
                i = end;
            } else {
                lexer.push(Kind::Unknown, i, i + 1);
                i += 1;
            }
        } else if b == b'&' {
            i = lexer.annotation(bytes, source, i);
        } else if b == b'#' {
            i = lexer.directive(bytes, source, i);
        } else if b.is_ascii_punctuation() {
            lexer.push(Kind::Punct(b), i, i + 1);
            i += 1;
        } else {
            let end = next_char(bytes, i);
            lexer.push(Kind::Unknown, i, end);
            i = end;
        }
    }
    lexer.out
}
