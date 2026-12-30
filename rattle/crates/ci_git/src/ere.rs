//! Регулярные выражения POSIX: ими git ищет коммит по `:/текст` и имя функции
//! для заголовка hunk. Правила разбора — как у glibc, обратных ссылок нет.
//!
//! Поиск идёт сразу по всем вариантам, поэтому время линейно по длине текста.

use crate::clock::Meter;

/// Предел размера программы: `(a{1000}){1000}` разворачивать нельзя.
const MAX_PROGRAM: usize = 60_000;
const MAX_REPEAT: usize = 32_767;
/// Предел вложенности скобок.
const MAX_DEPTH: usize = 200;
/// Коды выше Юникода: так хранятся байты, не сложившиеся в UTF-8.
const BAD_BYTE: u32 = 0x11_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// ERE; иначе BRE.
    pub extended: bool,
    pub ignore_case: bool,
}

/// Почему выражение не принято.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// Ошибка в записи.
    Invalid,
    /// Запись верна, но повторы или скобки разворачиваются сверх предела.
    TooBig,
}

/// Что написать, когда выражение не поместилось в пределы.
pub fn too_big(pattern: &str) -> String {
    let start: String = pattern.chars().take(100).collect();
    format!(
        "fatal: регулярное выражение слишком велико (больше {MAX_PROGRAM} шагов или \
         {MAX_DEPTH} вложенных скобок): {start}"
    )
}

#[derive(Clone, Debug)]
enum Token {
    Char(u32),
    Any,
    Set(usize),
    Open,
    Close,
    Bar,
    Repeat(usize, Option<usize>),
    Check(Place),
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Start,
    Finish,
    WordStart,
    WordEnd,
    WordEdge,
    WordInside,
}

#[derive(Clone, Debug)]
enum Item {
    Range(u32, u32),
    Class(Class),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Alpha,
    Digit,
    Alnum,
    Upper,
    Lower,
    Space,
    Blank,
    Punct,
    Print,
    Graph,
    Control,
    Hex,
    /// Буква, цифра или подчёркивание.
    Word,
}

#[derive(Clone, Debug)]
struct Set {
    negative: bool,
    items: Vec<Item>,
}

#[derive(Clone, Debug)]
enum Node {
    Empty,
    Char(u32),
    Any,
    Set(usize),
    Check(Place),
    Group(Box<Node>, usize),
    Row(Vec<Node>),
    Either(Vec<Node>),
    Repeat(Box<Node>, usize, Option<usize>),
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Char(u32),
    Any,
    Set(usize),
    Check(Place),
    /// Продолжить с обоих мест; первое предпочтительнее.
    Split(usize, usize),
    Jump(usize),
    /// Запомнить место начала (0) или конца (1) первой группы.
    Save(usize),
    Match,
}

/// Найденное место: весь текст и первая группа, в байтах.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub start: usize,
    pub end: usize,
    pub group: Option<(usize, usize)>,
}

#[derive(Clone, Debug)]
pub struct Regex {
    steps: Vec<Step>,
    sets: Vec<Set>,
    ignore_case: bool,
    utf8: bool,
}

/// Читает ли git тексты как UTF-8: это решает локаль процесса.
pub fn utf8_locale() -> bool {
    for name in ["LC_ALL", "LC_CTYPE", "LANG"] {
        if let Ok(value) = std::env::var(name) {
            if !value.is_empty() {
                let lower = value.to_ascii_lowercase();
                return lower.contains("utf-8") || lower.contains("utf8");
            }
        }
    }
    false
}

/// Знак, который начинается в этом месте, и его длина в байтах.
fn sign_at(text: &[u8], at: usize, utf8: bool) -> Option<(u32, usize)> {
    let byte = *text.get(at)?;
    if byte < 128 {
        return Some((byte as u32, 1));
    }
    let size = match byte {
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => 1,
    };
    if utf8 && size > 1 {
        if let Some(raw) = text.get(at..at + size) {
            if let Ok(good) = std::str::from_utf8(raw) {
                if let Some(sign) = good.chars().next() {
                    return Some((sign as u32, size));
                }
            }
        }
    }
    Some((BAD_BYTE + byte as u32, 1))
}

