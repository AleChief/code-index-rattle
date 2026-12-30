//! Разбор шаблона в дерево. Грамматика и ошибки — крейта `regex-syntax` 0.8.
//!
//! Дерево лежит в одном векторе, дети — номера узлов. Скобки разбираются с явным
//! стеком, поэтому глубина шаблона стек программы не расходует; вложенность
//! больше `NEST_LIMIT` — ошибка, как в оригинале.

use crate::charset::{self, MAX_CODE, Range};
use crate::error::{Span, SyntaxError};
use crate::program::{SIZE_LIMIT, too_big};

/// Предел вложенности скобок, классов, повторов и перечислений.
pub const NEST_LIMIT: u32 = 250;
/// Предел общего числа диапазонов в дереве. Программа с ним заведомо больше
/// `SIZE_LIMIT`, поэтому отказ здесь лишь бережёт память.
const RANGE_LIMIT: usize = SIZE_LIMIT / 8;
/// Объединение класса сливается заново, когда вырастает вдвое против прошлого раза.
const UNION_STEP: usize = 4096;

/// Проверка места без поглощения символов.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Look {
    Start,
    End,
    StartLine,
    EndLine,
    StartCrlf,
    EndCrlf,
    Word,
    NotWord,
    WordStart,
    WordEnd,
    WordStartHalf,
    WordEndHalf,
}

#[derive(Debug, Clone)]
pub enum Kind {
    Empty,
    /// `(?i)` на своём месте: совпадает с пустым, но повторить его нельзя.
    Flags,
    Set(Vec<Range>),
    /// `ascii` — границы слова считаются по ASCII (`(?-u)`).
    Look {
        look: Look,
        ascii: bool,
    },
    Repeat {
        sub: usize,
        min: u32,
        max: Option<u32>,
        greedy: bool,
    },
    Concat(Vec<usize>),
    Alternate(Vec<usize>),
    Group {
        sub: usize,
        capture: bool,
    },
}

#[derive(Debug, Clone)]
pub struct Node {
    pub kind: Kind,
    /// Высота поддерева в уровнях, которые считает `NEST_LIMIT`.
    height: u32,
    /// Любое совпадение содержит хотя бы один символ.
    pub consumes: bool,
    /// Любое совпадение пустое.
    only_empty: bool,
}

/// Дерево разобранного шаблона.
#[derive(Debug, Clone)]
pub struct Tree {
    pub nodes: Vec<Node>,
    pub root: usize,
}

/// Режимы; действуют до конца группы, в которой включены.
#[derive(Debug, Clone, Copy)]
pub struct Flags {
    pub ignore_case: bool,
    pub multi_line: bool,
    pub dot_all: bool,
    pub swap_greed: bool,
    pub unicode: bool,
    pub crlf: bool,
    pub verbose: bool,
}

impl Flags {
    pub fn new(multi_line: bool, ignore_case: bool) -> Flags {
        Flags {
            ignore_case,
            multi_line,
            dot_all: false,
            swap_greed: false,
            unicode: true,
            crlf: false,
            verbose: false,
        }
    }

    fn set(&mut self, flag: char, on: bool) {
        match flag {
            'i' => self.ignore_case = on,
            'm' => self.multi_line = on,
            's' => self.dot_all = on,
            'U' => self.swap_greed = on,
            'u' => self.unicode = on,
            'R' => self.crlf = on,
            _ => self.verbose = on,
        }
    }
}

/// Незакрытая конструкция вокруг текущей последовательности.
enum Frame {
    Group {
        before: Vec<usize>,
        open: usize,
        flags: Flags,
        capture: bool,
    },
    Alternation(Vec<usize>),
}

#[derive(Clone, Copy)]
enum SetOp {
    Intersection,
    Difference,
    SymmetricDifference,
}

/// Объединение элементов класса с учётом их числа и высоты.
struct Union {
    ranges: Vec<Range>,
    /// Длина `ranges` после последнего слияния.
    merged: usize,
    count: usize,
    height: u32,
}

impl Union {
    fn new() -> Union {
        Union {
            ranges: Vec::new(),
            merged: 0,
            count: 0,
            height: 0,
        }
    }

    fn push(&mut self, ranges: &[Range], height: u32) {
        self.ranges.extend_from_slice(ranges);
        if self.ranges.len() > UNION_STEP.max(self.merged * 2) {
            charset::normalize(&mut self.ranges);
            self.merged = self.ranges.len();
        }
        self.count += 1;
        self.height = self.height.max(height);
    }

    fn into_operand(self) -> Operand {
        let mut ranges = self.ranges;
        charset::normalize(&mut ranges);
        Operand {
            ranges,
            height: if self.count > 1 {
                self.height + 1
            } else {
                self.height
            },
        }
    }
}

struct Operand {
    ranges: Vec<Range>,
    height: u32,
}

