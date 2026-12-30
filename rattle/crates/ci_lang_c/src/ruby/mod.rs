//! Разбор Ruby: один проход по токенам со стеком открытых конструкций
//! (`def … end`, `do … end`, скобки). Рекурсии нет.

pub mod lexer;

use crate::outline::{MAX_IMPORTS, Outline, SKIPPED, Span, outline};
use crate::text::{CallSpan, NONE, finish_calls, owner_name, slice, truncate_200};
use crate::tokens::{ARROW, Comment, Kind, SAFE_DOT, SCOPE, Token, match_brackets, token};
use ci_base::lines::LineIndex;
use ci_base::types::{
    ParseResult, ParsedClass, ParsedFunction, ParsedImport, ParsedVariable, node_hash,
};
use lexer::{
    AND, BEGIN, CASE, CLASS, CONSTANT, DEF, DO, END, FOR, IF, IN, Lexed, METHOD_NAME, MODULE,
    NEWLINE, RESCUE, RETURN, SUFFIXED, THEN, VARIABLE, WHEN, WHILE,
};

/// Дальше этого числа токенов конец первого аргумента `require` не ищется.
const MAX_ARGUMENT: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Method,
    /// `def self.name`.
    Singleton,
    Class,
    /// `class << self`: нового класса нет, методы внутри — методы внешнего класса, как
    /// `def self.name`.
    SelfClass,
}

impl Role {
    fn is_method(self) -> bool {
        matches!(self, Role::Method | Role::Singleton)
    }
}

/// Метод либо класс; границы — номера токенов, конец не входит.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Item {
    role: Role,
    start: usize,
    end: usize,
    name: (usize, usize),
    /// Параметры либо `< Base`.
    extra: (usize, usize),
    body: usize,
    /// Перед этим токеном стоит документация: само объявление либо `private` перед
    /// ним; NONE — объявление внутри выражения.
    documented: usize,
    /// Первый оператор в теле: комментарий в конце прошлой строки — о заголовке.
    first: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Root,
    /// `(`, `[`, `{`.
    Bracket,
    /// Всё, что кончается словом `end`.
    Words,
    /// `def name = выражение`.
    Endless,
}

/// Открытая конструкция.
#[derive(Debug, Clone, Copy)]
struct Frame {
    shape: Shape,
    /// Объявление, которое кончится вместе с этой конструкцией.
    item: usize,
    /// Начало выражения, чью цепочку продолжит закрывающий токен.
    chain: usize,
    /// Первый токен текущего оператора.
    statement: usize,
    /// Начало вызова без скобок, чьи аргументы сейчас идут.
    command: usize,
    /// Присваивание, значение которого сейчас идёт: номер переменной либо NONE.
    variable: usize,
    assigned: bool,
    /// Внутри вызова, присваивания, метода либо класса: переменные не нужны.
    nested: bool,
    comma: bool,
    /// Условие `while … do` ещё не кончилось.
    condition: bool,
    /// Условие `if`, `when`, `while` кончится концом строки.
    header: bool,
    /// Операторов в теле ещё не было.
    first: bool,
    /// `->`, чьё тело ещё не началось.
    lambda: usize,
}

struct Call {
    name: usize,
    chain: usize,
}

struct Variable {
    start: usize,
    equals: usize,
    end: usize,
}

#[derive(Default)]
struct Found {
    items: Vec<Item>,
    calls: Vec<Call>,
    variables: Vec<Variable>,
}

struct Unit {
    tokens: Vec<Token>,
    fresh: Vec<bool>,
    commands: Vec<bool>,
    pairs: Vec<usize>,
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

    fn is_str(&self, i: usize) -> bool {
        i < self.tokens.len() && self.tokens[i].kind == Kind::Str
    }

    /// Перевод строки перед телом heredoc, после которого идёт `.name`.
    fn is_joint(&self, i: usize) -> bool {
        self.tokens[i].kind == Kind::Other && self.tokens[i].code == NEWLINE
    }