struct Lexer {
    signs: Vec<u32>,
    at: usize,
    extended: bool,
    sets: Vec<Set>,
    /// Прошлая лексема открывала группу или вариант: важно для `^` и `*` в BRE.
    fresh: bool,
}

impl Lexer {
    fn peek(&self, shift: usize) -> Option<u32> {
        self.signs.get(self.at + shift).copied()
    }

    fn is(&self, shift: usize, sign: u8) -> bool {
        self.peek(shift) == Some(sign as u32)
    }

    fn next(&mut self) -> Option<Token> {
        let fresh = self.fresh;
        let token = self.read(fresh)?;
        self.fresh = matches!(token, Token::Open | Token::Bar)
            || (fresh && !self.extended && matches!(token, Token::Check(Place::Start)));
        Some(token)
    }

    fn read(&mut self, fresh: bool) -> Option<Token> {
        let sign = match self.peek(0) {
            Some(sign) => sign,
            None => return Some(Token::End),
        };
        self.at += 1;
        if sign == b'\\' as u32 {
            return self.escaped();
        }
        if sign >= 128 {
            return Some(Token::Char(sign));
        }
        match sign as u8 {
            b'[' => self.set(),
            b'.' => Some(Token::Any),
            b'*' => {
                if !self.extended && fresh {
                    Some(Token::Char(sign))
                } else {
                    Some(Token::Repeat(0, None))
                }
            }
            b'^' if self.extended || fresh => Some(Token::Check(Place::Start)),
            b'$' if self.extended || self.at_tail() => Some(Token::Check(Place::Finish)),
            b'+' if self.extended => Some(Token::Repeat(1, None)),
            b'?' if self.extended => Some(Token::Repeat(0, Some(1))),
            b'{' if self.extended => self.braces(),
            b'(' if self.extended => Some(Token::Open),
            b')' if self.extended => Some(Token::Close),
            b'|' if self.extended => Some(Token::Bar),
            _ => Some(Token::Char(sign)),
        }
    }

    /// `$` в BRE — конец текста только на конце выражения, группы или варианта.
    fn at_tail(&self) -> bool {
        self.peek(0).is_none() || (self.is(0, b'\\') && (self.is(1, b')') || self.is(1, b'|')))
    }

    fn escaped(&mut self) -> Option<Token> {
        let sign = self.peek(0)?;
        self.at += 1;
        if sign >= 128 {
            return Some(Token::Char(sign));
        }
        let class = |lexer: &mut Lexer, class: Class, negative: bool| -> Option<Token> {
            lexer.sets.push(Set {
                negative,
                items: vec![Item::Class(class)],
            });
            Some(Token::Set(lexer.sets.len() - 1))
        };
        match sign as u8 {
            b'w' => class(self, Class::Word, false),
            b'W' => class(self, Class::Word, true),
            b's' => class(self, Class::Space, false),
            b'S' => class(self, Class::Space, true),
            b'<' => Some(Token::Check(Place::WordStart)),
            b'>' => Some(Token::Check(Place::WordEnd)),
            b'b' => Some(Token::Check(Place::WordEdge)),
            b'B' => Some(Token::Check(Place::WordInside)),
            b'`' => Some(Token::Check(Place::Start)),
            b'\'' => Some(Token::Check(Place::Finish)),
            // Обратная ссылка: линейным поиском её не выразить.
            b'1'..=b'9' => None,
            b'(' if !self.extended => Some(Token::Open),
            b')' if !self.extended => Some(Token::Close),
            b'|' if !self.extended => Some(Token::Bar),
            b'{' if !self.extended => self.braces(),
            b'+' if !self.extended => Some(Token::Repeat(1, None)),
            b'?' if !self.extended => Some(Token::Repeat(0, Some(1))),
            _ => Some(Token::Char(sign)),
        }
    }

