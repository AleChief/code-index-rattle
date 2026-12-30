//! Лексер Ruby. Смысл `/`, `%`, `<<`, `[`, `?`, `-`, `*`, `&`, `{` зависит от
//! того, кончилось ли перед ним выражение и есть ли пробел, — правила те же, что
//! в сканере tree-sitter-ruby.

use crate::text::{at, line_end, next_char, slice, starts_at};
use crate::tokens::{
    AND_AND, ARROW, COALESCE, Comment, FAT_ARROW, Kind, OPERATOR, SAFE_DOT, SCOPE, Token,
};

/// Имя с прописной буквы.
pub const CONSTANT: u8 = 1;
/// `foo?`, `foo!`.
pub const SUFFIXED: u8 = 2;
/// `self`, `super`, `@x`, `@@x`, `$x`.
pub const VARIABLE: u8 = 3;
/// Имя метода в `def`, `alias`, `undef`.
pub const METHOD_NAME: u8 = 4;
/// `name:` — ключ.
pub const KEY: u8 = 5;
pub const DEF: u8 = 20;
pub const CLASS: u8 = 21;
pub const MODULE: u8 = 22;
/// `begin`.
pub const BEGIN: u8 = 23;
/// `if`, `unless`.
pub const IF: u8 = 24;
/// `while`, `until`.
pub const WHILE: u8 = 25;
pub const FOR: u8 = 26;
pub const CASE: u8 = 27;
pub const DO: u8 = 28;
pub const END: u8 = 29;
/// `then`, `else`, `ensure`.
pub const THEN: u8 = 30;
/// `elsif`, `when`.
pub const WHEN: u8 = 31;
pub const IN: u8 = 32;
/// `and`, `or`.
pub const AND: u8 = 33;
pub const RESCUE: u8 = 34;
/// `return`, `break`, `next`, `redo`, `retry`, `yield`.
pub const RETURN: u8 = 35;
/// `not`, `defined?`, `alias`, `undef`.
pub const NOT: u8 = 36;
/// `nil`, `true`, `false`.
pub const LITERAL: u8 = 37;
/// `BEGIN`, `END` перед блоком.
pub const BLOCK: u8 = 38;
/// Код Punct: конец строки, который кончает оператор. С видом Other — конец
/// строки перед телом heredoc, за которым выражение продолжается.
pub const NEWLINE: u8 = 10;

/// Что стоит перед очередным токеном.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Ожидается выражение.
    Begin,
    /// Выражение кончилось.
    End,
    /// Имя, после которого возможны аргументы без скобок.
    Name,
}

#[derive(Debug, Clone, Default)]
pub struct Lexed {
    pub tokens: Vec<Token>,
    pub comments: Vec<Comment>,
    /// Токен начинает новое выражение, а не продолжает предыдущее.
    pub fresh: Vec<bool>,
    /// За именем идут аргументы без скобок.
    pub commands: Vec<bool>,
}

/// Незакрытая строка со вставками.
#[derive(Debug, Clone, Copy)]
struct Open {
    kind: u8,
    open: u8,
    close: u8,
    /// Глубина `{` внутри вставки.
    depth: usize,
    /// Вложенность скобок-ограничителей.
    nesting: usize,
    heredoc: Heredoc,
}

#[derive(Debug, Clone, Copy, Default)]
struct Heredoc {
    label: (usize, usize),
    indented: bool,
    raw: bool,
}

/// Что уже было в операторе на этом уровне скобок.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Start,
    /// Вызов без скобок: запятые дальше — его.
    Command,
    /// Присваивание.
    Assigned,
    /// Второе и следующие значения `a, b = 1, c`. Вызова с аргументами без скобок
    /// среди них не бывает: `1, c -1` — вычитание.
    Values,
}

#[derive(Debug, Clone, Copy)]
struct Level {
    /// Открытые `? :`.
    conditions: usize,
    stage: Stage,
    /// Аргументы либо индекс, а не операторы.
    arguments: bool,
}

const LEVEL: Level = Level {
    conditions: 0,
    stage: Stage::Start,
    arguments: false,
};

struct Lexer {
    out: Lexed,
    state: State,
    strings: Vec<Open>,
    heredocs: Vec<Heredoc>,
    next_heredoc: usize,
    /// Состояние перед телами heredoc: к нему возвращаемся после них.
    resume: Option<State>,
    /// Перевод строки перед телами heredoc.
    joint: usize,
    /// Уровни скобок.
    levels: Vec<Level>,
    /// Последние просмотренные после конца строки пробелы и комментарии.
    gap: (usize, usize),
    /// Последнее имя — операнд двуместной операции: вызовом с аргументами без
    /// скобок оно быть не может, `a && b [1]` — это `a && b[1]`.
    operand: bool,
}