    fn close_of(&self, i: usize) -> usize {
        if i < self.pairs.len() && self.pairs[i] != NONE && self.pairs[i] > i {
            self.pairs[i]
        } else {
            NONE
        }
    }

    /// Между токенами `i - 1` и `i` нет пробелов.
    fn adjoins(&self, i: usize) -> bool {
        i > 0 && i < self.tokens.len() && self.tokens[i - 1].end == self.tokens[i].start
    }

    fn is_member(&self, i: usize) -> bool {
        i > 0 && (self.punct(i - 1) == b'.' || self.punct(i - 1) == SAFE_DOT)
    }

    /// Имя, которое может быть методом.
    fn is_callable(&self, i: usize) -> bool {
        matches!(self.word(i), 0 | CONSTANT | SUFFIXED | VARIABLE)
    }

    fn ends_line(&self, i: usize) -> bool {
        i >= self.tokens.len() || self.punct(i) == NEWLINE || self.punct(i) == b';'
    }

    /// Конец строки с токена `from`; скобки пропускаются целиком.
    fn line_end(&self, from: usize) -> usize {
        let mut i = from;
        while !self.ends_line(i) {
            let close = self.close_of(i);
            i = if close == NONE { i + 1 } else { close + 1 };
        }
        i
    }

    fn text(&self, source: &str, range: (usize, usize)) -> String {
        let bytes = self.bytes(range);
        slice(source, bytes.0, bytes.1).to_string()
    }

    /// Имя владельца для записей о его методах и вызовах.
    fn owner(&self, source: &str, range: (usize, usize)) -> String {
        let bytes = self.bytes(range);
        owner_name(slice(source, bytes.0, bytes.1)).to_string()
    }

    fn bytes(&self, range: (usize, usize)) -> (usize, usize) {
        if range.1 <= range.0 || range.1 > self.tokens.len() {
            return (0, 0);
        }
        (self.tokens[range.0].start, self.tokens[range.1 - 1].end)
    }
}

struct Parser {
    frames: Vec<Frame>,
    /// Сколько в стеке скобок и сколько конструкций с `end`.
    brackets: usize,
    words: usize,
    /// Начало выражения, которое кончается на каждом из пройденных токенов.
    chains: Vec<usize>,
    /// Образец `in …` действует до этого токена.
    pattern: usize,
    /// Где кончился бы образец, начатый на каждом из токенов; пусто, пока `in` нет.
    stops: Vec<usize>,
    found: Found,
}

fn frame(shape: Shape, chain: usize, statement: usize, nested: bool) -> Frame {
    Frame {
        shape,
        item: NONE,
        chain,
        statement,
        command: NONE,
        variable: NONE,
        assigned: false,
        nested,
        comma: false,
        condition: false,
        header: false,
        first: true,
        lambda: NONE,
    }
}

impl Parser {
    fn top(&mut self) -> &mut Frame {
        if self.frames.is_empty() {
            self.frames.push(frame(Shape::Root, 0, 0, false));
        }
        let last = self.frames.len() - 1;
        &mut self.frames[last]
    }

    fn inside(&mut self) -> bool {
        let top = self.top();
        top.nested || top.assigned || top.command != NONE
    }

    fn push(&mut self, value: Frame) {
        if value.shape == Shape::Bracket {
            self.brackets += 1;
        } else if value.shape == Shape::Words {
            self.words += 1;
        }
        self.frames.push(value);
    }

    /// Кончился оператор: следующий начнётся с токена `next`.
    fn statement(&mut self, at: usize, next: usize) {
        self.finish_value(at);
        let top = self.top();
        top.statement = next;
        top.command = NONE;
        top.comma = false;
        top.lambda = NONE;
    }

    fn finish_value(&mut self, at: usize) {
        let top = self.top();
        let variable = top.variable;
        top.variable = NONE;
        top.assigned = false;
        if variable < self.found.variables.len() {
            self.found.variables[variable].end = at;
        }
    }

