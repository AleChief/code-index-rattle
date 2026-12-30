//! Разбор Swift: один проход по токенам со стеком скобок. Объявления начинаются с
//! ключевых слов, вызов — имя перед `(`, `[` либо замыканием `{`.

pub mod lexer;
mod types;

use crate::outline::{Outline, SKIPPED, Span, outline};
use crate::text::{CallSpan, NONE, finish_calls, is_plain_name, owner_name, slice, truncate_200};
use crate::tokens::{
    AND_AND, ARROW, COALESCE, Comment, ELLIPSIS, Kind, OPERATOR, Token, match_brackets, token,
};
use ci_base::lines::LineIndex;
use ci_base::types::{
    ParseResult, ParsedClass, ParsedFunction, ParsedImport, ParsedVariable, node_hash,
};
use lexer::{
    ACTOR, AS, CASE, CLASS, CONTEXTUAL, CONTROL, DEFAULT, DEINIT, DIRECTIVE, EFFECT, ELSE, ENUM,
    EXTENSION, FUNC, IMPORT, IN, INIT, IS, KEYWORD, LET, LITERAL, Lexed, MACRO, MODIFIER,
    PRECEDENCE, SELF, SUBSCRIPT, TRY, WHERE,
};
use types::{angle_end, bases, clause_end, parameters, type_end};

/// Функция либо класс; границы — номера токенов, конец не входит.
#[derive(Debug, Clone, Default, PartialEq)]
struct Item {
    is_class: bool,
    start: usize,
    end: usize,
    /// Границы имени в байтах.
    name: (usize, usize),
    body: usize,
    body_end: usize,
    /// Параметры через запятую либо базовые типы.
    list: Vec<(usize, usize)>,
    return_type: (usize, usize),
}

/// Содержимое скобок.
#[derive(Debug, Clone, Copy)]
struct Frame {
    end: usize,
    shape: Shape,
    /// Внутри вызова, значения переменной, функции либо класса.
    nested: bool,
    /// Идёт условие `if`, `while`, `for`…: `{` на этом уровне — блок.
    header: Header,
    /// `{` с этим номером — тело свойства, а не замыкание.
    block: usize,
    /// До этого токена идёт объявление переменной.
    property: usize,
    /// До этого токена идёт образец `case let …`.
    pattern: usize,
    /// До этого токена идёт метка `case …:`.
    label: usize,
    /// Открытые `a ? b` без своего `:`.
    ternaries: usize,
    /// Начало условия последнего `a ? b : c`.
    condition: usize,
    /// Последнее `:` из `a ? b : c`.
    colon: usize,
}

/// Условие, после которого `{` — блок.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Header {
    No,
    /// `if`, `while`, `for`, `catch`.
    Block,
    /// Блок будет только после `else`.
    Guard,
    Switch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Statements,
    /// Тело функции либо замыкания: узел `statements` отдельный.
    Body,
    Members,
    EnumMembers,
    Accessors,
    /// `(…)`, `[…]`.
    List,
}

/// Список типов `<…>`.
#[derive(Debug, Clone, Copy)]
struct Angles {
    close: usize,
    open: usize,
    typed: Typed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Typed {
    No,
    /// `Foo<Int>`.
    Single,
    /// `!Foo<Int>`, `1 + Foo<Int>`: начало выражения — левее типа.
    Signed,
    /// `Foo<Int> { … }`.
    Closed,
    /// `Foo<Int, Bar>`: оригинал выбирает между типом и двумя сравнениями.
    Several,
}

struct Call {
    name: usize,
    /// Имя вместе с `!`: `foo!(1)`.
    end: usize,
    chain: usize,
}

struct Variable {
    start: usize,
    name: (usize, usize),
    value: (usize, usize),
}

struct Import {
    start: usize,
    path: (usize, usize),
}

#[derive(Default)]
struct Found {
    items: Vec<Item>,
    calls: Vec<Call>,
    variables: Vec<Variable>,
    imports: Vec<Import>,
}

pub struct Unit {
    tokens: Vec<Token>,
    breaks: Vec<bool>,
    pairs: Vec<usize>,
    /// Токен — `>`, который закрывает список типов.
    closers: Vec<bool>,
    /// Скобка с новой строки продолжает путь на прошлой: `a.b` и `(…)`.
    joined: Vec<bool>,
}

impl Unit {
    fn word(&self, i: usize) -> u8 {
        if i < self.tokens.len() && self.tokens[i].kind == Kind::Word {
            self.tokens[i].code
        } else {
            255
        }
    }

    fn punct(&self, i: usize) -> u8 {
        if i < self.tokens.len() && self.tokens[i].kind == Kind::Punct {
            self.tokens[i].code
        } else {
            0
        }
    }

    /// Имя: обычное либо слово, которое бывает и модификатором.
    fn is_name(&self, i: usize) -> bool {
        matches!(self.word(i), 0 | CONTEXTUAL | ACTOR)
    }

    fn close_of(&self, i: usize) -> usize {
        if i < self.pairs.len() && self.pairs[i] != NONE && self.pairs[i] > i {
            self.pairs[i]
        } else {
            NONE
        }
    }

    fn open_of(&self, i: usize) -> usize {
        if i < self.pairs.len() && self.pairs[i] != NONE && self.pairs[i] < i {
            self.pairs[i]
        } else {
            NONE
        }
    }

    /// Между токенами `i - 1` и `i` нет пробелов.
    fn adjoins(&self, i: usize) -> bool {
        i > 0 && i < self.tokens.len() && self.tokens[i - 1].end == self.tokens[i].start
    }

    /// Дальше слово на той же строке: `private(set) var`.
    fn is_word_ahead(&self, i: usize) -> bool {
        self.word(i) != 255 && !self.breaks[i]
    }

    /// Пропустить скобки, если они здесь открываются.
    fn after(&self, i: usize) -> usize {
        let close = self.close_of(i);
        if close == NONE { i + 1 } else { close + 1 }
    }

    /// Слово — само по себе выражение; `init(…)` — вызов.
    fn is_operand(&self, i: usize) -> bool {
        matches!(self.word(i), 0 | SELF | LITERAL | CONTEXTUAL | ACTOR | INIT)
    }

    /// Начало пути из одних имён `a.b.c`, который кончается на токене, либо NONE.
    fn path_start(&self, last: usize) -> usize {
        let mut i = last;
        if self.word(i) == SELF && i > 1 && self.punct(i - 1) == b'.' {
            i -= 2;
        }
        while i > 1 && self.is_name(i) && self.punct(i - 1) == b'.' {
            if !self.is_name(i - 2) && !self.closers[i - 2] {
                // `= .a.b`
                let leading = i < last && !self.ends_value(i - 2) && self.punct(i - 2) != b'\\';
                return if leading { i - 1 } else { NONE };
            }
            i -= 2;
        }
        if i < last && (self.is_name(i) || self.closers[i]) {
            i
        } else {
            NONE
        }
    }

    /// `<` для закрывающей `>` на `close`.
    fn angle_open(&self, close: usize) -> usize {
        let mut depth = 1;
        let mut i = close;
        while i > 0 && depth > 0 && close - i < 256 {
            i -= 1;
            if self.closers[i] {
                depth += 1;
            } else if self.punct(i) == b'<' {
                depth -= 1;
            }
        }
        i
    }