fn word_code(word: &str) -> u8 {
    match word {
        "def" => DEF,
        "class" => CLASS,
        "module" => MODULE,
        "begin" => BEGIN,
        "if" | "unless" => IF,
        "while" | "until" => WHILE,
        "for" => FOR,
        "case" => CASE,
        "do" => DO,
        "end" => END,
        "then" | "else" | "ensure" => THEN,
        "elsif" | "when" => WHEN,
        "in" => IN,
        "and" | "or" => AND,
        "rescue" => RESCUE,
        "return" | "break" | "next" | "redo" | "retry" | "yield" => RETURN,
        "not" | "defined?" | "alias" | "undef" => NOT,
        "nil" | "true" | "false" => LITERAL,
        "BEGIN" | "END" => BLOCK,
        "self" | "super" => VARIABLE,
        _ => 0,
    }
}

/// Байт имени Ruby: всё, кроме пробелов и знаков препинания ASCII.
fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

fn is_blank(b: u8) -> bool {
    b == b' ' || b == b'\t' || b == b'\r' || b == 0x0B || b == 0x0C
}

fn is_gap(b: u8) -> bool {
    is_blank(b) || b == b'\n' || b == 0
}

fn word_end(bytes: &[u8], from: usize) -> usize {
    let mut i = from;
    while i < bytes.len() && is_word(bytes[i]) {
        i += 1;
    }
    i
}

/// Предел длины списка параметров в `def f(…) = …`, в токенах.
const MAX_HEADER: usize = 200;

/// Конец пробелов, переводов строк, `\` в конце строки и комментариев с `from`.
fn gap_end(bytes: &[u8], from: usize) -> usize {
    let mut i = from;
    while i < bytes.len() {
        let b = bytes[i];
        if is_blank(b) || b == b'\n' {
            i += 1;
        } else if b == b'#' || (b == b'\\' && matches!(at(bytes, i + 1), b'\n' | b'\r')) {
            i = line_end(bytes, i);
            if b == b'\\' {
                i += 1;
            }
        } else if i > 0 && bytes[i - 1] == b'\n' && starts_at(bytes, i, b"=begin") {
            i = block_comment_end(bytes, i);
        } else {
            break;
        }
    }
    i.min(bytes.len())
}

/// Длина знака-операции, который бывает именем метода; 0, если это не он.
fn operator_name(bytes: &[u8], i: usize) -> usize {
    let a = at(bytes, i);
    let b = at(bytes, i + 1);
    let c = at(bytes, i + 2);
    match a {
        b'<' if b == b'=' && c == b'>' => 3,
        b'<' | b'>' if b == a || b == b'=' => 2,
        b'<' | b'>' | b'&' | b'^' | b'|' | b'/' | b'%' | b'`' => 1,
        b'=' if b == b'=' && c == b'=' => 3,
        b'=' if b == b'=' || b == b'~' => 2,
        b'+' | b'-' | b'~' if b == b'@' => 2,
        b'!' if b == b'=' || b == b'~' => 2,
        b'*' if b == b'*' => 2,
        b'+' | b'-' | b'~' | b'!' | b'*' => 1,
        b'.' if b == b'.' => 2,
        b'[' if b == b']' && c == b'=' => 3,
        b'[' if b == b']' => 2,
        _ => 0,
    }
}

fn punct(bytes: &[u8], i: usize) -> (u8, usize) {
    let a = at(bytes, i);
    let b = at(bytes, i + 1);
    let c = at(bytes, i + 2);
    match (a, b) {
        (b':', b':') => (SCOPE, 2),
        (b'&', b'.') => (SAFE_DOT, 2),
        (b'-', b'>') => (ARROW, 2),
        (b'=', b'>') => (FAT_ARROW, 2),
        (b'&', b'&') => (AND_AND, if c == b'=' { 3 } else { 2 }),
        (b'|', b'|') => (COALESCE, if c == b'=' { 3 } else { 2 }),
        (b'.', b'.') => (OPERATOR, if c == b'.' { 3 } else { 2 }),
        (b'=', b'=') => (OPERATOR, if c == b'=' { 3 } else { 2 }),
        (b'<', b'=') if c == b'>' => (OPERATOR, 3),
        (b'<', b'<') | (b'>', b'>') | (b'*', b'*') => (OPERATOR, if c == b'=' { 3 } else { 2 }),
        (b'=', b'~') | (b'!', b'~') => (OPERATOR, 2),
        (_, b'=')
            if matches!(
                a,
                b'<' | b'>' | b'!' | b'+' | b'-' | b'*' | b'/' | b'%' | b'^' | b'|' | b'&'
            ) =>
        {
            (OPERATOR, 2)
        }
        _ => (a, 1),
    }
}