enum ClassFrame {
    Open {
        parent: Union,
        span: Span,
        negated: bool,
    },
    Op {
        op: SetOp,
        left: Operand,
    },
}

/// Одиночный элемент шаблона или класса.
enum Atom {
    /// `byte` — запись `\xNN`: в режиме `(?-u)` это байт, а не символ.
    Char {
        c: char,
        byte: bool,
    },
    Set(Vec<Range>),
    Look(Look),
}

struct Parser {
    pattern: Vec<char>,
    at: usize,
    flags: Flags,
    nodes: Vec<Node>,
    frames: Vec<Frame>,
    classes: Vec<ClassFrame>,
    names: Vec<(String, Span)>,
    /// Сколько диапазонов уже в дереве.
    ranges: usize,
    /// Первая ошибка смысла. Ошибка грамматики дальше по шаблону её вытесняет:
    /// оригинал сначала разбирает шаблон целиком и лишь потом переводит.
    late: Option<SyntaxError>,
}

const NOT_UTF8: &str = "pattern can match invalid UTF-8";
const NO_UNICODE: &str = "Unicode not allowed here";
const NO_PROPERTY: &str = "Unicode property not found (supported: general categories, \
     White_Space, scripts Cyrillic, Latin, Greek, Han, Arabic, Hebrew, Armenian, Georgian)";
const ESCAPE_EOF: &str = "incomplete escape sequence, reached end of pattern prematurely";
const CLASS_UNCLOSED: &str = "unclosed character class";
const COUNT_UNCLOSED: &str = "unclosed counted repetition";
const REPEAT_NOTHING: &str = "repetition operator missing expression";
const GROUP_UNCLOSED: &str = "unclosed group";
const COUNT_EMPTY: &str = "repetition quantifier expects a valid decimal";

pub fn parse(pattern: &[char], flags: Flags) -> Result<Tree, SyntaxError> {
    let mut parser = Parser {
        pattern: pattern.to_vec(),
        at: 0,
        flags,
        nodes: Vec::new(),
        frames: Vec::new(),
        classes: Vec::new(),
        names: Vec::new(),
        ranges: 0,
        late: None,
    };
    let root = parser.parse()?;
    if parser.ranges > RANGE_LIMIT {
        let mut error = SyntaxError::new(too_big().as_str(), 0, 0);
        error.plain = true;
        return Err(error);
    }
    if parser.nodes[root].height > NEST_LIMIT {
        let message =
            format!("exceed the maximum number of nested parentheses/brackets ({NEST_LIMIT})");
        return Err(SyntaxError::new(message.as_str(), 0, pattern.len()));
    }
    if let Some(error) = parser.late {
        return Err(error);
    }
    Ok(Tree {
        nodes: parser.nodes,
        root,
    })
}

impl Parser {
    // ── Чтение шаблона ──────────────────────────────────────────────────────

    fn is_eof(&self) -> bool {
        self.at >= self.pattern.len()
    }

    /// Текущий символ; в конце шаблона — `\0`, поэтому конец проверяется отдельно.
    fn char(&self) -> char {
        self.char_at(self.at)
    }

    fn char_at(&self, at: usize) -> char {
        if at < self.pattern.len() {
            self.pattern[at]
        } else {
            '\0'
        }
    }

    /// Переходит к следующему символу; `false` — шаблон кончился.
    fn bump(&mut self) -> bool {
        if self.is_eof() {
            return false;
        }
        self.at += 1;
        !self.is_eof()
    }

    fn bump_if(&mut self, prefix: &str) -> bool {
        let mut at = self.at;
        for c in prefix.chars() {
            if at >= self.pattern.len() || self.pattern[at] != c {
                return false;
            }
            at += 1;
        }
        self.at = at;
        true
    }

    fn bump_and_space(&mut self) -> bool {
        if !self.bump() {
            return false;
        }
        self.skip_space();
        !self.is_eof()
    }

    /// В режиме `x` пропускает пробелы и комментарии `# ...`.
    fn skip_space(&mut self) {
        if !self.flags.verbose {
            return;
        }
        while !self.is_eof() {
            let c = self.char();
            if c.is_whitespace() {
                self.at += 1;
            } else if c == '#' {
                while !self.is_eof() && self.char() != '\n' {
                    self.at += 1;
                }
                self.bump();
            } else {
                break;
            }
        }
    }

    /// Следующий значащий символ, без сдвига. После `#` комментарий не пропускается:
    /// так ведёт себя и оригинал.
    fn peek_space(&self) -> char {
        let first = self.at + 1;
        if !self.flags.verbose {
            return self.char_at(first);
        }
        let mut in_comment = false;
        for at in first..self.pattern.len() {
            let c = self.pattern[at];
            if c.is_whitespace() {
                continue;
            }
            if in_comment || c != '#' {
                return c;
            }
            in_comment = true;
        }
        self.char_at(first)
    }