    /// Скобку на строке после пути `a.b` оригинал иногда считает продолжением,
    /// `a.b(…)`: если оператор первый в своём блоке либо в нём одна арифметика.
    fn is_joined(&self, open: usize) -> bool {
        let last = open - 1;
        let start = self.path_start(last);
        if start == NONE {
            return false;
        }
        let before = if start > 0 { self.punct(start - 1) } else { 0 };
        if start > 0 && matches!(self.word(start - 1), AS | IS | CASE) {
            return false;
        }
        let mut pure = self.punct(start) != b'.';
        let mut chosen = false;
        let mut i = if self.closers[start] {
            self.angle_open(start)
        } else {
            start
        };
        let mut steps = 0;
        while i > 0 && steps < 256 {
            steps += 1;
            let opened = matches!(self.punct(i - 1), b'{' | b':') || self.word(i - 1) == IN;
            if !opened && self.is_new_statement(i) {
                return pure && (before != b':' || chosen);
            }
            i -= 1;
            let code = self.punct(i);
            match code {
                b')' | b']' | b'}' => {
                    let from = self.open_of(i);
                    if from == NONE || from > i {
                        return false;
                    }
                    i = from;
                }
                b'>' if self.closers[i] => i = self.angle_open(i),
                b'{' | b'(' | b'[' => return before != b':' || chosen,
                b';' | DIRECTIVE => return pure && (before != b':' || chosen),
                b'?' if !self.adjoins(i) => {
                    chosen = true;
                    pure = false;
                }
                b'.' | b'+' | b'-' | b'*' | b'/' | b'%' | b'&' | b'!' | b'?' => {}
                255 | 0 => {
                    if matches!(self.word(i), CASE | DEFAULT) {
                        return false;
                    }
                    let known = self.word(i) == 255 || self.is_operand(i);
                    pure = pure && known;
                }
                _ => pure = false,
            }
        }
        i == 0 && (before != b':' || chosen)
    }

    /// `a as? B ?? .c(1)`: два знака вопроса оригинал относит к типу, `B??.c(1)`.
    /// Позиция `as` для точки `dot` либо NONE.
    fn cast_before(&self, dot: usize) -> usize {
        if dot < 4 || self.punct(dot - 1) != COALESCE {
            return NONE;
        }
        let mut i = dot - 1;
        let mut steps = 0;
        while i > 1 && steps < 64 {
            i -= 1;
            steps += 1;
            match self.punct(i) {
                b')' | b']' => {
                    let open = self.open_of(i);
                    if open == NONE || open == 0 {
                        return NONE;
                    }
                    i = open;
                }
                b'.' | b'<' | b'>' | b',' | b'&' => {}
                b'?' | b'!' if i > 1 && self.word(i - 1) == AS => return i - 1,
                255 | 0 if matches!(self.word(i), AS | IS) => return i,
                _ if self.is_name(i) => {}
                _ => return NONE,
            }
        }
        NONE
    }

    /// Кончается ли на токене выражение.
    fn ends_value(&self, i: usize) -> bool {
        if i >= self.tokens.len() {
            return false;
        }
        match self.tokens[i].kind {
            Kind::Word => self.is_operand(i),
            Kind::Number | Kind::Str => true,
            Kind::Punct => {
                let code = self.tokens[i].code;
                let postfix = (code == b'?' || code == b'!')
                    && i > 0
                    && self.adjoins(i)
                    && self.ends_value_simple(i - 1);
                // `var a: T??` в конце строки.
                let optional = code == COALESCE && self.adjoins(i) && !self.adjoins(i + 1);
                optional
                    || matches!(code, b')' | b']' | b'}' | ELLIPSIS)
                    || (code == b'>' && self.closers[i])
                    || postfix
            }
            Kind::Other => false,
        }
    }

    fn ends_value_simple(&self, i: usize) -> bool {
        match self.tokens[i].kind {
            Kind::Word => self.is_operand(i),
            Kind::Number | Kind::Str => true,
            Kind::Punct => matches!(self.tokens[i].code, b')' | b']' | b'}' | b'?' | b'!' | b'>'),
            Kind::Other => false,
        }
    }

    /// Перед токеном `i` кончился прошлый оператор.
    fn is_fresh(&self, i: usize) -> bool {
        self.is_new_statement(i) && self.ends_value(i - 1)
    }

    /// С токена `i` на новой строке начинается новый оператор.
    fn is_new_statement(&self, i: usize) -> bool {
        if i >= self.tokens.len() || self.punct(i) == b';' || self.punct(i) == DIRECTIVE {
            return true;
        }
        if !self.breaks[i] {
            return false;
        }
        let continues = match self.punct(i) {
            ARROW | b'.' | AND_AND | COALESCE | OPERATOR | b'=' | b'?' | b':' | b'{' | b',' => true,
            b'+' | b'-' | b'&' | b'*' | b'/' | b'%' | b'<' | b'>' | b'|' | b'^' => {
                !self.adjoins(i + 1)
            }
            b'(' => self.joined[i],
            _ => matches!(self.word(i), EFFECT | DEFAULT | WHERE | ELSE | AS | IS | IN),
        };
        !continues
    }
}

/// `try a.b().c()` оригинал читает как `(try a.b()).c()`: выражение, которое
/// начинается с токена `start`, после первого вызова начинается с `try`.
fn attempt(unit: &Unit, start: usize) -> usize {
    if start > 0 && unit.word(start - 1) == TRY {
        return start - 1;
    }
    let marked = start > 1
        && matches!(unit.punct(start - 1), b'!' | b'?')
        && unit.adjoins(start - 1)
        && unit.word(start - 2) == TRY;
    if marked { start - 2 } else { start }
}

struct Parser {
    frames: Vec<Frame>,
    /// Начало выражения, которое кончается на каждом из пройденных токенов.
    chains: Vec<usize>,
    /// Выражение — тип с `<…>` либо имя сразу после него: `Foo<Int>.bar(1)`
    /// оригинал вызовом не считает.
    typed: Vec<Typed>,
    /// Открытые `<…>`.
    angles: Vec<Angles>,
    found: Found,
}

fn frame(shape: Shape, end: usize, nested: bool) -> Frame {
    Frame {
        end,
        shape,
        nested,
        header: Header::No,
        block: NONE,
        property: 0,
        pattern: 0,
        label: 0,
        ternaries: 0,
        condition: NONE,
        colon: NONE,
    }
}

impl Parser {
    fn top(&mut self) -> &mut Frame {
        if self.frames.is_empty() {
            self.frames.push(frame(Shape::Statements, NONE, false));
        }
        let last = self.frames.len() - 1;
        &mut self.frames[last]
    }

    fn link(&mut self, chain: usize, typed: Typed) {
        self.chains.push(chain);
        self.typed.push(typed);
    }

    /// Токены до `to` — заголовок объявления.
    fn skip(&mut self, to: usize) {
        while self.chains.len() < to {
            self.link(self.chains.len(), Typed::No);
        }
    }