/// Конец глобальной переменной: `$name`, `$1`, `$!`, `$-w`.
fn global_end(bytes: &[u8], i: usize) -> usize {
    let end = if at(bytes, i + 1) == b'-' {
        i + 3
    } else {
        word_end(bytes, i + 1).max(next_char(bytes, i + 1))
    };
    end.min(bytes.len())
}

fn closing(open: u8) -> u8 {
    match open {
        b'(' => b')',
        b'[' => b']',
        b'{' => b'}',
        b'<' => b'>',
        _ => open,
    }
}

/// Число: `1_000`, `0x1f`, `1.5e-3`, `2r`; точка — только перед цифрой.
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
        let dot = b == b'.' && !hex && at(bytes, i + 1).is_ascii_digit();
        if is_word(b) || sign || dot {
            i += 1;
        } else {
            break;
        }
    }
    i.max(from + 1)
}

/// `=`, `+=`, `||=`, но не сравнение.
fn is_assignment(bytes: &[u8], start: usize, len: usize) -> bool {
    if len == 0 || at(bytes, start + len - 1) != b'=' {
        return false;
    }
    let first = at(bytes, start);
    len == 1 || !(first == b'=' || first == b'!' || (len == 2 && matches!(first, b'<' | b'>')))
}

/// `%w[`, `%(`, `%r{`…: вид и место открывающего знака либо 0.
fn percent(bytes: &[u8], i: usize) -> (u8, usize) {
    let kind = at(bytes, i + 1);
    let typed = matches!(
        kind,
        b's' | b'r' | b'x' | b'q' | b'Q' | b'w' | b'i' | b'W' | b'I'
    );
    let open = if typed { i + 2 } else { i + 1 };
    let b = at(bytes, open);
    if !b.is_ascii_punctuation() || b == b'=' {
        return (0, 0);
    }
    (if typed { kind } else { b'Q' }, open)
}

impl Lexer {
    /// `{ |a, b|`: закрывает ли черта `last` параметры блока.
    fn is_block_end(&self, last: usize) -> bool {
        let mut i = last;
        while i > 0 && last - i < 64 {
            i -= 1;
            let t = self.out.tokens[i];
            if t.kind == Kind::Punct && t.code == b'|' {
                let before = if i > 0 { self.out.tokens[i - 1] } else { t };
                return (before.kind == Kind::Punct && before.code == b'{')
                    || (before.kind == Kind::Word && before.code == DO);
            }
        }
        false
    }

    /// Обязано ли имя, которое начинается после последнего токена, быть операндом.
    fn is_operand(&self, bytes: &[u8]) -> bool {
        let mut i = self.out.tokens.len();
        while i > 0 {
            i -= 1;
            let t = self.out.tokens[i];
            if t.kind == Kind::Word {
                return t.code == KEY || (t.code == WHEN && at(bytes, t.start) == b'w');
            }
            if t.kind != Kind::Punct {
                return false;
            }
            let prefix = self.out.fresh[i];
            match t.code {
                b'?' | b':' | FAT_ARROW => return true,
                AND_AND | COALESCE | OPERATOR => {
                    let first = at(bytes, t.start);
                    let equals = at(bytes, t.end.saturating_sub(1)) == b'=';
                    return !equals || matches!(first, b'=' | b'!' | b'<' | b'>');
                }
                b'*' | b'&' => return true,
                b',' => return self.stage() == Stage::Values,
                b'|' => return !self.is_block_end(i),
                b'=' => return self.is_endless(i),
                b'!' | b'-' | b'+' | b'~' if prefix => {}
                b'-' | b'+' | b'/' | b'%' | b'<' | b'>' | b'^' => return true,
                _ => return false,
            }
        }
        false
    }

    /// `def имя(…) =` перед телом: стоит ли там знак с номером `equals`.
    fn is_endless(&self, equals: usize) -> bool {
        let mut i = equals;
        let mut depth = 0;
        while i > 0 && equals - i < MAX_HEADER {
            i -= 1;
            let t = self.out.tokens[i];
            if t.kind == Kind::Word && t.code == METHOD_NAME && depth == 0 {
                return true;
            }
            match (t.kind, t.code) {
                (Kind::Punct, b')') => depth += 1,
                (Kind::Punct, b'(') if depth > 0 => depth -= 1,
                _ => {}
            }
            if depth == 0 && (t.kind, t.code) != (Kind::Punct, b'(') {
                return false;
            }
        }
        false
    }

    fn push(&mut self, kind: Kind, code: u8, start: usize, end: usize, state: State) {
        self.out.tokens.push(Token {
            kind,
            code,
            start,
            end,
        });
        self.out.fresh.push(self.state == State::Begin);
        self.out.commands.push(false);
        self.state = state;
    }

    fn last(&self) -> (Kind, u8) {
        match self.out.tokens.last() {
            Some(token) => (token.kind, token.code),
            None => (Kind::Other, 0),
        }
    }