    fn error<T>(&self, message: &str, start: usize, end: usize) -> Result<T, SyntaxError> {
        Err(SyntaxError::new(message, start, end))
    }

    fn fail_late(&mut self, message: &str, start: usize, end: usize) {
        if self.late.is_none() {
            self.late = Some(SyntaxError::new(message, start, end));
        }
    }

    // ── Узлы ────────────────────────────────────────────────────────────────

    fn add(&mut self, kind: Kind, height: u32, consumes: bool, only_empty: bool) -> usize {
        self.nodes.push(Node {
            kind,
            height,
            consumes,
            only_empty,
        });
        self.nodes.len() - 1
    }

    fn add_set(&mut self, ranges: Vec<Range>, height: u32) -> usize {
        self.ranges = self.ranges.saturating_add(ranges.len());
        if self.ranges > RANGE_LIMIT {
            // шаблон уже отвергнут, осталось проверить грамматику
            return self.add(Kind::Empty, height, true, false);
        }
        self.add(Kind::Set(ranges), height, true, false)
    }

    fn add_concat(&mut self, items: Vec<usize>) -> usize {
        if items.is_empty() {
            return self.add(Kind::Empty, 0, false, true);
        }
        if items.len() == 1 {
            return items[0];
        }
        let mut height = 0;
        let mut consumes = false;
        let mut only_empty = true;
        for &item in items.iter() {
            height = height.max(self.nodes[item].height);
            consumes = consumes || self.nodes[item].consumes;
            only_empty = only_empty && self.nodes[item].only_empty;
        }
        self.add(Kind::Concat(items), height + 1, consumes, only_empty)
    }

    fn add_alternate(&mut self, items: Vec<usize>) -> usize {
        let mut height = 0;
        let mut consumes = true;
        let mut only_empty = true;
        for &item in items.iter() {
            height = height.max(self.nodes[item].height);
            consumes = consumes && self.nodes[item].consumes;
            only_empty = only_empty && self.nodes[item].only_empty;
        }
        self.add(Kind::Alternate(items), height + 1, consumes, only_empty)
    }

    fn add_repeat(&mut self, sub: usize, min: u32, max: Option<u32>, lazy: bool) -> usize {
        let height = self.nodes[sub].height + 1;
        let only_empty = self.nodes[sub].only_empty;
        let (mut min, mut max) = (min, max);
        if only_empty {
            // повторять пустое больше одного раза незачем
            min = min.min(1);
            max = Some(max.unwrap_or(1).min(1));
        }
        if max == Some(0) {
            return self.add(Kind::Empty, height, false, true);
        }
        let consumes = min > 0 && self.nodes[sub].consumes;
        let greedy = lazy == self.flags.swap_greed;
        self.add(
            Kind::Repeat {
                sub,
                min,
                max,
                greedy,
            },
            height,
            consumes,
            only_empty,
        )
    }

    // ── Последовательности и группы ─────────────────────────────────────────

    fn parse(&mut self) -> Result<usize, SyntaxError> {
        let mut concat: Vec<usize> = Vec::new();
        loop {
            self.skip_space();
            if self.is_eof() {
                break;
            }
            match self.char() {
                '(' => concat = self.open_group(concat)?,
                ')' => concat = self.close_group(concat)?,
                '|' => {
                    self.end_branch(concat);
                    self.bump();
                    concat = Vec::new();
                }
                '[' => {
                    let class = self.parse_class()?;
                    concat.push(class);
                }
                '?' => self.parse_repeat(&mut concat, 0, Some(1))?,
                '*' => self.parse_repeat(&mut concat, 0, None)?,
                '+' => self.parse_repeat(&mut concat, 1, None)?,
                '{' => self.parse_counted(&mut concat)?,
                _ => {
                    let item = self.parse_atom()?;
                    concat.push(item);
                }
            }
        }
        let root = match self.frames.pop() {
            None => self.add_concat(concat),
            Some(Frame::Alternation(mut branches)) => {
                branches.push(self.add_concat(concat));
                self.add_alternate(branches)
            }
            Some(Frame::Group { open, .. }) => return self.error(GROUP_UNCLOSED, open, open + 1),
        };
        if let Some(Frame::Group { open, .. }) = self.frames.pop() {
            return self.error(GROUP_UNCLOSED, open, open + 1);
        }
        Ok(root)
    }

    fn end_branch(&mut self, concat: Vec<usize>) {
        let branch = self.add_concat(concat);
        if let Some(Frame::Alternation(branches)) = self.frames.last_mut() {
            branches.push(branch);
            return;
        }
        self.frames.push(Frame::Alternation(vec![branch]));
    }