    fn step(&mut self, unit: &Unit, source: &str, i: usize) -> usize {
        while self.frames.len() > 1 && self.top().end <= i {
            let _ = self.frames.pop();
        }
        let closes = matches!(unit.punct(i), b')' | b']' | b'}');
        if !closes && unit.is_new_statement(i) && (i == 0 || unit.ends_value(i - 1)) {
            self.top().header = Header::No;
            self.top().ternaries = 0;
        }
        let word = unit.word(i);
        if word != 255 {
            return self.word(unit, source, i, word);
        }
        match unit.punct(i) {
            b'(' | b'[' => self.list(unit, source, i),
            b'{' => self.brace(unit, source, i),
            b')' | b']' | b'}' => {
                let open = unit.open_of(i);
                let mut chain = if open == NONE { i } else { self.chains[open] };
                if open != NONE && chain != open && self.typed[open - 1] == Typed::No {
                    chain = attempt(unit, chain);
                }
                let divided = unit.punct(i) == b'}'
                    && unit.punct(chain) == b'.'
                    && chain > 0
                    && unit.closers[chain - 1];
                if divided && !has_braced_call(unit, i + 1) {
                    // Дальше оригинал снова видит одно выражение с типом.
                    chain = self.chains[chain - 1];
                }
                // `A<B> { … }`.
                let closed = unit.punct(i) == b'}'
                    && open != NONE
                    && open > 0
                    && unit.closers[open - 1]
                    && self.typed[open - 1] == Typed::Single;
                self.link(chain, if closed { Typed::Closed } else { Typed::No });
            }
            b'.' => {
                // `a ... .b(1)`: точка после `...` начинает новое выражение.
                let based = i > 0 && unit.ends_value(i - 1) && unit.punct(i - 1) != ELLIPSIS;
                let cast = unit.cast_before(i);
                // `let a = A<B>.c(1).d(2) { … }`: оригинал делит значение на тип
                // `A<B>` и выражение `.c(1).d(2) { … }`.
                let divided = based
                    && unit.closers[i - 1]
                    && self.typed[i - 1] == Typed::Single
                    && has_braced_call(unit, i)
                    && self.top().header == Header::No
                    && is_initial(unit, self.chains[i - 1]);
                let (chain, typed) = if divided {
                    (i, Typed::No)
                } else if cast != NONE {
                    (self.chains[cast - 1], Typed::No)
                } else if based {
                    // `A<B>.c(1)`, но не `A<B>.c.d(1)`.
                    let direct = matches!(unit.punct(i - 1), b'>' | b'?' | b'!')
                        || self.typed[i - 1] == Typed::Closed;
                    let typed = if direct { self.typed[i - 1] } else { Typed::No };
                    (self.chains[i - 1], typed)
                } else if i > 0 && unit.punct(i - 1) == DIRECTIVE {
                    // `#if os(iOS)` перед `.a(1)`: выражение начинается со
                    // строки директивы.
                    (i - 1, Typed::No)
                } else {
                    // `-.a(1)`: выражение начинается со знака.
                    let signed = i > 0
                        && matches!(unit.punct(i - 1), b'-' | b'!' | b'~' | b'&' | b'+')
                        && unit.adjoins(i)
                        && !(i > 1 && unit.ends_value(i - 2) && !unit.is_new_statement(i - 1));
                    (if signed { i - 1 } else { self.origin(unit, i) }, Typed::No)
                };
                self.link(chain, typed);
            }
            b'?' | b'!' if unit.adjoins(i) && unit.ends_value(i - 1) => {
                self.link(self.chains[i - 1], self.typed[i - 1]);
            }
            b'<' if unit.adjoins(i) && unit.is_name(i - 1) => {
                let end = angle_end(unit, i);
                if end != NONE {
                    self.angles.push(Angles {
                        close: end - 1,
                        open: i,
                        typed: if is_unmistakable(unit, source, i, end) {
                            Typed::No
                        } else if is_single(unit, i, end) {
                            Typed::Single
                        } else {
                            Typed::Several
                        },
                    });
                }
                self.link(i, Typed::No);
            }
            b'>' => self.angle(unit, i),
            _ => {
                let number =
                    unit.tokens[i].kind == Kind::Number && i > 0 && unit.punct(i - 1) == b'.';
                let tail = unit.tokens[i].kind == Kind::Str
                    && i > 0
                    && unit.punct(i - 1) == b')'
                    && unit.adjoins(i);
                let chain = if number || tail {
                    self.chains[i - 1]
                } else {
                    self.origin(unit, i)
                };
                self.link(chain, Typed::No);
                self.ternary(unit, i);
            }
        }
        i + 1
    }

    /// Знаки `a ? b : c`.
    fn ternary(&mut self, unit: &Unit, i: usize) {
        let code = unit.punct(i);
        // `try?`, `as?` — одно слово.
        let mark = i > 0 && unit.adjoins(i) && matches!(unit.word(i - 1), TRY | AS);
        if code == b'?' && !mark {
            let condition = if i > 0 { self.left(unit, i - 1) } else { i };
            let top = self.top();
            top.condition = condition;
            top.ternaries += 1;
            return;
        }
        let top = self.top();
        if code != b':' {
            return;
        }
        if top.ternaries > 0 {
            top.ternaries -= 1;
            top.colon = i;
        }
    }

    /// Начало выражения для нового операнда `i`. Грамматика оригинала читает
    /// `a + f(x)` как `(a + f)(x)`, а `!f(x)` как `(!f)(x)`, поэтому после таких
    /// знаков выражение начинается с левого операнда либо с самого знака.
    fn origin(&self, unit: &Unit, i: usize) -> usize {
        if i == 0 {
            return i;
        }
        let sign = unit.punct(i - 1);
        if !matches!(sign, b'!' | b'-' | b'~' | b'&' | b'+' | b'*' | b'/' | b'%') {
            return i;
        }
        // `try!` — одно слово.
        if sign == b'!' && i > 1 && unit.word(i - 2) == TRY && unit.adjoins(i - 1) {
            return i;
        }
        let binary = i > 1 && unit.ends_value(i - 2) && !unit.is_new_statement(i - 1);
        if !binary {
            return self.chains[i - 1];
        }
        // `a!` на прошлой строке; `a & f(x)` оригинал читает верно.
        if sign == b'!' || sign == b'&' {
            i
        } else {
            attempt(unit, self.chains[i - 2])
        }
    }

    /// Стоит ли выражение, которое кончается на токене `last`, справа от `==`,
    /// `&&`, `??`, `...` и подобных: `a == b { … }` читается как `(a == b) { … }`.
    fn is_right_operand(&mut self, unit: &Unit, source: &str, last: usize) -> bool {
        let start = self.chains[last];
        if start < 2 || !unit.ends_value(start - 2) || unit.is_fresh(start) {
            return false;
        }
        let sign = start - 1;
        if unit.closers[sign] {
            return false;
        }
        match unit.punct(sign) {
            AND_AND | COALESCE | ELLIPSIS | b'<' | b'>' | b'&' | b'|' | b'^' => true,
            OPERATOR => !is_assignment(unit, source, sign),
            b':' => self.top().colon == sign,
            _ => false,
        }
    }

    /// Начало всего выражения `a == b ?? c`, которое кончается на `last`.
    fn left(&mut self, unit: &Unit, last: usize) -> usize {
        let mut start = self.chains[last];
        while start >= 2 && !unit.is_fresh(start) {
            let sign = start - 1;
            let mut before = sign - 1;
            let mark = unit.punct(sign);
            let cast = matches!(mark, b'?' | b'!') && unit.word(before) == AS && before > 0;
            if cast {
                before -= 1;
            }
            let joins = cast || matches!(unit.word(sign), AS | IS) || is_binary(mark);
            let top = *self.top();
            if mark == b':' && top.colon == sign && top.condition < start {
                return top.condition;
            }
            if !joins || !unit.ends_value(before) || self.chains[before] >= start {
                return start;
            }
            start = self.chains[before];
        }
        start
    }