    fn stage(&self) -> Stage {
        match self.levels.last() {
            Some(level) => level.stage,
            None => Stage::Start,
        }
    }

    /// Внутри `? … :`.
    fn is_conditional(&self) -> bool {
        match self.levels.last() {
            Some(level) => level.conditions > 0,
            None => false,
        }
    }

    fn set_stage(&mut self, stage: Stage) {
        if let Some(level) = self.levels.last_mut() {
            level.stage = stage;
        }
    }

    /// Последний токен — `..` после выражения: правого конца у диапазона может и
    /// не быть, тогда выражение здесь и кончается.
    fn is_open_range(&self, bytes: &[u8]) -> bool {
        let count = self.out.tokens.len();
        if count == 0 || self.out.fresh[count - 1] {
            return false;
        }
        let last = self.out.tokens[count - 1];
        let arguments = match self.levels.last() {
            Some(level) => level.arguments,
            None => false,
        };
        !arguments
            && last.kind == Kind::Punct
            && last.code == OPERATOR
            && at(bytes, last.start) == b'.'
    }

    /// Предыдущее имя — вызов с аргументами без скобок, они начинаются здесь.
    fn command(&mut self) {
        self.set_stage(Stage::Command);
        let count = self.out.commands.len();
        if count > 0 {
            self.out.commands[count - 1] = true;
        }
        self.state = State::Begin;
    }

    /// Текст строки с позиции `from`: до вставки `#{` либо до конца.
    fn text(&mut self, bytes: &[u8], start: usize, from: usize) -> usize {
        let mut top = match self.strings.last() {
            Some(value) => *value,
            None => return from,
        };
        let raw = matches!(top.kind, b'\'' | b'q' | b'w' | b'i' | b's');
        let mut i = from;
        while i < bytes.len() {
            let b = bytes[i];
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == top.close {
                if top.nesting == 0 {
                    i += 1;
                    if top.kind == b'r' {
                        while at(bytes, i).is_ascii_lowercase() {
                            i += 1;
                        }
                    }
                    break;
                }
                top.nesting -= 1;
            } else if b == top.open {
                top.nesting += 1;
            } else if b == b'#' && !raw && at(bytes, i + 1) == b'{' {
                if let Some(value) = self.strings.last_mut() {
                    value.nesting = top.nesting;
                }
                return self.interpolation(start, i);
            }
            i += 1;
        }
        let end = i.min(bytes.len());
        let _ = self.strings.pop();
        self.push(Kind::Str, b'"', start, end, State::End);
        end
    }

    fn interpolation(&mut self, start: usize, at: usize) -> usize {
        self.push(Kind::Str, b'"', start, at, State::End);
        self.push(Kind::Punct, b'(', at, at + 2, State::Begin);
        self.levels.push(LEVEL);
        at + 2
    }

    fn string(&mut self, bytes: &[u8], start: usize, kind: u8, open: usize) -> usize {
        let mark = at(bytes, open);
        let close = closing(mark);
        let value = Open {
            kind,
            open: mark,
            close,
            depth: 0,
            nesting: 0,
            heredoc: Heredoc::default(),
        };
        self.strings.push(value);
        self.text(bytes, start, open + 1)
    }

    /// Конец метки heredoc, если она стоит на строке с позиции `line`.
    fn heredoc_end(&self, bytes: &[u8], line: usize, heredoc: Heredoc) -> usize {
        let mut i = line;
        while heredoc.indented && (at(bytes, i) == b' ' || at(bytes, i) == b'\t') {
            i += 1;
        }
        let end = i + heredoc.label.1 - heredoc.label.0;
        if end > bytes.len() || bytes[i..end] != bytes[heredoc.label.0..heredoc.label.1] {
            return 0;
        }
        let mut k = end;
        while is_blank(at(bytes, k)) {
            k += 1;
        }
        if k >= bytes.len() || bytes[k] == b'\n' {
            end
        } else {
            0
        }
    }

    /// Тело heredoc с позиции `from`; `line` — это начало строки. Второй
    /// результат: тело кончилось (иначе впереди вставка).
    fn body(&mut self, bytes: &[u8], start: usize, from: usize, line: bool) -> (usize, bool) {
        let heredoc = match self.strings.last() {
            Some(value) => value.heredoc,
            None => return (from, true),
        };
        let mut i = from;
        let mut begins = line;
        while i < bytes.len() {
            if begins {
                let end = self.heredoc_end(bytes, i, heredoc);
                if end > 0 {
                    i = end;
                    break;
                }
                begins = false;
            }
            match bytes[i] {
                b'\n' => begins = true,
                b'\\' if !heredoc.raw && at(bytes, i + 1) != b'\n' => i += 1,
                b'#' if !heredoc.raw && at(bytes, i + 1) == b'{' => {
                    return (self.interpolation(start, i), false);
                }
                _ => {}
            }
            i += 1;
        }
        let end = i.min(bytes.len());
        let _ = self.strings.pop();
        self.push(Kind::Str, b'<', start, end, State::End);
        (end, true)
    }