    fn number(&mut self) -> Option<Option<usize>> {
        let mut value = None;
        while let Some(sign) = self.peek(0) {
            if !(b'0' as u32..=b'9' as u32).contains(&sign) {
                break;
            }
            let next = value.unwrap_or(0usize) * 10 + (sign - b'0' as u32) as usize;
            if next > MAX_REPEAT {
                return None;
            }
            value = Some(next);
            self.at += 1;
        }
        Some(value)
    }

    fn braces(&mut self) -> Option<Token> {
        let low = self.number()?;
        let mut high = low;
        if self.is(0, b',') {
            self.at += 1;
            high = self.number()?;
            if low.is_none() && high.is_none() {
                return None;
            }
        } else if low.is_none() {
            return None;
        }
        if !self.extended {
            if !self.is(0, b'\\') {
                return None;
            }
            self.at += 1;
        }
        if !self.is(0, b'}') {
            return None;
        }
        self.at += 1;
        let low = low.unwrap_or(0);
        if matches!(high, Some(high) if high < low) {
            return None;
        }
        Some(Token::Repeat(low, high))
    }

    fn set(&mut self) -> Option<Token> {
        let negative = self.is(0, b'^');
        if negative {
            self.at += 1;
        }
        let mut items = Vec::new();
        let mut first = true;
        loop {
            let sign = self.peek(0)?;
            if sign == b']' as u32 && !first {
                self.at += 1;
                break;
            }
            first = false;
            if sign == b'[' as u32 && self.is(1, b':') {
                items.push(Item::Class(self.class()?));
                continue;
            }
            let low = self.element()?;
            if self.is(0, b'-') && self.peek(1).is_some() && !self.is(1, b']') {
                self.at += 1;
                let high = self.element()?;
                if high < low {
                    return None;
                }
                items.push(Item::Range(low, high));
            } else {
                items.push(Item::Range(low, low));
            }
        }
        self.sets.push(Set { negative, items });
        Some(Token::Set(self.sets.len() - 1))
    }

    /// Один знак внутри `[…]`, в том числе как `[.x.]` и `[=x=]`.
    fn element(&mut self) -> Option<u32> {
        let sign = self.peek(0)?;
        self.at += 1;
        if sign == b'[' as u32 && (self.is(0, b'.') || self.is(0, b'=')) {
            let kind = self.peek(0)?;
            let value = self.peek(1)?;
            if self.peek(2)? != kind || !self.is(3, b']') {
                return None;
            }
            self.at += 4;
            return Some(value);
        }
        Some(sign)
    }

    fn class(&mut self) -> Option<Class> {
        self.at += 2;
        let mut name = String::new();
        while !self.is(0, b':') {
            name.push(char::from_u32(self.peek(0)?)?);
            self.at += 1;
            if name.len() > 16 {
                return None;
            }
        }
        if !self.is(1, b']') {
            return None;
        }
        self.at += 2;
        match name.as_str() {
            "alpha" => Some(Class::Alpha),
            "digit" => Some(Class::Digit),
            "alnum" => Some(Class::Alnum),
            "upper" => Some(Class::Upper),
            "lower" => Some(Class::Lower),
            "space" => Some(Class::Space),
            "blank" => Some(Class::Blank),
            "punct" => Some(Class::Punct),
            "print" => Some(Class::Print),
            "graph" => Some(Class::Graph),
            "cntrl" => Some(Class::Control),
            "xdigit" => Some(Class::Hex),
            _ => None,
        }
    }
}

/// Разобранная часть выражения.
struct Piece {
    node: Node,
    /// Сколько шагов она займёт в программе.
    size: usize,
    /// Знаков она не съедает: повторять такую часть больше раза незачем.
    void: bool,
}

struct Parser {
    lexer: Lexer,
    token: Token,
    groups: usize,
}

impl Parser {
    fn step(&mut self) -> Result<(), Trouble> {
        self.token = self.lexer.next().ok_or(Trouble::Invalid)?;
        Ok(())
    }