    /// Снять верхнюю конструкцию; `at` — первый токен после её содержимого.
    fn pop(&mut self, at: usize, end: usize) -> usize {
        self.finish_value(at);
        let value = match self.frames.pop() {
            Some(value) => value,
            None => return at,
        };
        if value.shape == Shape::Bracket {
            self.brackets = self.brackets.saturating_sub(1);
        } else if value.shape == Shape::Words {
            self.words = self.words.saturating_sub(1);
        }
        if value.item < self.found.items.len() && (value.shape == Shape::Endless || end > at) {
            self.found.items[value.item].end = end;
        }
        value.chain
    }

    /// Оригинал заходит в детей узла `body`, а у `def name = foo(…)` этот узел —
    /// сам вызов: в граф он не попадает.
    fn drop_body_call(&mut self, unit: &Unit, item: usize, at: usize) {
        if item >= self.found.items.len() || at == 0 || at > self.chains.len() {
            return;
        }
        let body = self.found.items[item].body;
        let last = at - 1;
        if last < body || self.chains[last] != body {
            return;
        }
        let closed = matches!(unit.punct(last), b')' | b'}') || unit.word(last) == END;
        let mut i = self.found.calls.len();
        while i > 0 && self.found.calls[i - 1].name >= body {
            i -= 1;
            if self.found.calls[i].chain == body {
                if closed || self.found.calls[i].name == last {
                    let _ = self.found.calls.remove(i);
                }
                return;
            }
        }
    }

    /// Закрыть `def name = …`, если оператор кончился на токене `at`.
    fn close_endless(&mut self, unit: &Unit, at: usize) {
        while self.top().shape == Shape::Endless {
            let item = self.top().item;
            self.drop_body_call(unit, item, at);
            let _ = self.pop(at, at);
        }
    }

    fn closing_bracket(&mut self, unit: &Unit, i: usize) -> usize {
        if self.brackets == 0 {
            return i;
        }
        self.close_endless(unit, i);
        while self.top().shape != Shape::Bracket {
            let _ = self.pop(i, i);
        }
        self.pop(i, i)
    }

    fn closing_word(&mut self, unit: &Unit, i: usize) -> usize {
        if self.words == 0 {
            return i;
        }
        self.close_endless(unit, i);
        while self.top().shape != Shape::Words {
            let _ = self.pop(i, i);
        }
        self.pop(i, i + 1)
    }

    /// Прочие токены до `to` — заголовок объявления.
    fn skip(&mut self, to: usize) {
        while self.chains.len() < to {
            self.chains.push(self.chains.len());
        }
    }

    fn step(&mut self, unit: &Unit, i: usize) -> usize {
        let word = unit.word(i);
        if word != 255 {
            return self.word(unit, i, word);
        }
        let mut chain = i;
        match unit.punct(i) {
            0 => {
                // Продолжение строки после вставки, соседние строки, тело heredoc.
                let tail =
                    i > 0 && !unit.fresh[i] && (unit.punct(i - 1) == b')' || unit.is_str(i - 1));
                let joint = i > 0 && (unit.is_joint(i) || unit.is_joint(i - 1));
                if joint || (tail && unit.is_str(i)) {
                    chain = self.chains[i - 1];
                }
            }
            NEWLINE | b';' => self.end_of_line(unit, i),
            b'(' | b'[' | b'{' => chain = self.opening(unit, i),
            b')' | b']' | b'}' => chain = self.closing_bracket(unit, i),
            b',' => self.top().comma = true,
            b'=' => self.assignment(unit, i),
            ARROW => self.top().lambda = i,
            b'.' | SAFE_DOT | SCOPE if i > 0 && !unit.fresh[i] => chain = self.chains[i - 1],
            b'|' => {
                // Конец параметров блока: `{ |a, b| …`.
                let top = self.top();
                if top.first && top.statement < i && unit.punct(top.statement) == b'|' {
                    top.statement = i + 1;
                    top.comma = false;
                }
            }
            _ => {}
        }
        self.chains.push(chain);
        i + 1
    }