    fn open_group(&mut self, mut before: Vec<usize>) -> Result<Vec<usize>, SyntaxError> {
        let open = self.at;
        self.bump();
        self.skip_space();
        if self.bump_if("?=") || self.bump_if("?!") || self.bump_if("?<=") || self.bump_if("?<!") {
            let message = "look-around, including look-ahead and look-behind, is not supported";
            return self.error(message, open, self.at);
        }
        let inner = self.at;
        let old = self.flags;
        let mut capture = true;
        if self.bump_if("?P<") || self.bump_if("?<") {
            self.parse_name()?;
        } else if self.bump_if("?") {
            if self.is_eof() {
                return self.error(GROUP_UNCLOSED, open, open + 1);
            }
            capture = false;
            let changed = self.parse_flags()?;
            let last = self.char();
            self.bump();
            if last == ')' {
                if !changed {
                    return self.error(REPEAT_NOTHING, inner, inner);
                }
                before.push(self.add(Kind::Flags, 0, false, true));
                return Ok(before);
            }
        }
        self.frames.push(Frame::Group {
            before,
            open,
            flags: old,
            capture,
        });
        Ok(Vec::new())
    }

    fn close_group(&mut self, concat: Vec<usize>) -> Result<Vec<usize>, SyntaxError> {
        let last = self.add_concat(concat);
        let mut sub = last;
        let mut frame = self.frames.pop();
        if let Some(Frame::Alternation(mut branches)) = frame {
            branches.push(last);
            sub = self.add_alternate(branches);
            frame = self.frames.pop();
        }
        let Some(Frame::Group {
            mut before,
            flags,
            capture,
            ..
        }) = frame
        else {
            return self.error("unopened group", self.at, self.at + 1);
        };
        self.flags = flags;
        self.bump();
        let node = &self.nodes[sub];
        let (height, consumes, only_empty) = (node.height + 1, node.consumes, node.only_empty);
        before.push(self.add(Kind::Group { sub, capture }, height, consumes, only_empty));
        Ok(before)
    }

    fn parse_name(&mut self) -> Result<(), SyntaxError> {
        const EOF: &str = "unclosed capture group name";
        if self.is_eof() {
            return self.error(EOF, self.at, self.at);
        }
        let start = self.at;
        loop {
            let c = self.char();
            if c == '>' {
                break;
            }
            let valid = if self.at == start {
                c == '_' || c.is_alphabetic()
            } else {
                c == '_' || c == '.' || c == '[' || c == ']' || c.is_alphanumeric()
            };
            if !valid {
                return self.error("invalid capture group character", self.at, self.at + 1);
            }
            if !self.bump() {
                return self.error(EOF, self.at, self.at);
            }
        }
        let end = self.at;
        self.bump();
        if start == end {
            return self.error("empty capture group name", start, start);
        }
        let mut name = String::new();
        for i in start..end {
            name.push(self.pattern[i]);
        }
        for (known, span) in self.names.iter() {
            if known.as_str() == name.as_str() {
                let mut error = SyntaxError::new("duplicate capture group name", start, end);
                error.other = Some(*span);
                return Err(error);
            }
        }
        self.names.push((name, (start, end)));
        Ok(())
    }

    /// Флаги после `(?` до `:` или `)`. `false` — флагов нет.
    fn parse_flags(&mut self) -> Result<bool, SyntaxError> {
        let mut seen: Vec<(char, usize)> = Vec::new();
        let mut on = true;
        while self.char() != ':' && self.char() != ')' {
            let c = self.char();
            let here = self.at;
            if !matches!(c, '-' | 'i' | 'm' | 's' | 'U' | 'u' | 'R' | 'x') {
                return self.error("unrecognized flag", here, here + 1);
            }
            for &(known, place) in seen.iter() {
                if known == c {
                    let text = if c == '-' {
                        "flag negation operator repeated"
                    } else {
                        "duplicate flag"
                    };
                    let mut error = SyntaxError::new(text, here, here + 1);
                    error.other = Some((place, place + 1));
                    return Err(error);
                }
            }
            seen.push((c, here));
            if c == '-' {
                on = false;
            } else {
                self.flags.set(c, on);
            }
            if !self.bump() {
                return self.error("expected flag but got end of regex", self.at, self.at);
            }
        }
        if let Some(&('-', place)) = seen.last() {
            return self.error("dangling flag negation operator", place, place + 1);
        }
        Ok(!seen.is_empty())
    }

    // ── Повторы ─────────────────────────────────────────────────────────────

    /// Снимает с последовательности то, к чему относится повтор.
    fn take_repeated(&mut self, concat: &mut Vec<usize>) -> Result<usize, SyntaxError> {
        if let Some(sub) = concat.pop()
            && !matches!(self.nodes[sub].kind, Kind::Flags)
        {
            return Ok(sub);
        }
        self.error(REPEAT_NOTHING, self.at, self.at)
    }

    fn parse_repeat(
        &mut self,
        concat: &mut Vec<usize>,
        min: u32,
        max: Option<u32>,
    ) -> Result<(), SyntaxError> {
        let sub = self.take_repeated(concat)?;
        let mut lazy = false;
        if self.bump() && self.char() == '?' {
            lazy = true;
            self.bump();
        }
        concat.push(self.add_repeat(sub, min, max, lazy));
        Ok(())
    }