    fn either(&mut self, depth: usize) -> Result<Piece, Trouble> {
        if depth > MAX_DEPTH {
            return Err(Trouble::TooBig);
        }
        let first = self.row(depth)?;
        if !matches!(self.token, Token::Bar) {
            return Ok(first);
        }
        let mut size = first.size;
        let mut void = first.void;
        let mut variants = vec![first.node];
        while matches!(self.token, Token::Bar) {
            self.step()?;
            let next = self.row(depth)?;
            size = size.saturating_add(next.size + 2);
            void = void && next.void;
            variants.push(next.node);
        }
        sized(Node::Either(variants), size, void)
    }

    fn row(&mut self, depth: usize) -> Result<Piece, Trouble> {
        let mut parts = Vec::new();
        let mut size = 0usize;
        let mut void = true;
        loop {
            match self.token {
                Token::End | Token::Bar => break,
                Token::Close => {
                    if depth > 0 {
                        break;
                    }
                    if !self.lexer.extended {
                        return Err(Trouble::Invalid);
                    }
                }
                _ => {}
            }
            let part = self.part(depth)?;
            size = size.saturating_add(part.size);
            void = void && part.void;
            parts.push(part.node);
        }
        if parts.is_empty() {
            return sized(Node::Empty, 0, true);
        }
        sized(Node::Row(parts), size, void)
    }

    fn part(&mut self, depth: usize) -> Result<Piece, Trouble> {
        let mut void = false;
        let mut size = 1;
        let node = match self.token.clone() {
            Token::Char(sign) => Node::Char(sign),
            // Лишняя закрывающая скобка — обычный знак.
            Token::Close => Node::Char(b')' as u32),
            Token::Any => Node::Any,
            Token::Set(index) => Node::Set(index),
            Token::Check(place) => {
                // Повторять проверку места нельзя: `^*` — ошибка.
                self.step()?;
                return sized(Node::Check(place), 1, true);
            }
            Token::Open => {
                self.groups += 1;
                let number = self.groups;
                self.step()?;
                let inner = self.either(depth + 1)?;
                if !matches!(self.token, Token::Close) {
                    return Err(Trouble::Invalid);
                }
                void = inner.void;
                size = inner.size + if number == 1 { 2 } else { 0 };
                Node::Group(Box::new(inner.node), number)
            }
            Token::Repeat(_, _) => {
                if self.lexer.extended {
                    return Err(Trouble::Invalid);
                }
                Node::Char(b'*' as u32)
            }
            Token::Bar | Token::End => return Err(Trouble::Invalid),
        };
        let mut piece = sized(node, size, void)?;
        self.step()?;
        while let Token::Repeat(low, high) = self.token {
            piece = repeated(piece, low, high)?;
            self.step()?;
        }
        Ok(piece)
    }
}

/// Размер проверяется при разборе: до построения программы предел уже известен.
fn sized(node: Node, size: usize, void: bool) -> Result<Piece, Trouble> {
    if size >= MAX_PROGRAM {
        return Err(Trouble::TooBig);
    }
    Ok(Piece { node, size, void })
}

/// Повторить часть. Повторы, которые ничего не добавляют, сворачиваются: иначе
/// `(){32767}{32767}{32767}` — это триллионы пустых проходов.
fn repeated(piece: Piece, low: usize, high: Option<usize>) -> Result<Piece, Trouble> {
    if high == Some(0) {
        return sized(Node::Empty, 0, true);
    }
    if low == 1 && high == Some(1) || low > 0 && piece.void {
        return Ok(piece);
    }
    let void = piece.void;
    let mut low = low;
    let mut high = if void { Some(1) } else { high };
    let mut node = piece.node;
    let mut size = piece.size;
    if is_mark(low, high) {
        // `a+?*` — один повтор `a*`.
        match node {
            Node::Repeat(inner, inner_low, inner_high) if is_mark(inner_low, inner_high) => {
                size = match inner_high {
                    Some(_) => size - 1,
                    None => (size - 2) / (inner_low + 1),
                };
                low *= inner_low;
                high = if inner_high.is_none() { None } else { high };
                node = *inner;
            }
            other => node = other,
        }
    }
    let extra = match high {
        Some(high) => (size + 1).saturating_mul(high - low),
        None => size + 2,
    };
    let size = size.saturating_mul(low).saturating_add(extra);
    sized(Node::Repeat(Box::new(node), low, high), size, void)
}