    fn angle(&mut self, unit: &Unit, i: usize) {
        while let Some(top) = self.angles.last() {
            if top.close >= i {
                break;
            }
            let _ = self.angles.pop();
        }
        let top = match self.angles.last() {
            Some(top) => *top,
            None => Angles {
                close: NONE,
                open: NONE,
                typed: Typed::No,
            },
        };
        if top.close != i || top.open == 0 {
            self.link(i, Typed::No);
        } else {
            let _ = self.angles.pop();
            let chain = self.chains[top.open - 1];
            let mut path = top.open - 1;
            while path > chain + 1 && unit.punct(path - 1) == b'.' {
                path -= 2;
            }
            let typed = if chain < path {
                Typed::Signed
            } else {
                top.typed
            };
            self.link(chain, typed);
        }
    }

    /// Начало выражения, которое кончается путём `a.b` на токене `last`.
    fn left_path(&self, unit: &Unit, last: usize) -> usize {
        attempt(unit, self.chains[last])
    }

    /// `(` либо `[`.
    fn list(&mut self, unit: &Unit, source: &str, i: usize) {
        let applied =
            i > 0 && !unit.breaks[i] && unit.ends_value(i - 1) && unit.word(i - 1) != LITERAL;
        let string = i > 0 && unit.tokens[i - 1].kind == Kind::Str;
        let mut chain = self.origin(unit, i);
        if string
            && unit.adjoins(i)
            && slice(source, unit.tokens[i].start, unit.tokens[i].start + 1) == "\\"
        {
            // Вставка в строке.
            chain = self.chains[i - 1];
        } else if i > 0 && unit.breaks[i] && !unit.is_new_statement(i) && unit.punct(i) == b'(' {
            // Скобка на новой строке после `a.b` продолжает выражение: это вызов `b`.
            self.call(unit, source, i);
            chain = self.left_path(unit, i - 1);
        } else if unit.cast_before(i) != NONE {
            chain = self.chains[unit.cast_before(i) - 1];
        } else if applied {
            chain = self.chains[i - 1];
            // `items[i]` — обращение по индексу, а не вызов.
            if unit.punct(i) == b'(' {
                self.call(unit, source, i);
            }
        }
        self.link(chain, Typed::No);
        let close = unit.close_of(i);
        if close != NONE {
            let top = *self.top();
            let nested = top.nested || top.property > i || (applied && !string);
            // `({ … })()`.
            let called = unit.punct(close + 1) == b'(' && !unit.is_new_statement(close + 1);
            let mut value = frame(Shape::List, close, nested || called);
            // Массив внутри образца — уже выражение: `case .a([.b(1)])`.
            let labeled = top.label > i && unit.punct(i) == b'(';
            value.label = if labeled { close } else { 0 };
            self.frames.push(value);
        }
    }

    fn brace(&mut self, unit: &Unit, source: &str, i: usize) {
        let top = *self.top();
        let close = unit.close_of(i);
        let shape = body_shape(unit, source, i + 1);
        // `guard a.b { … } else`, `if a.b { … }, c {`: замыкание в условии.
        let next = unit.punct(unit.after(i));
        let kept = top.block != i
            && i > 0
            && unit.ends_value(i - 1)
            && match top.header {
                Header::No => false,
                Header::Guard => true,
                // `if let a = switch b { case … } {`.
                Header::Switch => {
                    matches!(next, b'{' | b'.') && !matches!(unit.word(i + 1), CASE | DEFAULT)
                }
                Header::Block => matches!(next, b',' | b'.'),
            };
        let block = (top.header != Header::No && !kept)
            || top.block == i
            || shape == Shape::Accessors
            || top.shape == Shape::Accessors;
        // `{ … }()`.
        let called = !block
            && close != NONE
            && unit.punct(close + 1) == b'('
            && !unit.is_new_statement(close + 1);
        let mut nested = top.nested || top.property > i || called;
        let mut chain = i;
        if !block && i > 0 {
            if unit.punct(i - 1) == b':'
                && i > 2
                && unit.is_name(i - 2)
                && unit.punct(i - 3) == b'}'
            {
                // `foo { … } label: { … }`.
                chain = self.chains[i - 3];
                nested = true;
            } else if unit.ends_value(i - 1) && unit.word(i - 1) != LITERAL {
                chain = self.chains[i - 1];
                self.call(unit, source, i);
                if self.is_right_operand(unit, source, i - 1) {
                    chain = self.left(unit, i - 1);
                }
                nested = true;
            }
            // `#Preview { … }` — не вызов: переменные внутри видны.
            if is_macro(unit, chain, i - 1) {
                nested = top.nested || top.property > i;
            }
        }
        self.link(chain, Typed::No);
        if !kept {
            self.top().header = Header::No;
        }
        if close != NONE {
            self.frames.push(frame(shape, close, nested));
        }
    }

    /// Вызов: имя перед скобкой `open`.
    fn call(&mut self, unit: &Unit, source: &str, open: usize) {
        let mut name = open - 1;
        let mark = unit.punct(name);
        if (mark == b'!' || mark == b'?') && name > 0 {
            name -= 1;
        }
        // `Foo<Int>(1)`: создание объекта, имя стоит перед списком типов.
        let created = unit.closers[name] && mark == b'>';
        if created {
            // `Foo<A, B> { … }` — создание, а `Foo<A> { … }` грамматика так не читает.
            if unit.punct(open) == b'{' && self.typed[name] == Typed::Single {
                return;
            }
            let start = unit.angle_open(name);
            if start != NONE && start > 0 {
                name = start - 1;
            }
        }
        let number =
            unit.tokens[name].kind == Kind::Number && name > 0 && unit.punct(name - 1) == b'.';
        let initializer = unit.word(name) == INIT;
        if !unit.is_name(name) && unit.word(name) != SELF && !number && !initializer {
            return;
        }
        let after = unit.after(open);
        if unit.word(name) == CONTEXTUAL
            && after == open + 3
            && unit.is_name(open + 1)
            && (unit.is_word_ahead(after)
                || (is_access(unit, source, open + 1)
                    && is_modifier(unit, name, after)
                    && matches!(unit.word(after), LET | FUNC | MODIFIER | CONTEXTUAL)))
        {
            // `nonisolated(unsafe) var`.
            return;
        }
        // `macro name(…)`, `a + #name(…)`: макрос — не вызов.
        if name > 0 && (unit.word(name - 1) == MACRO || unit.punct(name - 1) == b'#') {
            return;
        }
        if is_any_type(unit, source, name, open) {
            return;
        }
        let chain = self.chains[name];
        let first = token(&unit.tokens, chain);
        // `\.a[1]`, но не `\A[1]`.
        let path = chain > 0 && self.is_path(unit, chain - 1);
        if path && name == chain {
            return;
        }
        if !path
            && first.kind == Kind::Punct
            && matches!(first.code, b'#' | b'@')
            && self.is_direct(unit, name)
        {
            return;
        }
        // Имя после знака: `a * foo(1)`, `!foo(1)`, `a + Foo<Int>(1)`. Унарный знак
        // оригинал считает началом вызова, и строка вызова — его строка.
        let before = if name > 0 { unit.punct(name - 1) } else { 0 };
        let binary = name > 1 && unit.ends_value(name - 2) && !unit.is_new_statement(name - 1);
        let signed = match before {
            b'+' | b'-' => true,
            b'!' | b'~' | b'&' => !binary,
            _ => false,
        };
        let alone = chain != name && before != b'.' && (created || !signed);
        let cast =
            name > 1 && matches!(unit.punct(name - 1), b'?' | b'!') && unit.word(name - 2) == AS;
        if cast || (name > 0 && matches!(unit.word(name - 1), AS | IS)) {
            return;
        }
        let top = *self.top();
        if top.shape == Shape::Accessors || top.pattern > open {
            return;
        }
        // `case .some(_):` — образец, а не вызов `some`.
        if top.label > open && !path && unit.punct(chain) == b'.' && chain + 1 == name {
            return;
        }
        if top.shape == Shape::EnumMembers
            && name > 0
            && (unit.word(name - 1) == CASE || unit.punct(name - 1) == b',')
        {
            return;
        }
        if (top.label > open || top.header != Header::No) && has_binding(unit, open) {
            return;
        }
        let end = if mark == b'!' && chain == name {
            name + 2
        } else {
            name + 1
        };
        // `a * foo(1)`, `a + Foo<Int>(1)`: вызов стоит сам по себе, строка своя.
        let chain = if alone { name } else { chain };
        self.found.calls.push(Call { name, end, chain });
    }