    fn parse_counted(&mut self, concat: &mut Vec<usize>) -> Result<(), SyntaxError> {
        let start = self.at;
        let sub = self.take_repeated(concat)?;
        if !self.bump_and_space() {
            return self.error(COUNT_UNCLOSED, start, self.at);
        }
        let low = self.parse_decimal();
        if self.is_eof() {
            return self.error(COUNT_UNCLOSED, start, self.at);
        }
        let min;
        let max;
        if self.char() == ',' {
            if !self.bump_and_space() {
                return self.error(COUNT_UNCLOSED, start, self.at);
            }
            min = low?;
            max = if self.char() != '}' {
                Some(self.parse_decimal()?)
            } else {
                None
            };
        } else {
            min = low?;
            max = Some(min);
        }
        if self.is_eof() || self.char() != '}' {
            return self.error(COUNT_UNCLOSED, start, self.at);
        }
        let mut lazy = false;
        if self.bump_and_space() && self.char() == '?' {
            lazy = true;
            self.bump();
        }
        if let Some(max) = max
            && min > max
        {
            let message = "invalid repetition count range, the start must be <= the end";
            return self.error(message, start, self.at);
        }
        concat.push(self.add_repeat(sub, min, max, lazy));
        Ok(())
    }

    fn parse_decimal(&mut self) -> Result<u32, SyntaxError> {
        while !self.is_eof() && self.char().is_whitespace() {
            self.bump();
        }
        let start = self.at;
        let mut value: u64 = 0;
        let mut any = false;
        while !self.is_eof() && self.char().is_ascii_digit() {
            let digit = self.char() as u64 - '0' as u64;
            value = value.saturating_mul(10).saturating_add(digit);
            any = true;
            self.bump_and_space();
        }
        let end = self.at;
        while !self.is_eof() && self.char().is_whitespace() {
            self.bump_and_space();
        }
        if !any {
            return self.error(COUNT_EMPTY, start, end);
        }
        if value > u32::MAX as u64 {
            return self.error("decimal literal invalid", start, end);
        }
        Ok(value as u32)
    }

    // ── Одиночные элементы ──────────────────────────────────────────────────

    fn parse_atom(&mut self) -> Result<usize, SyntaxError> {
        let start = self.at;
        let c = self.char();
        let atom = match c {
            '\\' => self.parse_escape()?,
            '.' => {
                self.bump();
                Atom::Set(self.dot(start))
            }
            '^' => {
                self.bump();
                Atom::Look(match (self.flags.multi_line, self.flags.crlf) {
                    (false, _) => Look::Start,
                    (true, false) => Look::StartLine,
                    (true, true) => Look::StartCrlf,
                })
            }
            '$' => {
                self.bump();
                Atom::Look(match (self.flags.multi_line, self.flags.crlf) {
                    (false, _) => Look::End,
                    (true, false) => Look::EndLine,
                    (true, true) => Look::EndCrlf,
                })
            }
            _ => {
                self.bump();
                Atom::Char { c, byte: false }
            }
        };
        Ok(match atom {
            Atom::Set(ranges) => self.add_set(ranges, 0),
            Atom::Look(look) => {
                let ascii = !self.flags.unicode;
                self.add(Kind::Look { look, ascii }, 0, false, true)
            }
            Atom::Char { c, byte } => {
                let code = c as u32;
                if !self.flags.unicode && byte && code > 0x7F {
                    self.fail_late(NOT_UTF8, start, self.at);
                }
                let mut ranges = vec![(code, code)];
                self.fold(&mut ranges);
                self.add_set(ranges, 0)
            }
        })
    }

    fn dot(&mut self, start: usize) -> Vec<Range> {
        if !self.flags.unicode {
            self.fail_late(NOT_UTF8, start, start + 1);
        }
        if self.flags.dot_all {
            vec![(0, MAX_CODE)]
        } else if self.flags.crlf {
            vec![(0, 9), (11, 12), (14, MAX_CODE)]
        } else {
            vec![(0, 9), (11, MAX_CODE)]
        }
    }

    /// В режиме `i` дополняет набор символами другого регистра.
    fn fold(&self, ranges: &mut Vec<Range>) {
        if self.flags.ignore_case {
            if self.flags.unicode {
                charset::fold_unicode(ranges);
            } else {
                charset::fold_ascii(ranges);
            }
        }
    }

    /// Свёртка регистра и отрицание класса — в этом порядке, как в оригинале.
    fn fold_and_negate(&mut self, ranges: Vec<Range>, negated: bool, start: usize) -> Vec<Range> {
        let mut ranges = ranges;
        self.fold(&mut ranges);
        self.negate(ranges, negated, start)
    }