/// Повтор знаком: `*`, `+` или `?`.
fn is_mark(low: usize, high: Option<usize>) -> bool {
    low <= 1 && matches!(high, None | Some(1))
}

fn emit(node: &Node, steps: &mut Vec<Step>) {
    match node {
        Node::Empty => {}
        Node::Char(sign) => steps.push(Step::Char(*sign)),
        Node::Any => steps.push(Step::Any),
        Node::Set(index) => steps.push(Step::Set(*index)),
        Node::Check(place) => steps.push(Step::Check(*place)),
        Node::Group(inner, number) => {
            if *number == 1 {
                steps.push(Step::Save(0));
            }
            emit(inner, steps);
            if *number == 1 {
                steps.push(Step::Save(1));
            }
        }
        Node::Row(parts) => {
            for part in parts.iter() {
                emit(part, steps);
            }
        }
        Node::Either(variants) => {
            let mut exits = Vec::new();
            for index in 0..variants.len() {
                if index + 1 < variants.len() {
                    let split = steps.len();
                    steps.push(Step::Split(split + 1, 0));
                    emit(&variants[index], steps);
                    exits.push(steps.len());
                    steps.push(Step::Jump(0));
                    steps[split] = Step::Split(split + 1, steps.len());
                } else {
                    emit(&variants[index], steps);
                }
            }
            for exit in exits.iter() {
                steps[*exit] = Step::Jump(steps.len());
            }
        }
        Node::Repeat(inner, low, high) => {
            for _ in 0..*low {
                emit(inner, steps);
            }
            match high {
                None => {
                    let split = steps.len();
                    steps.push(Step::Split(split + 1, 0));
                    emit(inner, steps);
                    steps.push(Step::Jump(split));
                    steps[split] = Step::Split(split + 1, steps.len());
                }
                Some(high) => {
                    let mut splits = Vec::new();
                    for _ in *low..*high {
                        splits.push(steps.len());
                        steps.push(Step::Split(steps.len() + 1, 0));
                        emit(inner, steps);
                    }
                    for split in splits.iter() {
                        steps[*split] = Step::Split(*split + 1, steps.len());
                    }
                }
            }
        }
    }
}

fn in_class(class: Class, sign: u32) -> bool {
    if sign >= 128 {
        let sign = match char::from_u32(sign) {
            Some(sign) => sign,
            None => return false,
        };
        return match class {
            Class::Alpha => sign.is_alphabetic(),
            Class::Alnum | Class::Word => sign.is_alphanumeric(),
            Class::Upper => sign.is_uppercase(),
            Class::Lower => sign.is_lowercase(),
            Class::Space => sign.is_whitespace() && sign != '\u{a0}',
            Class::Blank => sign.is_whitespace() && sign != '\u{a0}' && sign != '\u{85}',
            Class::Punct => !sign.is_alphanumeric() && !sign.is_whitespace() && !sign.is_control(),
            Class::Print => !sign.is_control(),
            Class::Graph => !sign.is_control() && !sign.is_whitespace(),
            Class::Control => sign.is_control(),
            Class::Digit | Class::Hex => false,
        };
    }
    let byte = sign as u8;
    match class {
        Class::Alpha => byte.is_ascii_alphabetic(),
        Class::Digit => byte.is_ascii_digit(),
        Class::Alnum => byte.is_ascii_alphanumeric(),
        Class::Upper => byte.is_ascii_uppercase(),
        Class::Lower => byte.is_ascii_lowercase(),
        Class::Space => byte == b' ' || (9..=13).contains(&byte),
        Class::Blank => byte == b' ' || byte == b'\t',
        Class::Punct => byte.is_ascii_punctuation(),
        Class::Print => (32..127).contains(&byte),
        Class::Graph => (33..127).contains(&byte),
        Class::Control => byte < 32 || byte == 127,
        Class::Hex => byte.is_ascii_hexdigit(),
        Class::Word => byte.is_ascii_alphanumeric() || byte == b'_',
    }
}