    fn end_of_line(&mut self, unit: &Unit, i: usize) {
        self.close_endless(unit, i);
        self.statement(i, i + 1);
        let opens = i > 0 && matches!(unit.word(i - 1), DO | THEN | BEGIN);
        let top = self.top();
        if top.header {
            top.header = false;
            top.condition = false;
        } else if !opens {
            top.first = false;
        }
    }

    fn opening(&mut self, unit: &Unit, i: usize) -> usize {
        let nested = self.inside();
        let fresh = unit.fresh[i];
        let code = unit.punct(i);
        let before = if i > 0 { self.chains[i - 1] } else { i };
        let lambda = self.top().lambda;
        let mut value = frame(Shape::Bracket, i, i + 1, nested);
        if code == b'{' && lambda != NONE {
            self.top().lambda = NONE;
            value.chain = lambda;
        } else if code == b'(' && i > 0 && unit.punct(i - 1) == ARROW {
            value.nested = true;
        } else if i > 0 && unit.is_str(i - 1) && unit.adjoins(i) {
            // Вставка в строке.
            value.chain = before;
        } else if !fresh && i > 0 && (code == b'[' || unit.adjoins(i) || code == b'{') {
            value.chain = before;
            value.nested = nested || (code != b'[' && unit.word(i - 1) != RETURN);
        } else if i > 0 && (unit.punct(i - 1) == b'.' || unit.punct(i - 1) == SAFE_DOT) {
            value.chain = before;
            value.nested = true;
        }
        self.push(value);
        i
    }

    fn assignment(&mut self, unit: &Unit, i: usize) {
        if i == 0 || self.inside() {
            return;
        }
        let chain = self.chains[i - 1];
        let top = self.top();
        let several =
            top.comma || unit.punct(top.statement) == b'*' || unit.word(top.statement) == 255;
        let start = if several && top.statement < i && (top.comma || top.statement < chain) {
            top.statement
        } else {
            chain
        };
        // `begin a = 1 end.b = 2`: оригинал в левую часть не заходит.
        let mut count = self.found.variables.len();
        while count > 0 && self.found.variables[count - 1].start >= start {
            let _ = self.found.variables.pop();
            count -= 1;
        }
        let top = self.top();
        top.assigned = true;
        top.variable = count;
        self.found.variables.push(Variable {
            start,
            equals: i,
            end: NONE,
        });
    }

    fn word(&mut self, unit: &Unit, i: usize, code: u8) -> usize {
        if unit.is_callable(i) {
            let chain = self.name(unit, i, code);
            self.chains.push(chain);
            return i + 1;
        }
        // Модификатор стоит после выражения либо после `return`.
        let modifier = !unit.fresh[i] || (i > 0 && unit.word(i - 1) == RETURN);
        match code {
            DEF => return self.definition(unit, i),
            CLASS | MODULE => return self.class(unit, i, code),
            IF | WHILE if modifier => {
                self.close_endless(unit, i);
                self.statement(i, i + 1);
            }
            BEGIN | IF | WHILE | FOR | CASE => {
                let nested = self.inside();
                let mut value = frame(Shape::Words, i, i + 1, nested);
                value.condition = code == WHILE || code == FOR;
                value.header = code != BEGIN;
                value.first = code != BEGIN;
                self.push(value);
            }
            DO => self.block(i),
            END => {
                let chain = self.closing_word(unit, i);
                self.chains.push(chain);
                return i + 1;
            }
            THEN => {
                self.statement(i, i + 1);
                let top = self.top();
                top.header = false;
                top.first = false;
            }
            WHEN => self.clause(i),
            IN if !self.top().condition => {
                self.clause(i);
                if self.stops.is_empty() {
                    self.stops = pattern_ends(unit);
                }
                self.pattern = self.stops[i + 1];
            }
            AND => {
                self.close_endless(unit, i);
                self.statement(i, i + 1);
            }
            RESCUE if !modifier || (i > 0 && unit.ends_line(i - 1)) => {
                if modifier {
                    self.clause(i);
                }
            }
            _ => {}
        }
        self.chains.push(i);
        i + 1
    }