    /// Остальные тела heredoc и возврат к тексту после них.
    fn heredoc_done(&mut self, bytes: &[u8], from: usize) -> usize {
        let mut end = from;
        while self.next_heredoc < self.heredocs.len() {
            let heredoc = self.heredocs[self.next_heredoc];
            self.next_heredoc += 1;
            let line = (line_end(bytes, end) + 1).min(bytes.len());
            self.strings.push(Open {
                kind: b'<',
                open: 0,
                close: 0,
                depth: 0,
                nesting: 0,
                heredoc,
            });
            let (stop, closed) = self.body(bytes, line, line, true);
            if !closed {
                return stop;
            }
            end = stop;
        }
        self.heredocs.clear();
        self.next_heredoc = 0;
        if let Some(state) = self.resume {
            self.resume = None;
            self.state = state;
            if state != State::Begin {
                let count = self.out.tokens.len();
                self.newline(bytes, end, end);
                if self.out.tokens.len() == count && self.joint < count {
                    // Дальше `.name`: цепочка продолжается через тело heredoc.
                    self.out.tokens[self.joint].kind = Kind::Other;
                }
            }
        }
        end
    }

    /// `\n`: кончает оператор, если выражение завершено и дальше не `.name` и не `&`.
    fn newline(&mut self, bytes: &[u8], at_line: usize, from: usize) {
        let (kind, code) = self.last();
        let word = kind == Kind::Word && matches!(code, DO | THEN | BEGIN | RETURN | BLOCK);
        if self.state == State::Begin && !word && !self.is_open_range(bytes) {
            return;
        }
        if from < self.gap.0 || from >= self.gap.1 {
            let mut i = from;
            loop {
                while i < bytes.len() && is_gap(bytes[i]) {
                    i += 1;
                }
                if at(bytes, i) != b'#' {
                    break;
                }
                i = line_end(bytes, i);
            }
            self.gap = (from, i);
        }
        let i = self.gap.1;
        let next = at(bytes, i);
        if (next == b'.' && at(bytes, i + 1) != b'.') || (next == b'&' && !word) {
            return;
        }
        if let Some(level) = self.levels.last_mut() {
            level.conditions = 0;
            level.stage = Stage::Start;
        }
        self.push(Kind::Punct, NEWLINE, at_line, at_line + 1, State::Begin);
    }

    /// `<<ID`, `<<~ID`, `<<-"ID"`: конец токена либо 0.
    fn heredoc(&mut self, bytes: &[u8], start: usize) -> usize {
        let mut i = start + 2;
        let indented = at(bytes, i) == b'-' || at(bytes, i) == b'~';
        if indented {
            i += 1;
        }
        let quote = at(bytes, i);
        let quoted = quote == b'\'' || quote == b'"' || quote == b'`';
        let label;
        let end;
        if quoted {
            let mut k = i + 1;
            while k < bytes.len() && bytes[k] != quote && bytes[k] != b'\n' {
                k += 1;
            }
            label = (i + 1, k);
            end = (k + 1).min(bytes.len());
        } else {
            end = word_end(bytes, i);
            label = (i, end);
        }
        if label.0 >= label.1 {
            return 0;
        }
        self.heredocs.push(Heredoc {
            label,
            indented,
            raw: quote == b'\'',
        });
        self.push(Kind::Str, b'"', start, end, State::End);
        end
    }

    /// Имя после `def`, `alias`, `undef`: слово с хвостом `?`, `!`, `=` либо знак.
    fn method_name(&mut self, bytes: &[u8], from: usize, setter: bool) -> usize {
        let mut i = gap_end(bytes, from);
        if !setter && at(bytes, i) == b'$' && !is_gap(at(bytes, i + 1)) {
            // `alias $new $old`: у системных переменных имя — один знак, `$'`.
            let end = global_end(bytes, i);
            self.push(Kind::Word, METHOD_NAME, i, end, State::End);
            return end;
        }
        // `alias :new :old`.
        let start = i;
        if !setter && at(bytes, i) == b':' {
            i += 1;
        }
        let mut end = i;
        while at(bytes, end) == b'@' {
            end += 1;
        }
        end = word_end(bytes, end);
        if end == i {
            end = i + operator_name(bytes, i);
        } else {
            let next = at(bytes, end + 1);
            if at(bytes, end) == b'?' || (at(bytes, end) == b'!' && next != b'=') {
                end += 1;
            } else if at(bytes, end) == b'='
                && (setter || is_gap(next))
                && next != b'>'
                && next != b'~'
            {
                end += 1;
            }
        }
        if end > i {
            self.push(Kind::Word, METHOD_NAME, start, end, State::End);
        }
        end.max(from)
    }