    fn negate(&mut self, ranges: Vec<Range>, negated: bool, start: usize) -> Vec<Range> {
        let mut ranges = ranges;
        if negated {
            ranges = charset::negate(&ranges, if self.flags.unicode { MAX_CODE } else { 0xFF });
        }
        if !self.flags.unicode
            && let Some(&(_, high)) = ranges.last()
            && high > 0x7F
        {
            self.fail_late(NOT_UTF8, start, self.at);
        }
        ranges
    }

    fn parse_escape(&mut self) -> Result<Atom, SyntaxError> {
        let start = self.at;
        if !self.bump() {
            return self.error(ESCAPE_EOF, start, self.at);
        }
        let c = self.char();
        match c {
            '0'..='9' => return self.error("backreferences are not supported", start, self.at + 1),
            'x' | 'u' | 'U' => return self.parse_hex(),
            'p' | 'P' => return self.parse_property(start),
            'd' | 's' | 'w' | 'D' | 'S' | 'W' => {
                self.bump();
                return Ok(Atom::Set(self.perl_class(c, start)));
            }
            _ => {}
        }
        self.bump();
        let literal = match c {
            'a' => '\x07',
            'f' => '\x0C',
            't' => '\t',
            'n' => '\n',
            'r' => '\r',
            'v' => '\x0B',
            'A' => return Ok(Atom::Look(Look::Start)),
            'z' => return Ok(Atom::Look(Look::End)),
            'B' => return Ok(Atom::Look(Look::NotWord)),
            '<' => return Ok(Atom::Look(Look::WordStart)),
            '>' => return Ok(Atom::Look(Look::WordEnd)),
            'b' => return Ok(Atom::Look(self.parse_word_boundary(start)?)),
            _ if c.is_ascii() && !c.is_ascii_alphanumeric() => c,
            _ => return self.error("unrecognized escape sequence", start, self.at),
        };
        Ok(Atom::Char {
            c: literal,
            byte: false,
        })
    }

    fn perl_class(&mut self, c: char, start: usize) -> Vec<Range> {
        let ranges = match (c.to_ascii_lowercase(), self.flags.unicode) {
            ('d', true) => charset::digit(),
            ('s', true) => charset::space(),
            (_, true) => charset::word(),
            ('d', false) => charset::ascii_class("digit").unwrap_or_default(),
            ('s', false) => charset::ascii_class("space").unwrap_or_default(),
            (_, false) => charset::ascii_class("word").unwrap_or_default(),
        };
        self.negate(ranges, c.is_ascii_uppercase(), start)
    }

    /// `\b`, `\b{start}`, `\b{end}`, `\b{start-half}`, `\b{end-half}`.
    fn parse_word_boundary(&mut self, start: usize) -> Result<Look, SyntaxError> {
        if self.is_eof() || self.char() != '{' {
            return Ok(Look::Word);
        }
        let brace = self.at;
        if !self.bump_and_space() {
            let message = "found either the beginning of a special word boundary or a bounded \
                 repetition on a \\b with an opening brace, but no closing brace";
            return self.error(message, start, self.at);
        }
        let contents = self.at;
        if !is_boundary_char(self.char()) {
            // это обычный повтор: `\b{2}`
            self.at = brace;
            return Ok(Look::Word);
        }
        let mut name = String::new();
        while !self.is_eof() && is_boundary_char(self.char()) {
            name.push(self.char());
            self.bump_and_space();
        }
        if self.is_eof() || self.char() != '}' {
            let message = "special word boundary assertion is either unclosed or contains an \
                 invalid character";
            return self.error(message, brace, self.at);
        }
        let end = self.at;
        self.bump();
        match name.as_str() {
            "start" => Ok(Look::WordStart),
            "end" => Ok(Look::WordEnd),
            "start-half" => Ok(Look::WordStartHalf),
            "end-half" => Ok(Look::WordEndHalf),
            _ => {
                let message = "unrecognized special word boundary assertion, valid choices are: \
                     start, end, start-half or end-half";
                self.error(message, contents, end)
            }
        }
    }

    /// `\xNN`, `\uNNNN`, `\UNNNNNNNN` и формы со скобками `\x{...}`.
    fn parse_hex(&mut self) -> Result<Atom, SyntaxError> {
        let kind = self.char();
        if !self.bump_and_space() {
            return self.error(ESCAPE_EOF, self.at, self.at);
        }
        if self.char() == '{' {
            return self.parse_hex_brace();
        }
        let start = self.at;
        let count = match kind {
            'x' => 2,
            'u' => 4,
            _ => 8,
        };
        let mut value: u32 = 0;
        for i in 0..count {
            if i > 0 && !self.bump_and_space() {
                return self.error(ESCAPE_EOF, self.at, self.at);
            }
            value = push_hex(value, self.hex_digit()?);
        }
        self.bump_and_space();
        match char::from_u32(value) {
            Some(c) => Ok(Atom::Char {
                c,
                byte: kind == 'x',
            }),
            None => self.error(
                "hexadecimal literal is not a Unicode scalar value",
                start,
                self.at,
            ),
        }
    }