    /// `when …`, `in …`, `rescue …`: заголовок до конца строки либо `then`.
    fn clause(&mut self, i: usize) {
        self.statement(i, i + 1);
        let top = self.top();
        top.header = true;
        top.first = true;
    }

    fn block(&mut self, i: usize) {
        if self.top().condition {
            self.statement(i, i + 1);
            let top = self.top();
            top.condition = false;
            top.header = false;
            top.first = false;
            return;
        }
        let nested = self.inside();
        let before = if i > 0 { self.chains[i - 1] } else { i };
        let top = self.top();
        let lambda = top.lambda;
        let command = top.command;
        top.lambda = NONE;
        let mut value = frame(Shape::Words, before, i + 1, true);
        if lambda != NONE {
            value.chain = lambda;
            value.nested = nested;
        } else if command != NONE {
            value.chain = command;
        }
        self.push(value);
    }

    /// Имя: часть цепочки, вызов либо просто переменная.
    fn name(&mut self, unit: &Unit, i: usize, code: u8) -> usize {
        let member = unit.is_member(i);
        let scoped = i > 0 && unit.punct(i - 1) == SCOPE;
        let chain = if (member || scoped) && i >= 1 {
            self.chains[i - 1]
        } else {
            i
        };
        let command = unit.commands[i];
        let next = i + 1;
        let parentheses = unit.punct(next) == b'(' && unit.adjoins(next);
        let lambda = self.top().lambda != NONE;
        let loops = self.top().condition;
        let braces = unit.punct(next) == b'{' && !unit.fresh[next];
        // `foo bar do … end`: блок принадлежит `foo`.
        let free = !loops && self.top().command == NONE;
        let block = !lambda && (braces || (unit.word(next) == DO && free));
        let arguments = parentheses || command || block;
        let constant = code == CONSTANT;
        let called = if member || (scoped && !constant && chain != i) {
            true
        } else {
            arguments || code == SUFFIXED
        };
        if called && !(constant && !member && i < self.pattern) && !(lambda && !member) {
            self.found.calls.push(Call { name: i, chain });
        }
        if command {
            let top = self.top();
            if top.command == NONE {
                top.command = chain;
            }
        }
        chain
    }

    /// Где искать документацию объявления `i`: перед оператором, который с него
    /// начинается, в том числе перед `private def a`.
    fn documented(&mut self, unit: &Unit, i: usize) -> usize {
        let at = self.top().statement;
        let marked = at + 1 == i && unit.word(at) == 0;
        if at == i || marked { at } else { NONE }
    }

    fn definition(&mut self, unit: &Unit, i: usize) -> usize {
        let mut name = i + 1;
        let mut role = Role::Method;
        if name + 1 < unit.tokens.len() && unit.tokens[name].kind == Kind::Other {
            name += 2;
            role = Role::Singleton;
        }
        if unit.word(name) != METHOD_NAME {
            self.chains.push(i);
            return i + 1;
        }
        let documented = self.documented(unit, i);
        let first = self.top().first || documented != i;
        let mut extra = (NONE, NONE);
        let mut body = name + 1;
        if unit.punct(body) == b'(' && unit.close_of(body) != NONE {
            extra = (body, unit.close_of(body) + 1);
            body = extra.1;
        } else if unit.punct(body) != b'=' {
            let end = unit.line_end(body);
            if end > body {
                extra = (body, end);
            }
            body = end;
        }
        let endless = unit.punct(body) == b'=';
        if endless || (unit.ends_line(body) && body < unit.tokens.len()) {
            body += 1;
        }
        let item = Item {
            role,
            start: i,
            end: NONE,
            name: (name, name + 1),
            extra,
            body,
            documented,
            first,
        };
        self.found.items.push(item);
        let shape = if endless {
            Shape::Endless
        } else {
            Shape::Words
        };
        self.enter(shape, i, body);
        body
    }