    /// Знак `\` перед путём `\A.b`.
    fn is_path(&self, unit: &Unit, i: usize) -> bool {
        unit.punct(i) == b'\\'
    }

    /// Имя стоит сразу после `.`, `#`, `@` либо продолжает путь `@A.b`.
    fn is_direct(&self, unit: &Unit, name: usize) -> bool {
        let first = self.chains[name];
        let code = unit.punct(first);
        if code != b'@' {
            return first + 1 == name;
        }
        let mut i = name;
        while i > first + 1 {
            if unit.punct(i - 1) != b'.' || i < first + 2 {
                return false;
            }
            i -= 2;
        }
        true
    }

    fn word(&mut self, unit: &Unit, source: &str, i: usize, code: u8) -> usize {
        let before = if i > 0 { unit.punct(i - 1) } else { 0 };
        // `@let`: имя атрибута, а не начало объявления.
        let code = if before == b'@' && unit.adjoins(i) {
            0
        } else {
            code
        };
        let actor = code == ACTOR && before != b'.' && unit.is_name(i + 1) && !unit.breaks[i + 1];
        if (code == 0 || code >= SELF) && !actor {
            let part = i > 0
                && (before == b'.' || ((before == b'#' || before == b'@') && unit.adjoins(i)));
            let typed = if before == b'.' {
                self.typed[i - 1]
            } else {
                Typed::No
            };
            let chain = if part {
                self.chains[i - 1]
            } else {
                self.origin(unit, i)
            };
            self.link(chain, typed);
            return i + 1;
        }
        let next = match code {
            FUNC | INIT | DEINIT => self.function(unit, source, i, code),
            CLASS | ENUM | EXTENSION | ACTOR => self.class(unit, source, i, code),
            IMPORT => self.import(unit, source, i),
            _ => 0,
        };
        if next > i {
            self.skip(next);
            return next;
        }
        match code {
            LET => self.property(unit, source, i),
            CONTROL => {
                let text = slice(source, unit.tokens[i].start, unit.tokens[i].end);
                if text == "catch" {
                    // `catch E.a(let x) where f(x) {`: после `where` — выражение.
                    let end = clause_end(unit, i + 1);
                    let mut at = i + 1;
                    while at < end && unit.word(at) != WHERE {
                        at = unit.after(at);
                    }
                    self.top().pattern = at;
                }
                self.top().header = match text {
                    // `repeat { … } while a.contains { … }`: замыкание, а не тело.
                    "while" if is_repeat_end(unit, source, i) => Header::No,
                    "guard" => Header::Guard,
                    "switch" => Header::Switch,
                    _ => Header::Block,
                };
            }
            ELSE => self.top().header = Header::No,
            CASE => self.label(unit, i),
            SUBSCRIPT | PRECEDENCE => {
                let end = clause_end(unit, i + 1);
                self.top().block = end;
            }
            _ => {}
        }
        self.link(i, Typed::No);
        i + 1
    }

    /// `case … :` в `switch`, `case … =` в условии.
    fn label(&mut self, unit: &Unit, i: usize) {
        if self.top().shape == Shape::EnumMembers {
            return;
        }
        let mut end = i + 1;
        if self.top().label > i {
            // Конец уже найден для предыдущего `case` на этом же уровне.
            end = self.top().label;
        }
        while end < unit.tokens.len() {
            let stops = matches!(
                unit.punct(end),
                b':' | b'=' | b'}' | b'{' | b';' | b')' | b']'
            );
            if stops || matches!(unit.word(end), WHERE | IN) {
                break;
            }
            end = unit.after(end);
        }
        let binds = unit.word(i + 1) == LET || self.top().header != Header::No;
        let top = self.top();
        top.label = end;
        if binds {
            top.pattern = end;
        }
    }

    /// `let`, `var` в начале оператора.
    fn property(&mut self, unit: &Unit, source: &str, i: usize) {
        let start = declaration_start(unit, source, i);
        let top = *self.top();
        if top.header != Header::No || top.label > i || top.shape == Shape::List {
            return;
        }
        let name_end = unit.after(i + 1);
        if name_end > unit.tokens.len() {
            return;
        }
        let mut end = name_end;
        if unit.punct(end) == b'?' {
            end += 1;
        }
        if unit.punct(end) == b':' {
            end = type_end(unit, end + 1);
        }
        if unit.punct(end) == b'{' {
            self.top().block = end;
        }
        if top.nested || top.property > i {
            return;
        }
        let mut value = (NONE, NONE);
        let mut from = end;
        // Значение — первое из записанных через запятую.
        while from < unit.tokens.len() {
            if unit.punct(from) == b'=' {
                let stop = value_end(unit, source, from + 1);
                if value.0 == NONE {
                    value = (from + 1, stop);
                }
                from = stop.max(from + 1);
                continue;
            }
            let closed = matches!(unit.punct(from), b'}' | b')' | b']');
            if closed || (unit.is_new_statement(from) && unit.punct(from - 1) != b',') {
                break;
            }
            from = unit.after(from);
        }
        self.top().property = from;
        self.found.variables.push(Variable {
            start,
            name: (i + 1, name_end),
            value,
        });
    }

    fn import(&mut self, unit: &Unit, source: &str, i: usize) -> usize {
        let mut from = i + 1;
        if matches!(unit.word(from), CLASS | ENUM | LET | FUNC | KEYWORD) {
            from += 1;
        }
        let mut end = from;
        while unit.word(end) != 255 {
            end += 1;
            if unit.punct(end) != b'.' {
                break;
            }
            end += 1;
        }
        if end == from {
            return 0;
        }
        self.found.imports.push(Import {
            start: declaration_start(unit, source, i),
            path: (from, end),
        });
        end
    }

    fn function(&mut self, unit: &Unit, source: &str, i: usize, code: u8) -> usize {
        let mut name = (unit.tokens[i].start, unit.tokens[i].end);
        let mut at = i + 1;
        if code == FUNC {
            let end = types::name_end(unit, source, i + 1);
            if end == NONE {
                return 0;
            }
            at = end;
            name = (unit.tokens[i + 1].start, unit.tokens[end - 1].end);
        } else if code == INIT {
            let shape = self.top().shape;
            if shape != Shape::Members && shape != Shape::EnumMembers {
                return 0;
            }
            if unit.punct(at) == b'?' || unit.punct(at) == b'!' {
                at += 1;
            }
        }
        if unit.punct(at) == b'<' {
            let end = angle_end(unit, at);
            if end == NONE {
                return 0;
            }
            at = end;
        }
        let mut list = Vec::new();
        if code != DEINIT && unit.punct(at) != b'(' {
            return 0;
        }
        while unit.punct(at) == b'(' && code != DEINIT {
            let close = unit.close_of(at);
            if close == NONE {
                return 0;
            }
            parameters(unit, at + 1, close, &mut list);
            at = close + 1;
        }
        at = types::effects_end(unit, at);
        let mut return_type = (NONE, NONE);
        if unit.punct(at) == ARROW {
            let end = type_end(unit, at + 1).min(unit.tokens.len());
            // `T!`: знак `!` в узел типа не входит.
            let bare = if unit.punct(end - 1) == b'!' && end > at + 2 {
                end - 1
            } else {
                end
            };
            return_type = (at + 1, bare);
            at = end;
        }
        if unit.word(at) == WHERE {
            at = clause_end(unit, at);
        }
        let start = declaration_start(unit, source, i);
        let mut item = Item {
            is_class: false,
            start,
            end: at,
            name,
            body: NONE,
            body_end: NONE,
            list,
            return_type,
        };
        let close = if unit.punct(at) == b'{' {
            unit.close_of(at)
        } else {
            NONE
        };
        if close == NONE {
            self.found.items.push(item);
            return at;
        }
        item.body = at + 1;
        item.body_end = close;
        item.end = close + 1;
        self.found.items.push(item);
        self.skip(at + 1);
        self.frames.push(frame(Shape::Body, close, true));
        at + 1
    }