fn fold(sign: u32) -> u32 {
    match char::from_u32(sign) {
        Some(sign) => {
            let mut lower = sign.to_lowercase();
            match (lower.next(), lower.next()) {
                (Some(low), None) => low as u32,
                _ => sign as u32,
            }
        }
        None => sign,
    }
}

fn unfold(sign: u32) -> u32 {
    match char::from_u32(sign) {
        Some(sign) => {
            let mut upper = sign.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(high), None) => high as u32,
                _ => sign as u32,
            }
        }
        None => sign,
    }
}

impl Set {
    fn has(&self, sign: u32) -> bool {
        for item in self.items.iter() {
            let hit = match item {
                Item::Range(low, high) => *low <= sign && sign <= *high,
                Item::Class(class) => in_class(*class, sign),
            };
            if hit {
                return true;
            }
        }
        false
    }
}

/// Одна ветка поиска: где начался текст и границы первой группы.
#[derive(Clone, Copy, Debug)]
struct Thread {
    pc: usize,
    start: usize,
    group: [usize; 2],
}

const NOWHERE: usize = usize::MAX;

impl Regex {
    pub fn new(pattern: &[u8], options: Options) -> Result<Regex, Trouble> {
        Regex::with_locale(pattern, options, utf8_locale())
    }

    pub fn with_locale(pattern: &[u8], options: Options, utf8: bool) -> Result<Regex, Trouble> {
        let mut signs = Vec::new();
        let mut at = 0;
        while let Some((sign, size)) = sign_at(pattern, at, utf8) {
            signs.push(sign);
            at += size;
        }
        let lexer = Lexer {
            signs,
            at: 0,
            extended: options.extended,
            sets: Vec::new(),
            fresh: true,
        };
        let mut parser = Parser {
            lexer,
            token: Token::End,
            groups: 0,
        };
        parser.step()?;
        let piece = parser.either(0)?;
        if !matches!(parser.token, Token::End) {
            return Err(Trouble::Invalid);
        }
        let mut steps = Vec::new();
        emit(&piece.node, &mut steps);
        steps.push(Step::Match);
        Ok(Regex {
            steps,
            sets: parser.lexer.sets,
            ignore_case: options.ignore_case,
            utf8,
        })
    }

    /// Размер программы: от него зависит время поиска на каждый знак текста.
    pub fn len(&self) -> usize {
        self.steps.len()
    }

    pub fn is_match(&self, text: &[u8], meter: &mut Meter) -> bool {
        self.find(text, meter).is_some()
    }

    fn accepts(&self, step: Step, sign: u32) -> bool {
        match step {
            Step::Char(wanted) => {
                wanted == sign || (self.ignore_case && fold(wanted) == fold(sign))
            }
            // Нулевой байт и обломок UTF-8 под точку не подходят.
            Step::Any => sign != 0 && (sign < BAD_BYTE || !self.utf8),
            Step::Set(index) => {
                if sign >= BAD_BYTE && self.utf8 {
                    return false;
                }
                let set = &self.sets[index];
                let hit = set.has(sign)
                    || (self.ignore_case && (set.has(fold(sign)) || set.has(unfold(sign))));
                hit != set.negative
            }
            _ => false,
        }
    }