    /// Войти в тело объявления, которое только что записано.
    fn enter(&mut self, shape: Shape, start: usize, body: usize) {
        let mut value = frame(shape, start, body, true);
        value.item = self.found.items.len() - 1;
        self.push(value);
        self.skip(body);
    }

    fn class(&mut self, unit: &Unit, i: usize, code: u8) -> usize {
        let documented = self.documented(unit, i);
        let first = self.top().first || documented != i;
        let mut name = (i + 1, i + 1);
        let mut extra = (NONE, NONE);
        if code == CLASS && slice_is_shift(unit, i + 1) {
            name = (i + 2, unit.line_end(i + 2));
        } else {
            name.1 = class_name_end(unit, name.0);
        }
        if name.0 >= name.1 {
            self.chains.push(i);
            return i + 1;
        }
        let mut body = name.1;
        if code == CLASS && unit.punct(body) == b'<' {
            extra = (body, unit.line_end(body));
            body = extra.1;
        }
        if unit.ends_line(body) && body < unit.tokens.len() {
            body += 1;
        }
        self.found.items.push(Item {
            role: Role::Class,
            start: i,
            end: NONE,
            name,
            extra,
            body,
            documented,
            first,
        });
        self.enter(Shape::Words, i, body);
        body
    }
}

/// Конец имени `A::B`, `self.class::C` с токена `from`.
fn class_name_end(unit: &Unit, from: usize) -> usize {
    let mut i = from;
    loop {
        let separator = unit.punct(i) == SCOPE || unit.punct(i) == b'.';
        if separator {
            i += 1;
        }
        if unit.word(i) == 255 || (i > from && !separator) {
            return i;
        }
        i += 1;
    }
}

/// `<<` после `class`.
fn slice_is_shift(unit: &Unit, i: usize) -> bool {
    unit.punct(i) == crate::tokens::OPERATOR
}

/// Концы образцов `in …`: для каждого токена — ближайший конец строки, `then`,
/// `if`, `and` справа; скобки пропускаются целиком.
fn pattern_ends(unit: &Unit) -> Vec<usize> {
    let count = unit.tokens.len();
    let mut stops = vec![count; count + 1];
    let mut i = count;
    while i > 0 {
        i -= 1;
        let close = unit.close_of(i);
        stops[i] = if unit.ends_line(i) || matches!(unit.word(i), THEN | IF | AND) {
            i
        } else if close == NONE {
            stops[i + 1]
        } else {
            stops[close + 1]
        };
    }
    stops
}

pub fn parse(source: &str) -> ParseResult {
    let lexed = lexer::tokenize(source);
    let pairs = match_brackets(&lexed.tokens, &[]);
    let unit = Unit {
        tokens: lexed.tokens.clone(),
        fresh: lexed.fresh.clone(),
        commands: lexed.commands.clone(),
        pairs,
    };
    let mut parser = Parser {
        frames: Vec::new(),
        brackets: 0,
        words: 0,
        chains: Vec::with_capacity(unit.tokens.len()),
        pattern: 0,
        stops: Vec::new(),
        found: Found::default(),
    };
    let mut root = frame(Shape::Root, 0, 0, false);
    root.first = false;
    parser.frames.push(root);
    let mut i = 0;
    while i < unit.tokens.len() {
        i = parser.step(&unit, i);
    }
    parser.close_endless(&unit, i);
    while !parser.frames.is_empty() {
        let _ = parser.pop(i, i);
    }
    emit(source, &unit, &lexed, &parser.found)
}