    fn parse_hex_brace(&mut self) -> Result<Atom, SyntaxError> {
        let brace = self.at;
        let mut value: u32 = 0;
        let mut any = false;
        while self.bump_and_space() && self.char() != '}' {
            value = push_hex(value, self.hex_digit()?);
            any = true;
        }
        if self.is_eof() {
            return self.error(ESCAPE_EOF, brace, self.at);
        }
        let end = self.at;
        self.bump_and_space();
        if !any {
            return self.error("hexadecimal literal empty", brace, self.at);
        }
        match char::from_u32(value) {
            Some(c) => Ok(Atom::Char { c, byte: false }),
            None => self.error(
                "hexadecimal literal is not a Unicode scalar value",
                brace + 1,
                end,
            ),
        }
    }

    fn hex_digit(&self) -> Result<u32, SyntaxError> {
        match self.char().to_digit(16) {
            Some(digit) => Ok(digit),
            None => self.error("invalid hexadecimal digit", self.at, self.at + 1),
        }
    }

    /// `\pL`, `\p{имя}`, `\p{свойство=значение}` и отрицания.
    fn parse_property(&mut self, start: usize) -> Result<Atom, SyntaxError> {
        let mut negated = self.char() == 'P';
        if !self.bump_and_space() {
            return self.error(ESCAPE_EOF, self.at, self.at);
        }
        let mut name = String::new();
        let mut value: Option<String> = None;
        if self.char() == '{' {
            while self.bump_and_space() && self.char() != '}' {
                name.push(self.char());
            }
            if self.is_eof() {
                return self.error(ESCAPE_EOF, self.at, self.at);
            }
            self.bump();
            for separator in ["!=", ":", "="] {
                let Some(place) = name.as_str().find(separator) else {
                    continue;
                };
                value = Some(name.as_str()[place + separator.len()..].to_string());
                name.truncate(place);
                if separator == "!=" {
                    negated = !negated;
                }
                break;
            }
        } else {
            if self.char() == '\\' {
                return self.error("invalid Unicode character class", self.at, self.at + 1);
            }
            name.push(self.char());
            self.bump_and_space();
        }
        if !self.flags.unicode {
            self.fail_late(NO_UNICODE, start, self.at);
            return Ok(Atom::Set(Vec::new()));
        }
        let value = match &value {
            Some(value) => Some(value.as_str()),
            None => None,
        };
        match charset::property(name.as_str(), value) {
            Some(ranges) => Ok(Atom::Set(self.fold_and_negate(ranges, negated, start))),
            None => {
                self.fail_late(NO_PROPERTY, start, self.at);
                Ok(Atom::Set(Vec::new()))
            }
        }
    }

    // ── Классы в квадратных скобках ─────────────────────────────────────────

    fn parse_class(&mut self) -> Result<usize, SyntaxError> {
        let mut union = Union::new();
        loop {
            self.skip_space();
            if self.is_eof() {
                return self.class_unclosed();
            }
            let next = self.char_at(self.at + 1);
            match self.char() {
                '[' => {
                    if !self.classes.is_empty()
                        && let Some(ranges) = self.parse_ascii_class()
                    {
                        union.push(&ranges, 0);
                        continue;
                    }
                    union = self.open_class(union)?;
                }
                ']' => {
                    let operand = self.close_operand(union);
                    let Some(ClassFrame::Open {
                        parent,
                        span,
                        negated,
                    }) = self.classes.pop()
                    else {
                        return self.class_unclosed();
                    };
                    self.bump();
                    let ranges = self.fold_and_negate(operand.ranges, negated, span.0);
                    if self.classes.is_empty() {
                        return Ok(self.add_set(ranges, operand.height + 1));
                    }
                    union = parent;
                    union.push(&ranges, operand.height + 1);
                }
                '&' if next == '&' => union = self.open_operand(SetOp::Intersection, union),
                '-' if next == '-' => union = self.open_operand(SetOp::Difference, union),
                '~' if next == '~' => union = self.open_operand(SetOp::SymmetricDifference, union),
                _ => {
                    let ranges = self.parse_class_item()?;
                    union.push(&ranges, 0);
                }
            }
        }
    }

    fn class_unclosed<T>(&self) -> Result<T, SyntaxError> {
        let mut place = (0, 0);
        for frame in self.classes.iter() {
            if let ClassFrame::Open { span, .. } = frame {
                place = *span;
            }
        }
        self.error(CLASS_UNCLOSED, place.0, place.1)
    }