    /// Самое левое и самое длинное совпадение. После срока ответ — «не найдено».
    pub fn find(&self, text: &[u8], meter: &mut Meter) -> Option<Found> {
        let mut seen = vec![NOWHERE; self.steps.len()];
        let mut work = self.steps.len() / 8;
        let mut current: Vec<Thread> = Vec::new();
        let mut next: Vec<Thread> = Vec::new();
        let mut stack: Vec<Thread> = Vec::new();
        let mut best: Option<Thread> = None;
        let mut best_end = 0;
        let mut here = Here {
            at: 0,
            before: None,
            after: None,
        };
        loop {
            let (after, used) = match sign_at(text, here.at, self.utf8) {
                Some((sign, used)) => (Some(sign), used),
                None => (None, 0),
            };
            here.after = after;
            // Ветки расставляются по важности: раньше начало — важнее.
            next.clear();
            for thread in current.iter() {
                stack.push(*thread);
                work += self.follow(here, &mut stack, &mut seen, &mut next);
            }
            if best.is_none() {
                stack.push(Thread {
                    pc: 0,
                    start: here.at,
                    group: [NOWHERE, NOWHERE],
                });
                work += self.follow(here, &mut stack, &mut seen, &mut next);
            }
            if meter.spend(work + next.len() + 1) {
                return None;
            }
            work = 0;
            current.clear();
            for thread in next.iter() {
                if let Some(best) = &best {
                    if thread.start > best.start {
                        continue;
                    }
                }
                if matches!(self.steps[thread.pc], Step::Match) {
                    let better = match &best {
                        Some(best) => thread.start < best.start || here.at > best_end,
                        None => true,
                    };
                    if better {
                        best = Some(*thread);
                        best_end = here.at;
                    }
                    continue;
                }
                if let Some(sign) = after {
                    if self.accepts(self.steps[thread.pc], sign) {
                        current.push(Thread {
                            pc: thread.pc + 1,
                            ..*thread
                        });
                    }
                }
            }
            if after.is_none() || (current.is_empty() && best.is_some()) {
                break;
            }
            here.before = after;
            here.at += used;
        }
        let best = best?;
        let group = if best.group[0] == NOWHERE || best.group[1] == NOWHERE {
            None
        } else {
            Some((best.group[0], best.group[1]))
        };
        Some(Found {
            start: best.start,
            end: best_end,
            group,
        })
    }

    /// Дойти от веток из `stack` до шагов, которым нужен следующий знак. Возвращает
    /// число пройденных шагов.
    fn follow(
        &self,
        here: Here,
        stack: &mut Vec<Thread>,
        seen: &mut [usize],
        out: &mut Vec<Thread>,
    ) -> usize {
        let mut work = 0;
        while let Some(mut thread) = stack.pop() {
            work += 1;
            if seen[thread.pc] == here.at {
                continue;
            }
            seen[thread.pc] = here.at;
            match self.steps[thread.pc] {
                Step::Jump(target) => {
                    thread.pc = target;
                    stack.push(thread);
                }
                Step::Split(first, second) => {
                    stack.push(Thread {
                        pc: second,
                        ..thread
                    });
                    stack.push(Thread {
                        pc: first,
                        ..thread
                    });
                }
                Step::Save(slot) => {
                    thread.group[slot] = here.at;
                    if slot == 0 {
                        thread.group[1] = NOWHERE;
                    }
                    thread.pc += 1;
                    stack.push(thread);
                }
                Step::Check(place) => {
                    if holds(place, here) {
                        thread.pc += 1;
                        stack.push(thread);
                    }
                }
                _ => out.push(thread),
            }
        }
        work
    }
}

/// Место между двумя знаками текста.
#[derive(Clone, Copy)]
struct Here {
    /// Сколько байт пройдено.
    at: usize,
    before: Option<u32>,
    after: Option<u32>,
}

fn holds(place: Place, here: Here) -> bool {
    let is_word = |sign: Option<u32>| match sign {
        Some(sign) => in_class(Class::Word, sign),
        None => false,
    };
    let before = is_word(here.before);
    let after = is_word(here.after);
    match place {
        Place::Start => here.before.is_none(),
        Place::Finish => here.after.is_none(),
        Place::WordStart => !before && after,
        Place::WordEnd => before && !after,
        Place::WordEdge => before != after,
        Place::WordInside => before == after,
    }
}