/// Комментарии подряд перед объявлением, в том числе в конце прошлой строки.
fn docstring(source: &str, unit: &Unit, lexed: &Lexed, item: Item) -> Option<String> {
    let first = item.documented;
    if first == NONE {
        return None;
    }
    let lowest = if first > 0 && !item.first && unit.punct(first - 1) == NEWLINE {
        first - 1
    } else {
        first
    };
    let to = lexed
        .comments
        .partition_point(|comment: &Comment| comment.before <= first);
    let mut from = to;
    while from > 0 && lexed.comments[from - 1].before >= lowest {
        from -= 1;
    }
    if from == to {
        return None;
    }
    let mut out = String::new();
    while from < to {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(slice(
            source,
            lexed.comments[from].start,
            lexed.comments[from].end,
        ));
        from += 1;
    }
    Some(out)
}

/// `class << self`, а не `class << объект`.
fn is_self_class(source: &str, unit: &Unit, item: Item) -> bool {
    slice_is_shift(unit, item.start + 1) && {
        let name = unit.bytes(item.name);
        slice(source, name.0, name.1) == "self"
    }
}

/// Для каждого объявления: стоит ли оно внутри `class << self` — если между ними нет
/// обычного класса.
fn singletons(items: &[Item], map: &Outline) -> Vec<bool> {
    let mut found: Vec<bool> = Vec::with_capacity(items.len());
    let mut i = 0;
    while i < items.len() {
        // Внешнее объявление начинается раньше, ответ для него уже есть.
        let parent = map.parent[i];
        found.push(if parent >= i {
            false
        } else if items[parent].role.is_method() {
            found[parent]
        } else {
            items[parent].role == Role::SelfClass
        });
        i += 1;
    }
    found
}