    /// `def`, необязательный получатель и имя.
    fn definition(&mut self, bytes: &[u8], from: usize) -> usize {
        let i = gap_end(bytes, from);
        let mut k = i;
        if at(bytes, i) == b'(' {
            let mut depth = 0;
            while k < bytes.len() && k < i + 1000 {
                if bytes[k] == b'(' {
                    depth += 1;
                } else if bytes[k] == b')' {
                    depth -= 1;
                    if depth == 0 {
                        k += 1;
                        break;
                    }
                }
                k += 1;
            }
        } else {
            while at(bytes, k) == b'@' || at(bytes, k) == b'$' {
                k += 1;
            }
            k = word_end(bytes, k);
        }
        let dot = gap_end(bytes, k);
        if k > i && at(bytes, dot) == b'.' {
            self.push(Kind::Other, 0, i, k, State::End);
            self.push(Kind::Punct, b'.', dot, dot + 1, State::Begin);
            return self.method_name(bytes, dot + 1, true);
        }
        if k > i && dot == k && starts_at(bytes, k, b"::") {
            self.push(Kind::Other, 0, i, k, State::End);
            self.push(Kind::Punct, SCOPE, dot, dot + 2, State::Begin);
            return self.method_name(bytes, dot + 2, true);
        }
        self.method_name(bytes, i, true)
    }

    fn word(&mut self, bytes: &[u8], source: &str, start: usize, spaced: bool) -> usize {
        let mut name = start;
        while at(bytes, name) == b'@' {
            name += 1;
        }
        let mut end = word_end(bytes, name);
        let next = at(bytes, end + 1);
        let mut code = 0;
        let sigil = name > start;
        let (kind, before) = self.last();
        let member = kind == Kind::Punct
            && (before == b'.' || before == SAFE_DOT || (before == SCOPE && !spaced));
        if !sigil
            && (at(bytes, end) == b'?' || (at(bytes, end) == b'!' && next != b'=' && next != b'~'))
        {
            // `a ?b`, но `x ? y? : z`; `foo?=` не бывает.
            code = SUFFIXED;
            end += 1;
        }
        let text = slice(source, start, end);
        let open = self.is_conditional();
        let colon = at(bytes, end) == b':' && at(bytes, end + 1) != b':';
        if colon && !sigil && !member && !(open && is_gap(at(bytes, end + 1))) {
            if self.state == State::Name {
                self.command();
            }
            self.push(Kind::Word, KEY, start, end + 1, State::Begin);
            return end + 1;
        }
        if sigil {
            code = VARIABLE;
        } else if !member {
            let known = word_code(text);
            if known != 0 {
                code = known;
            }
        }
        if code == 0 && text.chars().next().is_some_and(|c: char| c.is_uppercase()) {
            code = CONSTANT;
        }
        if self.state == State::Name {
            let stops = matches!(
                code,
                IF | WHILE | RESCUE | AND | THEN | DO | END | IN | WHEN
            );
            if !stops {
                self.command();
            }
        }
        if matches!(code, IF | WHILE | RESCUE) && self.is_open_range(bytes) {
            // `a = 1.. if b`.
            self.state = State::End;
        }
        if matches!(code, BEGIN..=RETURN) {
            self.set_stage(Stage::Start);
        }
        let state = match code {
            END | LITERAL => State::End,
            0 | CONSTANT | SUFFIXED | VARIABLE => State::Name,
            _ => State::Begin,
        };
        self.operand = self.is_operand(bytes);
        self.push(Kind::Word, code, start, end, state);
        if code == DEF {
            return self.definition(bytes, end);
        }
        if code == NOT && text == "alias" {
            let first = self.method_name(bytes, end, false);
            return self.method_name(bytes, first, false);
        }
        if code == NOT && text == "undef" {
            return self.method_name(bytes, end, false);
        }
        end
    }

    /// `:name`, `:"…"`, `:+`: конец символа либо 0.
    fn symbol(&mut self, bytes: &[u8], start: usize) -> usize {
        let next = at(bytes, start + 1);
        if next == b'"' || next == b'\'' {
            return self.string(bytes, start, next, start + 1);
        }
        let mut i = start + 1;
        while (at(bytes, i) == b'@' || at(bytes, i) == b'$') && i < start + 3 {
            i += 1;
        }
        let mut end = word_end(bytes, i);
        if end == i {
            let len = operator_name(bytes, i);
            if len == 0 {
                return 0;
            }
            end = word_end(bytes, i + len);
        } else {
            if at(bytes, end) == b'?' || at(bytes, end) == b'!' {
                end += 1;
            }
            if at(bytes, end) == b'=' && at(bytes, end + 1) != b'>' {
                end += 1;
            }
        }
        self.push(Kind::Str, b':', start, end, State::End);
        end
    }