    fn open_class(&mut self, parent: Union) -> Result<Union, SyntaxError> {
        let start = self.at;
        if !self.bump_and_space() {
            return self.error(CLASS_UNCLOSED, start, self.at);
        }
        let negated = self.char() == '^';
        if negated && !self.bump_and_space() {
            return self.error(CLASS_UNCLOSED, start, self.at);
        }
        let mut union = Union::new();
        while self.char() == '-' {
            union.push(&[(0x2D, 0x2D)], 0);
            if !self.bump_and_space() {
                return self.error(CLASS_UNCLOSED, start, start);
            }
        }
        if union.count == 0 && self.char() == ']' {
            union.push(&[(0x5D, 0x5D)], 0);
            if !self.bump_and_space() {
                return self.error(CLASS_UNCLOSED, start, self.at);
            }
        }
        self.classes.push(ClassFrame::Open {
            parent,
            span: (start, self.at),
            negated,
        });
        Ok(union)
    }

    fn open_operand(&mut self, op: SetOp, union: Union) -> Union {
        self.at += 2;
        let left = self.close_operand(union);
        self.classes.push(ClassFrame::Op { op, left });
        Union::new()
    }

    /// Завершает правый операнд; если перед ним стоит операция, выполняет её.
    fn close_operand(&mut self, union: Union) -> Operand {
        let mut right = union.into_operand();
        if !matches!(self.classes.last(), Some(ClassFrame::Op { .. })) {
            return right;
        }
        let Some(ClassFrame::Op { op, mut left }) = self.classes.pop() else {
            return right;
        };
        self.fold(&mut left.ranges);
        self.fold(&mut right.ranges);
        let ranges = match op {
            SetOp::Intersection => charset::intersect(&left.ranges, &right.ranges),
            SetOp::Difference => charset::difference(&left.ranges, &right.ranges),
            SetOp::SymmetricDifference => {
                charset::symmetric_difference(&left.ranges, &right.ranges)
            }
        };
        Operand {
            ranges,
            height: left.height.max(right.height) + 1,
        }
    }

    /// `[:имя:]` внутри класса. Не вышло — место разбора не меняется.
    fn parse_ascii_class(&mut self) -> Option<Vec<Range>> {
        let start = self.at;
        if !self.bump_if("[:") {
            return None;
        }
        let negated = self.bump_if("^");
        let mut name = String::new();
        while !self.is_eof() && self.char() != ':' {
            name.push(self.char());
            self.at += 1;
        }
        if self.bump_if(":]")
            && let Some(ranges) = charset::ascii_class(name.as_str())
        {
            return Some(self.fold_and_negate(ranges, negated, start));
        }
        self.at = start;
        None
    }

    /// Символ, диапазон или вложенный `\w` класса.
    fn parse_class_item(&mut self) -> Result<Vec<Range>, SyntaxError> {
        let start = self.at;
        let first = self.parse_class_atom()?;
        let first_end = self.at;
        self.skip_space();
        if self.is_eof() {
            return self.class_unclosed();
        }
        if self.char() != '-' || self.peek_space() == ']' || self.peek_space() == '-' {
            return match first {
                Atom::Char { c, byte } => {
                    let code = self.class_code(c, byte, start, first_end);
                    Ok(vec![(code, code)])
                }
                Atom::Set(ranges) => Ok(ranges),
                Atom::Look(_) => self.error(
                    "invalid escape sequence found in character class",
                    start,
                    first_end,
                ),
            };
        }
        if !self.bump_and_space() {
            return self.class_unclosed();
        }
        let second_start = self.at;
        let second = self.parse_class_atom()?;
        let end = self.at;
        const LITERAL: &str = "invalid range boundary, must be a literal";
        let Atom::Char {
            c: low,
            byte: low_byte,
        } = first
        else {
            return self.error(LITERAL, start, first_end);
        };
        let Atom::Char {
            c: high,
            byte: high_byte,
        } = second
        else {
            return self.error(LITERAL, second_start, end);
        };
        if low > high {
            let message = "invalid character class range, the start must be <= the end";
            return self.error(message, start, end);
        }
        let low = self.class_code(low, low_byte, start, first_end);
        let high = self.class_code(high, high_byte, second_start, end);
        Ok(vec![(low, high)])
    }

    fn parse_class_atom(&mut self) -> Result<Atom, SyntaxError> {
        let c = self.char();
        if c == '\\' {
            return self.parse_escape();
        }
        self.bump();
        Ok(Atom::Char { c, byte: false })
    }

    /// Код символа класса; в режиме `(?-u)` допустим только ASCII.
    fn class_code(&mut self, c: char, byte: bool, start: usize, end: usize) -> u32 {
        if !self.flags.unicode && !c.is_ascii() {
            self.fail_late(
                if byte && c as u32 <= 0xFF {
                    NOT_UTF8
                } else {
                    NO_UNICODE
                },
                start,
                end,
            );
        }
        c as u32
    }
}

fn is_boundary_char(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '-'
}

/// Дописывает шестнадцатеричную цифру; слишком большое число остаётся негодным.
fn push_hex(value: u32, digit: u32) -> u32 {
    if value > MAX_CODE {
        value
    } else {
        value * 16 + digit
    }
}