fn emit(source: &str, unit: &Unit, lexed: &Lexed, found: &Found) -> ParseResult {
    let lines = LineIndex::new(source);
    let mut result = ParseResult {
        lines_total: source.lines().count(),
        ..ParseResult::default()
    };
    let mut items: Vec<Item> = Vec::new();
    let mut spans: Vec<Span> = Vec::new();
    let mut is_class: Vec<bool> = Vec::new();
    for item in &found.items {
        if item.end != NONE {
            let mut item = *item;
            if item.role == Role::Class && is_self_class(source, unit, item) {
                item.role = Role::SelfClass;
            }
            items.push(item);
            let body_end = if item.end > item.body {
                item.end
            } else {
                item.body
            };
            spans.push(Span {
                start: item.start,
                end: item.end,
                head: NONE,
                head_end: NONE,
                body: item.body,
                body_end,
            });
            is_class.push(item.role == Role::Class);
        }
    }
    let map = outline(&spans, unit.tokens.len());
    let classes = map.classes(&is_class);
    let singletons = singletons(&items, &map);
    let mut i = 0;
    while i < items.len() {
        let item = items[i];
        if map.parent[i] == SKIPPED {
            i += 1;
            continue;
        }
        let start = token(&unit.tokens, item.start).start;
        let end = token(&unit.tokens, item.end - 1).end;
        let body = slice(source, start, end).to_string();
        let name = unit.text(source, item.name);
        let extra = if item.extra.0 == NONE {
            None
        } else {
            Some(unit.text(source, item.extra))
        };
        let docstring = docstring(source, unit, lexed, item);
        let hash = node_hash(&body);
        if item.role == Role::SelfClass {
            // Строки в индексе у неё нет, есть только методы.
        } else if item.role == Role::Class {
            result.classes.push(ParsedClass {
                name,
                line_start: lines.line_of(start),
                line_end: lines.line_of(end),
                bases: extra,
                docstring,
                body,
                node_hash: hash,
            });
        } else {
            let mut qualified_name = None;
            if classes[i] != NONE {
                let separator = if item.role == Role::Singleton || singletons[i] {
                    "."
                } else {
                    "#"
                };
                qualified_name = Some(format!(
                    "{}{}{}",
                    unit.owner(source, items[classes[i]].name),
                    separator,
                    name
                ));
            }
            result.functions.push(ParsedFunction {
                name,
                qualified_name,
                line_start: lines.line_of(start),
                line_end: lines.line_of(end),
                args: extra,
                return_type: None,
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
    for variable in &found.variables {
        if map.owner[variable.equals] == NONE {
            let end = variable.end.min(unit.tokens.len());
            let value = unit.text(source, (variable.equals + 1, end));
            result.variables.push(ParsedVariable {
                name: unit.text(source, (variable.start, variable.equals)),
                value: Some(truncate_200(value.as_str())),
                line: lines.line_of(unit.tokens[variable.start].start),
            });
        }
    }
    calls(source, unit, &items, found, &map, &lines, &mut result);
    result
}

fn calls(
    source: &str,
    unit: &Unit,
    items: &[Item],
    found: &Found,
    map: &Outline,
    lines: &LineIndex,
    result: &mut ParseResult,
) {
    let mut calls: Vec<CallSpan> = Vec::new();
    let mut imports: Vec<(usize, usize)> = Vec::new();
    for call in &found.calls {
        let owner = map.owner[call.name];
        if owner == SKIPPED {
            continue;
        }
        let callee = unit.text(source, (call.name, call.name + 1));
        let start = unit.tokens[call.chain].start;
        if matches!(callee.as_str(), "require" | "require_relative" | "load") {
            // Порядок обхода дерева: внешний вызов цепочки раньше внутреннего.
            imports.push((start, usize::MAX - call.name));
            continue;
        }
        let mut caller = "<module>".to_string();
        if owner != NONE && items[owner].role.is_method() {
            caller = unit.owner(source, items[owner].name);
        }
        calls.push(CallSpan {
            start,
            end: unit.tokens[call.name].end,
            caller,
            callee,
        });
    }
    imports.sort();
    // Концы аргументов, внутри которых стоит текущий вызов. Каждый хранит свой
    // текст целиком, поэтому вложенность ограничена, как у объявлений.
    let mut outer: Vec<usize> = Vec::new();
    for (start, after) in imports {
        let name = usize::MAX - after;
        while outer.last().is_some_and(|end: &usize| *end <= name) {
            let _ = outer.pop();
        }
        if outer.len() == MAX_IMPORTS {
            continue;
        }
        let argument = first_argument(unit, name);
        outer.push(match outer.last() {
            Some(last) => argument.1.min(*last),
            None => argument.1,
        });
        result.imports.push(ParsedImport {
            module: argument_text(source, unit, argument),
            name: None,
            alias: None,
            line: lines.line_of(start),
            kind: unit.text(source, (name, name + 1)),
        });
    }
    finish_calls(result, calls, lines);
}

/// Токены первого аргумента вызова; пусто, если его нет.
fn first_argument(unit: &Unit, name: usize) -> (usize, usize) {
    let mut from = name + 1;
    let parentheses = unit.punct(from) == b'(' && unit.adjoins(from);
    if parentheses {
        from += 1;
    } else if !unit.commands[name] {
        return (from, from);
    }
    let mut i = from;
    while i < unit.tokens.len() && i < from + MAX_ARGUMENT {
        let p = unit.punct(i);
        let word = unit.word(i);
        let stops =
            unit.ends_line(i) || matches!(word, IF | WHILE | AND | DO | THEN | RESCUE | END);
        if p == b',' || p == b')' || p == b']' || p == b'}' || (stops && !parentheses) {
            break;
        }
        let close = unit.close_of(i);
        i = if close == NONE { i + 1 } else { close + 1 };
    }
    while i > from && unit.punct(i - 1) == NEWLINE {
        i -= 1;
    }
    (from, i)
}

/// Текст аргумента без кавычек по краям.
fn argument_text(source: &str, unit: &Unit, argument: (usize, usize)) -> Option<String> {
    if argument.0 == argument.1 {
        return None;
    }
    let text = unit.text(source, argument);
    Some(
        text.trim_matches(|c: char| c == '"' || c == '\'')
            .to_string(),
    )
}