    /// Знаки, которые в начале выражения значат иное, чем между выражениями.
    /// Возвращает 0, если это обычный знак.
    fn begins(&mut self, bytes: &[u8], i: usize, spaced: bool) -> usize {
        let b = bytes[i];
        let next = at(bytes, i + 1);
        let name = self.state == State::Name;
        if self.state == State::End || (name && self.operand) {
            return 0;
        }
        match b {
            b'/' if !name || (spaced && !is_gap(next) && next != b'=') => {
                if name {
                    self.command();
                }
                self.string(bytes, i, b'r', i)
            }
            b'%' => {
                let (kind, open) = percent(bytes, i);
                if kind == 0 {
                    return 0;
                }
                if name {
                    self.command();
                }
                self.string(bytes, i, kind, open)
            }
            b'<' if next == b'<' && self.last() != (Kind::Word, CLASS) => {
                let state = self.state;
                if name {
                    self.command();
                }
                let end = self.heredoc(bytes, i);
                if end == 0 {
                    self.state = state;
                    let count = self.out.commands.len();
                    if name && count > 0 {
                        self.out.commands[count - 1] = false;
                    }
                }
                end
            }
            b'?' if !is_gap(next)
                && (!name || (spaced && !is_word(at(bytes, next_char(bytes, i + 1))))) =>
            {
                if name {
                    self.command();
                }
                let mut end = next_char(bytes, i + 1);
                if next == b'\\' {
                    end = word_end(bytes, next_char(bytes, end));
                }
                self.push(Kind::Str, b'?', i, end, State::End);
                end
            }
            b':' if next != b':' && (!name || spaced) => {
                let state = self.state;
                if name && !is_gap(next) {
                    self.command();
                }
                let end = self.symbol(bytes, i);
                if end == 0 {
                    self.state = state;
                }
                end
            }
            _ => 0,
        }
    }

    /// Начинает ли знак аргумент после имени и пробела.
    fn starts_argument(&self, bytes: &[u8], i: usize) -> bool {
        let next = at(bytes, i + 1);
        match bytes[i] {
            b'[' | b'(' | b'~' => true,
            b'-' => next == b'>' || (!is_gap(next) && next != b'='),
            b'*' => {
                let after = if next == b'*' { at(bytes, i + 2) } else { next };
                !is_gap(after) && after != b'='
            }
            b'&' => !is_gap(next) && next != b'&' && next != b'.' && next != b'=',
            b'!' => next != b'=' && next != b'~',
            b':' => next == b':' && !is_gap(at(bytes, i + 2)),
            _ => false,
        }
    }

    fn step(&mut self, bytes: &[u8], source: &str, i: usize, spaced: bool) -> usize {
        let b = bytes[i];
        let next = at(bytes, i + 1);
        if b == b'#' {
            // `\r` перед концом строки оригинал оставляет в комментарии.
            let end = line_end(bytes, i);
            let before = self.out.tokens.len();
            self.out.comments.push(Comment {
                start: i,
                end,
                before,
            });
            return end;
        }
        if is_word(b) && !b.is_ascii_digit() || (b == b'@' && (is_word(next) || next == b'@')) {
            return self.word(bytes, source, i, spaced);
        }
        let dot = self.last() == (Kind::Punct, b'.') || self.last() == (Kind::Punct, SAFE_DOT);
        if dot && operator_name(bytes, i) > 0 {
            // `a.+ b`, `a.[](1)`.
            let end = i + operator_name(bytes, i);
            self.push(Kind::Word, 0, i, end, State::Name);
            return end;
        }
        if b.is_ascii_digit() {
            if self.state == State::Name {
                self.command();
            }
            let end = number_end(bytes, i);
            self.push(Kind::Number, 0, i, end, State::End);
            return end;
        }
        if b == b'$' && !is_gap(next) {
            if self.state == State::Name {
                self.command();
            }
            let end = global_end(bytes, i);
            self.operand = self.is_operand(bytes);
            self.push(Kind::Word, VARIABLE, i, end, State::Name);
            return end;
        }
        if b == b'"' || b == b'\'' || b == b'`' {
            if self.state == State::Name {
                self.command();
            }
            let end = self.string(bytes, i, b, i);
            // `"ключ": значение`.
            if self.strings.is_empty() && at(bytes, end) == b':' && at(bytes, end + 1) != b':' {
                if !self.is_conditional() {
                    self.push(Kind::Punct, FAT_ARROW, end, end + 1, State::Begin);
                    return end + 1;
                }
            }
            return end;
        }
        let end = self.begins(bytes, i, spaced);
        if end > 0 {
            return end;
        }
        self.mark(bytes, i, spaced)
    }