    fn class(&mut self, unit: &Unit, source: &str, i: usize, code: u8) -> usize {
        let before = if i > 0 { unit.punct(i - 1) } else { 0 };
        if matches!(before, b',' | b'&') {
            return 0;
        }
        let mut at = i + 2;
        if code == EXTENSION {
            at = type_end(unit, i + 1);
        } else if !unit.is_name(i + 1) || unit.word(i + 1) == CONTEXTUAL {
            return 0;
        }
        if at <= i + 1 || at >= unit.tokens.len() {
            return 0;
        }
        let name = (unit.tokens[i + 1].start, unit.tokens[at - 1].end);
        if unit.punct(at) == b'<' {
            let end = angle_end(unit, at);
            if end == NONE {
                return 0;
            }
            at = end;
        }
        let mut list = Vec::new();
        if unit.punct(at) == b':' {
            at = bases(unit, at + 1, &mut list);
        }
        if unit.word(at) == WHERE {
            at = clause_end(unit, at);
        }
        let close = if unit.punct(at) == b'{' {
            unit.close_of(at)
        } else {
            NONE
        };
        if close == NONE {
            return 0;
        }
        let start = declaration_start(unit, source, i);
        self.found.items.push(Item {
            is_class: true,
            start,
            end: close + 1,
            name,
            body: at + 1,
            body_end: close,
            list,
            return_type: (NONE, NONE),
        });
        self.skip(at + 1);
        self.frames.push(frame(
            if code == ENUM {
                Shape::EnumMembers
            } else {
                Shape::Members
            },
            close,
            true,
        ));
        at + 1
    }
}

/// Стоит ли выражение сразу после `let x: T =`.
fn is_initial(unit: &Unit, start: usize) -> bool {
    if start == 0 || unit.punct(start - 1) != b'=' {
        return false;
    }
    let mut i = start - 1;
    let mut steps = 0;
    while i > 0 && steps < 40 && !unit.is_fresh(i) {
        i -= 1;
        steps += 1;
        if unit.word(i) == LET {
            return true;
        }
    }
    false
}

/// Есть ли дальше в цепочке `.b(1).c(2) { … }` вызов со скобками и замыканием.
fn has_braced_call(unit: &Unit, from: usize) -> bool {
    let mut i = from;
    let mut steps = 0;
    while steps < 40 && unit.punct(i) == b'.' && unit.is_name(i + 1) {
        steps += 1;
        i += 2;
        if unit.punct(i) == b'(' && !unit.is_new_statement(i) {
            i = unit.after(i);
            if unit.punct(i) == b'{' && !unit.is_new_statement(i) {
                return true;
            }
        }
    }
    false
}

/// `+=` и подобные.
fn is_assignment(unit: &Unit, source: &str, sign: usize) -> bool {
    let text = slice(source, unit.tokens[sign].start, unit.tokens[sign].end);
    unit.punct(sign) == OPERATOR
        && text.ends_with('=')
        && !matches!(text, "==" | "!=" | "<=" | ">=" | "===" | "!==")
}

/// Знак двухместной операции, слабее `+`.
fn is_binary(code: u8) -> bool {
    matches!(
        code,
        AND_AND
            | COALESCE
            | ELLIPSIS
            | OPERATOR
            | b'<'
            | b'>'
            | b'&'
            | b'|'
            | b'^'
            | b'+'
            | b'-'
            | b'*'
            | b'/'
            | b'%'
    )
}

/// Предел лексем в `any(A & B)`: длиннее в настоящем коде не бывает.
const MAX_COMPOSITION: usize = 64;

/// `(A & B.C<D>)`: протоколы через `&`, все имена с большой буквы. Значения так не пишут.
fn is_composition(unit: &Unit, source: &str, open: usize) -> bool {
    let close = unit.close_of(open);
    if close == NONE || close > open + MAX_COMPOSITION {
        return false;
    }
    let mut joined = false;
    let mut i = open + 1;
    while i < close {
        let named =
            slice(source, unit.tokens[i].start, unit.tokens[i].end).starts_with(char::is_uppercase);
        joined = joined || unit.punct(i) == b'&';
        if !named && !matches!(unit.punct(i), b'&' | b'.' | b',' | b'<' | b'>') {
            return false;
        }
        i += 1;
    }
    joined
}

/// `let a: any (B & C)`: тип, а не вызов `any`.
fn is_any_type(unit: &Unit, source: &str, name: usize, open: usize) -> bool {
    let text = slice(source, unit.tokens[name].start, unit.tokens[name].end);
    if name == 0 || !matches!(text, "any" | "some") {
        return false;
    }
    if unit.adjoins(open) {
        return is_composition(unit, source, open);
    }
    let mut start = name - 1;
    if unit.punct(start) == b'=' {
        // `typealias A = any (B & C)`.
        while start > 0 && !unit.breaks[start] && name - start < 40 {
            start -= 1;
        }
        let first = unit.tokens[start];
        return first.kind == Kind::Word
            && (slice(source, first.start, first.end) == "typealias"
                || unit.word(start) == MODIFIER);
    }
    matches!(unit.punct(start), b':' | b',' | b'<' | b'(' | b'[' | ARROW)
}

/// Есть ли в скобках `let`, `var`: тогда это образец, а не вызов.
fn has_binding(unit: &Unit, open: usize) -> bool {
    let close = unit.close_of(open);
    if close == NONE {
        return false;
    }
    let mut i = open + 1;
    while i < close && i < open + 200 {
        if unit.word(i) == LET {
            return true;
        }
        i = if unit.punct(i) == b'{' {
            unit.after(i)
        } else {
            i + 1
        };
    }
    false
}

/// Кончается ли на `last` вызов макроса, который начинается с `chain`:
/// `#Name`, `#Name(…)`, `#Name { … }`.
fn is_macro(unit: &Unit, chain: usize, last: usize) -> bool {
    let whole = last == chain + 1 || matches!(unit.punct(last), b')' | b'>' | b':');
    unit.punct(chain) == b'#' && whole && unit.punct(chain + 2) != b'.'
}

/// Есть ли в `<…>` то, что бывает только типом: `any A`, `() -> B`. Тогда
/// `A < B > .c(1)` оригинал со сравнениями не путает.
fn is_unmistakable(unit: &Unit, source: &str, open: usize, end: usize) -> bool {
    let mut i = open + 1;
    while i < end {
        let empty = unit.punct(i) == b'(' && unit.punct(i + 1) == b')';
        let text = slice(source, unit.tokens[i].start, unit.tokens[i].end);
        let word = matches!(text, "any" | "some") && unit.is_word_ahead(i + 1);
        if empty || word || matches!(unit.punct(i), ARROW | b'@') {
            return true;
        }
        i += 1;
    }
    false
}

/// `<…>` от `open` до `end` без запятых.
fn is_single(unit: &Unit, open: usize, end: usize) -> bool {
    let mut i = open + 1;
    while i < end {
        if unit.punct(i) == b',' {
            return false;
        }
        i = unit.after(i);
    }
    true
}

/// `{ get`, `{ set`, `{ willSet`, `{ didSet`: тело свойства с методами доступа.
fn body_shape(unit: &Unit, source: &str, from: usize) -> Shape {
    let mut i = from;
    while unit.punct(i) == b'@' && unit.word(i + 1) != 255 {
        i += 2;
        if unit.punct(i) == b'(' {
            i = unit.after(i);
        }
    }
    while unit.word(i) == CONTEXTUAL || unit.word(i) == MODIFIER {
        i += 1;
    }
    if unit.word(i) != 0 || unit.word(i + 1) == IN {
        return Shape::Body;
    }
    let text = slice(source, unit.tokens[i].start, unit.tokens[i].end);
    let known = matches!(text, "get" | "set" | "willSet" | "didSet" | "_modify");
    let next = unit.punct(i + 1);
    let follows =
        next == b'{' || next == b'}' || unit.word(i + 1) == EFFECT || unit.word(i + 1) != 255;
    let named = next == b'(' && unit.punct(unit.after(i + 1)) == b'{' && text != "get";
    if known && (follows || named) {
        Shape::Accessors
    } else {
        Shape::Body
    }
}

/// Конец значения переменной.
fn value_end(unit: &Unit, source: &str, from: usize) -> usize {
    let mut i = from;
    while i < unit.tokens.len() {
        match unit.punct(i) {
            b',' | b';' | b')' | b']' | b'}' => return i,
            b'{' if i > from && body_shape(unit, source, i + 1) == Shape::Accessors => return i,
            _ => {}
        }
        if i > from && unit.is_new_statement(i) && unit.ends_value(i - 1) {
            return i;
        }
        let angles = unit.punct(i) == b'<' && unit.adjoins(i) && unit.is_name(i - 1);
        let end = if angles { angle_end(unit, i) } else { NONE };
        i = if end == NONE { unit.after(i) } else { end };
    }
    i
}

/// Уточнение модификатора: `private(set)`, `unowned(safe)`, `nonisolated(nonsending)`.
fn is_access(unit: &Unit, source: &str, i: usize) -> bool {
    matches!(
        slice(source, unit.tokens[i].start, unit.tokens[i].end),
        "set" | "safe" | "unsafe" | "nonsending"
    )
}

/// Модификатор ли слово `i` перед объявлением, которое начинается с `start`. `open`, `final` и
/// подобные бывают и обычным именем: `case any`, `var lazy`, `return open` ⏎ `let a = 1`.
fn is_modifier(unit: &Unit, i: usize, start: usize) -> bool {
    let code = unit.word(i);
    if code != MODIFIER && code != CONTEXTUAL {
        return false;
    }
    if i == 0 {
        return true;
    }
    let mark = unit.punct(i - 1);
    if matches!(unit.word(i - 1), CASE | LET) || matches!(mark, b',' | b'=') {
        return false;
    }
    if code == MODIFIER || unit.breaks[i] {
        return true;
    }
    let value = match mark {
        b'>' => !unit.adjoins(i - 1),
        b':' => unit.breaks[start],
        b'!' | b'?' => true,
        _ => is_binary(mark) || matches!(unit.word(i - 1), KEYWORD | TRY | AS | IS),
    };
    !value
}

/// Начало объявления: модификаторы и атрибуты перед ключевым словом.
fn declaration_start(unit: &Unit, source: &str, keyword: usize) -> usize {
    let mut start = keyword;
    while start > 0 {
        let mut i = start - 1;
        let code = unit.word(i);
        let class = code == CLASS
            && matches!(
                unit.word(start),
                FUNC | LET | SUBSCRIPT | MODIFIER | CONTEXTUAL
            );
        let modifier =
            is_modifier(unit, i, start) || class || (code == EFFECT && unit.word(start) == LET);
        if modifier && (i == 0 || (unit.punct(i - 1) != b'.' && unit.punct(i - 1) != b'@')) {
            start = i;
            continue;
        }
        if unit.punct(i) == b')' {
            let open = unit.open_of(i);
            if open == NONE || open == 0 {
                return start;
            }
            i = open - 1;
            // `private(set) var`, но не вызов `open(path)` строкой выше.
            if open + 2 == start - 1
                && is_access(unit, source, open + 1)
                && is_modifier(unit, i, start)
                && (i == 0 || unit.punct(i - 1) != b'@')
            {
                start = i;
                continue;
            }
        }
        // `@a.b<C>(…)`.
        if unit.punct(i) == b'>' {
            let mut steps = 0;
            while i > 0 && unit.punct(i) != b'<' && steps < 64 {
                i -= 1;
                steps += 1;
            }
            i = i.saturating_sub(1);
        }
        while i > 1 && unit.word(i) != 255 && unit.punct(i - 1) == b'.' {
            i -= 2;
        }
        if i > 0 && unit.word(i) != 255 && unit.punct(i - 1) == b'@' {
            start = i - 1;
            continue;
        }
        return start;
    }
    start
}

pub fn parse(source: &str) -> ParseResult {
    if source.contains("\r\n") {
        let normalized = source.replace("\r\n", "\n");
        return parse_normalized(normalized.as_str());
    }
    parse_normalized(source)
}

/// `func f() async {`, `get async {`: слово `async` на `i` — часть заголовка.
fn is_effect(tokens: &[Token], pairs: &[usize], breaks: &[bool], source: &str, i: usize) -> bool {
    if i == 0 {
        return false;
    }
    // `{ a throws(E) in … }`, `{ a throws(E) -> B in … }`.
    let end = pairs[i + 1];
    let after = token(tokens, end.saturating_add(1));
    let arrow = after.kind == Kind::Punct && after.code == ARROW;
    if tokens[i + 1].code == b'(' && (arrow || (after.kind == Kind::Word && after.code == IN)) {
        return true;
    }
    let before = tokens[i - 1];
    if before.kind == Kind::Word {
        return before.code == EFFECT
            || (!breaks[i] && matches!(slice(source, before.start, before.end), "get" | "do"));
    }
    if before.kind != Kind::Punct || before.code != b')' {
        return false;
    }
    let open = pairs[i - 1];
    if !breaks[i] || open == NONE || open < 2 || open >= i {
        return !breaks[i];
    }
    // Слово с новой строки продолжает только объявление.
    let name = tokens[open - 1];
    name.kind != Kind::Word || name.code == INIT || tokens[open - 2].code == FUNC
}

fn parse_normalized(source: &str) -> ParseResult {
    let lexed = lexer::tokenize(source);
    let pairs = match_brackets(&lexed.tokens, &lexed.branches);
    let mut tokens = lexed.tokens.clone();
    let mut k = 1;
    while k < tokens.len() {
        // `f(for: x)`, `} catch: { … }`: ключевое слово как метка аргумента.
        let label = tokens[k].kind == Kind::Punct && tokens[k].code == b':';
        let code = tokens[k - 1].code;
        if label && tokens[k - 1].kind == Kind::Word && code < SELF && code != DEFAULT {
            tokens[k - 1].code = 0;
        }
        // `macro.name`: слово `macro` начинает объявление только перед именем.
        let next = tokens[k];
        let named = next.kind == Kind::Word
            && matches!(next.code, 0 | CONTEXTUAL | ACTOR)
            && !lexed.breaks[k];
        if tokens[k - 1].kind == Kind::Word && code == MACRO && !named {
            tokens[k - 1].code = 0;
        }
        let opens = next.kind == Kind::Punct && matches!(next.code, b'(' | b'{');
        if opens && tokens[k - 1].kind == Kind::Word && code == EFFECT {
            // `async { … }`, `async(x)` — вызов, если это не конец заголовка.
            if !is_effect(&tokens, &pairs, &lexed.breaks, source, k - 1) {
                tokens[k - 1].code = 0;
            }
        }
        k += 1;
    }
    let mut unit = Unit {
        closers: vec![false; tokens.len()],
        joined: vec![false; tokens.len()],
        tokens,
        breaks: lexed.breaks.clone(),
        pairs,
    };
    k = 1;
    while k < unit.tokens.len() {
        if unit.punct(k) == b'<' && unit.adjoins(k) && unit.is_name(k - 1) {
            let end = angle_end(&unit, k);
            if end != NONE {
                unit.closers[end - 1] = true;
            }
        }
        k += 1;
    }
    k = 1;
    while k < unit.tokens.len() {
        if unit.breaks[k] && unit.punct(k) == b'(' {
            unit.joined[k] = unit.is_joined(k);
        }
        k += 1;
    }
    let mut parser = Parser {
        frames: vec![frame(Shape::Statements, NONE, false)],
        chains: Vec::with_capacity(unit.tokens.len()),
        typed: Vec::with_capacity(unit.tokens.len()),
        angles: Vec::new(),
        found: Found::default(),
    };
    let mut i = 0;
    while i < unit.tokens.len() {
        i = parser.step(&unit, source, i);
    }
    emit(source, &unit, &lexed, &parser.found)
}

/// Комментарии `///` и `/** */` подряд перед объявлением.
fn docstring(source: &str, lexed: &Lexed, first: usize) -> Option<String> {
    let mut c = lexed
        .comments
        .partition_point(|comment: &Comment| comment.before <= first);
    let mut texts: Vec<&str> = Vec::new();
    while c > 0 && lexed.comments[c - 1].before == first {
        c -= 1;
        let text = slice(source, lexed.comments[c].start, lexed.comments[c].end);
        if !text.starts_with("///") && !text.starts_with("/**") {
            break;
        }
        texts.push(text);
    }
    if texts.is_empty() {
        return None;
    }
    texts.reverse();
    Some(texts.join("\n"))
}

fn text_of(source: &str, unit: &Unit, range: (usize, usize)) -> String {
    if range.0 == NONE || range.1 <= range.0 || range.1 > unit.tokens.len() {
        return String::new();
    }
    slice(
        source,
        unit.tokens[range.0].start,
        unit.tokens[range.1 - 1].end,
    )
    .to_string()
}

fn emit(source: &str, unit: &Unit, lexed: &Lexed, found: &Found) -> ParseResult {
    let lines = LineIndex::new(source);
    let mut result = ParseResult {
        lines_total: source.lines().count(),
        ..ParseResult::default()
    };
    let items = &found.items;
    let mut spans: Vec<Span> = Vec::new();
    let mut is_class: Vec<bool> = Vec::new();
    for item in items {
        spans.push(Span {
            start: item.start,
            end: item.end,
            head: NONE,
            head_end: NONE,
            body: item.body,
            body_end: item.body_end,
        });
        is_class.push(item.is_class);
    }
    let map = outline(&spans, unit.tokens.len());
    let classes = map.classes(&is_class);
    let mut i = 0;
    while i < items.len() {
        let item = &items[i];
        if map.parent[i] == SKIPPED {
            i += 1;
            continue;
        }
        let start = token(&unit.tokens, item.start).start;
        let end = token(&unit.tokens, item.end - 1).end;
        let body = slice(source, start, end).to_string();
        let name = slice(source, item.name.0, item.name.1).to_string();
        let mut parts: Vec<String> = Vec::new();
        for part in &item.list {
            parts.push(text_of(source, unit, *part));
        }
        let list = parts.join(", ");
        let docstring = docstring(source, lexed, item.start);
        let hash = node_hash(&body);
        if item.is_class {
            result.classes.push(ParsedClass {
                name,
                line_start: lines.line_of(start),
                line_end: lines.line_of(end),
                bases: if parts.is_empty() { None } else { Some(list) },
                docstring,
                body,
                node_hash: hash,
            });
        } else {
            let mut qualified_name = None;
            if classes[i] != NONE {
                let class = items[classes[i]].name;
                qualified_name = Some(format!(
                    "{}.{}",
                    owner_name(slice(source, class.0, class.1)),
                    name
                ));
            }
            let return_type = text_of(source, unit, item.return_type);
            result.functions.push(ParsedFunction {
                name,
                qualified_name,
                line_start: lines.line_of(start),
                line_end: lines.line_of(end),
                args: if parts.is_empty() {
                    None
                } else {
                    Some(format!("({list})"))
                },
                return_type: if return_type.is_empty() {
                    None
                } else {
                    Some(return_type)
                },
                docstring,
                body,
                is_async: false,
                node_hash: hash,
                override_type: None,
                override_target: None,
            });
        }
        i += 1;
    }
    rest(source, unit, found, &map, &lines, &mut result);
    result
}

/// Импорты, переменные верхнего уровня и вызовы.
fn rest(
    source: &str,
    unit: &Unit,
    found: &Found,
    map: &Outline,
    lines: &LineIndex,
    result: &mut ParseResult,
) {
    for import in &found.imports {
        if map.owner[import.path.0] != SKIPPED {
            result.imports.push(ParsedImport {
                module: Some(text_of(source, unit, import.path)),
                name: None,
                alias: None,
                line: lines.line_of(unit.tokens[import.start].start),
                kind: "import".to_string(),
            });
        }
    }
    for variable in &found.variables {
        if map.owner[variable.start] == NONE {
            let value = text_of(source, unit, variable.value);
            result.variables.push(ParsedVariable {
                name: text_of(source, unit, variable.name),
                value: if value.is_empty() {
                    None
                } else {
                    Some(truncate_200(value.as_str()))
                },
                line: lines.line_of(unit.tokens[variable.start].start),
            });
        }
    }
    let mut calls: Vec<CallSpan> = Vec::new();
    for call in &found.calls {
        let owner = map.owner[call.name];
        let callee = text_of(source, unit, (call.name, call.end));
        if owner == SKIPPED || !is_plain_name(callee.as_str()) {
            continue;
        }
        let mut caller = "<module>".to_string();
        if owner != NONE && !found.items[owner].is_class {
            let name = found.items[owner].name;
            caller = owner_name(slice(source, name.0, name.1)).to_string();
        }
        let start = unit.tokens[call.chain].start;
        calls.push(CallSpan {
            start,
            end: unit.tokens[call.name].end,
            caller,
            callee,
        });
    }
    finish_calls(result, calls, lines);
}

/// `while` на месте `i` после тела `repeat {…}`.
fn is_repeat_end(unit: &Unit, source: &str, i: usize) -> bool {
    if i == 0 || unit.punct(i - 1) != b'}' {
        return false;
    }
    let open = unit.pairs[i - 1];
    if open == NONE || open == 0 || open >= i {
        return false;
    }
    let token = unit.tokens[open - 1];
    slice(source, token.start, token.end) == "repeat"
}