    /// Обычный знак препинания.
    fn mark(&mut self, bytes: &[u8], i: usize, spaced: bool) -> usize {
        let b = bytes[i];
        let before = self.state;
        let argument = spaced && !self.operand && self.starts_argument(bytes, i);
        if self.state == State::Name && argument {
            self.command();
        }
        if !b.is_ascii_punctuation() {
            let end = next_char(bytes, i);
            self.push(Kind::Other, 0, i, end, State::End);
            return end;
        }
        let (code, len) = punct(bytes, i);
        match code {
            b'(' | b'[' | b'{' => {
                let mut level = LEVEL;
                level.arguments = code == b'[' || (code == b'(' && before != State::Begin);
                self.levels.push(level);
                if code == b'{' {
                    if let Some(open) = self.strings.last_mut() {
                        open.depth += 1;
                    }
                }
            }
            b')' | b']' | b'}' => {
                let _ = self.levels.pop();
                if code == b'}' {
                    if let Some(open) = self.strings.last_mut() {
                        if open.depth == 0 {
                            let start = i + 1;
                            let heredoc = open.kind == b'<';
                            self.push(Kind::Punct, b')', i, i + 1, State::End);
                            if !heredoc {
                                return self.text(bytes, start, start);
                            }
                            let (stop, closed) = self.body(bytes, start, start, false);
                            return if closed {
                                self.heredoc_done(bytes, stop)
                            } else {
                                stop
                            };
                        }
                        open.depth -= 1;
                    }
                }
                self.push(Kind::Punct, code, i, i + 1, State::End);
                return i + 1;
            }
            b'?' => {
                if let Some(level) = self.levels.last_mut() {
                    level.conditions += 1;
                }
            }
            b':' => {
                if let Some(level) = self.levels.last_mut() {
                    level.conditions = level.conditions.saturating_sub(1);
                }
            }
            b';' => self.set_stage(Stage::Start),
            b',' if self.stage() == Stage::Assigned => self.set_stage(Stage::Values),
            _ if self.stage() == Stage::Start && is_assignment(bytes, i, len) => {
                self.set_stage(Stage::Assigned);
            }
            _ => {}
        }
        self.push(Kind::Punct, code, i, i + len, State::Begin);
        i + len
    }

    /// Конец строки: тела heredoc и, если надо, конец оператора.
    fn line(&mut self, bytes: &[u8], i: usize) -> usize {
        if self.heredocs.is_empty() || self.resume.is_some() {
            self.newline(bytes, i, i + 1);
            return i + 1;
        }
        let state = self.state;
        if state != State::Begin {
            self.joint = self.out.tokens.len();
            self.push(Kind::Punct, NEWLINE, i, i + 1, State::Begin);
        }
        self.resume = Some(state);
        self.heredoc_done(bytes, i)
    }
}

/// Конец комментария `=begin … =end`.
fn block_comment_end(bytes: &[u8], start: usize) -> usize {
    let mut i = line_end(bytes, start);
    while i < bytes.len() {
        if starts_at(bytes, i + 1, b"=end") {
            return line_end(bytes, i + 1);
        }
        i = line_end(bytes, i + 1);
    }
    bytes.len()
}

pub fn tokenize(source: &str) -> Lexed {
    let bytes = source.as_bytes();
    let mut lexer = Lexer {
        out: Lexed::default(),
        state: State::Begin,
        strings: Vec::new(),
        heredocs: Vec::new(),
        next_heredoc: 0,
        resume: None,
        joint: 0,
        levels: vec![LEVEL],
        gap: (0, 0),
        operand: false,
    };
    let mut i = if starts_at(bytes, 0, &[0xEF, 0xBB, 0xBF]) {
        3
    } else {
        0
    };
    let mut spaced = true;
    while i < bytes.len() {
        let b = bytes[i];
        let begins = i == 0 || bytes[i - 1] == b'\n';
        if begins && starts_at(bytes, i, b"=begin") {
            let end = block_comment_end(bytes, i);
            let before = lexer.out.tokens.len();
            lexer.out.comments.push(Comment {
                start: i,
                end,
                before,
            });
            i = end;
        } else if begins && starts_at(bytes, i, b"__END__") && is_gap(at(bytes, i + 7)) {
            break;
        } else if b == b'\n' {
            i = lexer.line(bytes, i).max(i + 1);
            spaced = true;
        } else if is_blank(b) {
            i += 1;
            spaced = true;
        } else if b == b'\\' && (at(bytes, i + 1) == b'\n' || at(bytes, i + 1) == b'\r') {
            i = line_end(bytes, i) + 1;
            spaced = true;
        } else {
            i = lexer.step(bytes, source, i, spaced).max(i + 1);
            spaced = false;
        }
    }
    lexer.out
}
