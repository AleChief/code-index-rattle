//! Разбор Java: типы, методы, поля, импорты, вызовы.
//! Соответствует `parser/java.rs` оригинала.

use crate::c_lexer::lex;
use crate::chain::{Chain, RawCall, Span, finish_calls};
use crate::java_members::{
    declares_type, is_keyword, is_name, last_name, skip_angle, skip_annotation, skip_annotations,
    skip_dimensions, skip_modifiers, skip_named, skip_type, skip_type_list, statement_end,
};
use crate::token::{
    ARROW, Kind, MAX_OWNER, NONE, REFERENCE, Token, Tokens, cut, is_word, slice, text, value_text,
};
use ci_base::lines::LineIndex;
use ci_base::types::{
    ParseResult, ParsedClass, ParsedFunction, ParsedImport, ParsedVariable, node_hash,
};

/// Предел вложенности объявлений: текст каждого копируется целиком.
const MAX_NESTED: usize = 100;

/// Что открыло уровень скобок.
#[derive(Clone, Copy, PartialEq)]
enum Role {
    /// Верхний уровень файла.
    Top,
    /// Тело класса, перечисления, записи или анонимного класса.
    Class,
    Interface,
    /// Тело `@interface`.
    Annotation,
    /// Инструкции: тело метода, ветка, лямбда, `switch`.
    Block,
    /// `( ... )` вокруг выражения, условия или параметров лямбды.
    Group,
    /// Аргументы вызова.
    Call,
    /// Аргументы `new T(...)` или константы перечисления: дальше бывает тело.
    Creation,
    Index,
    /// `{ ... }` массива.
    Array,
}

#[derive(Clone, Copy)]
struct Level {
    role: Role,
    close: usize,
    chain: Chain,
    /// Ближайший класс и функция: номера в результате или `NONE`.
    class: usize,
    function: usize,
    /// Сколько объявлений снаружи.
    nested: usize,
    /// Следующая лексема начинает инструкцию (`Role::Block`).
    fresh: bool,
    /// Перечисление: ещё идут константы.
    constants: bool,
    /// Между `if`, `for` или `while` и инструкцией после их скобок.
    header: bool,
    /// В теле типа идёт значение поля или константы, а не новый член.
    value: bool,
    /// Между `case` и `:` или `->`.
    case: bool,
    /// Начало вызова и имя (`Role::Call`).
    call: Option<(usize, Span)>,
}

impl Level {
    fn new(role: Role, close: usize, outer: &Level) -> Level {
        Level {
            role,
            close,
            chain: Chain::new(),
            class: outer.class,
            function: outer.function,
            nested: outer.nested,
            fresh: true,
            constants: false,
            header: false,
            value: false,
            case: false,
            call: None,
        }
    }

    fn top() -> Level {
        Level {
            role: Role::Top,
            close: NONE,
            chain: Chain::new(),
            class: NONE,
            function: NONE,
            nested: 0,
            fresh: true,
            constants: false,
            header: false,
            value: false,
            case: false,
            call: None,
        }
    }

    /// Сейчас ожидается член типа.
    fn members(&self) -> bool {
        match self.role {
            Role::Top | Role::Class | Role::Interface | Role::Annotation => !self.value,
            _ => false,
        }
    }
}

struct State {
    result: ParseResult,
    calls: Vec<RawCall>,
    levels: Vec<Level>,
}

impl State {
    fn top(&mut self) -> &mut Level {
        let last = self.levels.len() - 1;
        &mut self.levels[last]
    }

    fn push(&mut self, role: Role, close: usize) {
        let last = self.levels.len() - 1;
        let level = Level::new(role, close, &self.levels[last]);
        self.levels.push(level);
    }
}

pub fn parse(source: &str) -> ParseResult {
    let tokens = lex(source, false);
    let lines = LineIndex::new(source);
    let mut state = State {
        result: ParseResult {
            lines_total: source.lines().count(),
            ..ParseResult::default()
        },
        calls: Vec::new(),
        levels: vec![Level::top()],
    };
    let mut at = 0;
    while at < tokens.len() {
        let token = tokens.at(at);
        drop_broken(&mut state, at, token);
        let next = step(source, &tokens, &lines, &mut state, at, token);
        at = if next > at { next } else { at + 1 };
    }
    let State {
        mut result, calls, ..
    } = state;
    result.calls = finish_calls(source, &lines, &result.functions, calls);
    result
}

/// Убирает уровни, оборванные чужой скобкой.
fn drop_broken(state: &mut State, at: usize, token: Token) {
    while state.levels.len() > 1 {
        let close = state.top().close;
        if close < at || (close == at && token.kind != Kind::Close) {
            state.levels.pop();
        } else {
            return;
        }
    }
}

fn step(
    source: &str,
    tokens: &Tokens,
    lines: &LineIndex,
    state: &mut State,
    at: usize,
    token: Token,
) -> usize {
    if token.kind == Kind::Close {
        return close(tokens, state, at, token);
    }
    if state.top().members() {
        let next = member(source, tokens, lines, state, at);
        // Иначе `at` оказалось началом инструкции на верхнем уровне файла.
        if next > at || state.top().members() {
            return next;
        }
    }
    match token.kind {
        Kind::Punct => punct(source, tokens, lines, state, at, token),
        Kind::Open => open(tokens, state, at, token),
        Kind::Ident => {
            let level = state.top();
            let fresh = level.fresh && level.role == Role::Block;
            level.fresh = false;
            if fresh {
                return statement(source, tokens, lines, state, at, token);
            }
            word(source, tokens, state, at, token)
        }
        _ => {
            let level = state.top();
            level.fresh = false;
            level.chain.begin(token.start, None);
            at + 1
        }
    }
}

/// Один член тела типа (или файла) начиная с `at`.
fn member(source: &str, tokens: &Tokens, lines: &LineIndex, state: &mut State, at: usize) -> usize {
    let mut next = skip_modifiers(source, tokens, at);
    if state.top().constants {
        return enum_constant(source, tokens, state, at, next);
    }
    if declares_type(source, tokens, next) {
        return declaration(source, tokens, lines, state, at, next);
    }
    if tokens.at(next).is_open(b'{') {
        state.push(Role::Block, tokens.partner(next));
        return next + 1;
    }
    let role = state.top().role;
    if role == Role::Top {
        if is_word(source, tokens.at(next), "import") {
            return import(source, tokens, lines, state, next);
        }
        if is_word(source, tokens.at(next), "package") {
            return statement_end(tokens, next);
        }
    }
    if tokens.at(next).is_punct(b'<') {
        next = skip_annotations(source, tokens, skip_angle(tokens, next));
    }
    if is_name(source, tokens.at(next)) {
        let after = tokens.at(next + 1);
        if after.is_open(b'(') && role != Role::Top {
            return method(source, tokens, lines, state, at, next, None);
        }
        if after.is_open(b'{') && role == Role::Class {
            // Краткий конструктор записи: `Point { ... }`.
            return compact_constructor(source, tokens, lines, state, at, next);
        }
    }
    let type_end = skip_type(source, tokens, next);
    let name = type_end;
    if type_end == next || !is_name(source, tokens.at(name)) {
        // Не объявление. Наверху это инструкция, в теле типа — ошибка в файле.
        if role == Role::Top && tokens.at(next).kind != Kind::Punct {
            state.top().value = true;
        }
        if role == Role::Top {
            return next;
        }
        // Отказ одинаков для каждого имени в `a.b.c`, кроме последнего.
        return last_name(source, tokens, next);
    }
    if tokens.at(name + 1).is_open(b'(') {
        let result = (tokens.at(next).start, tokens.at(type_end - 1).end);
        return method(source, tokens, lines, state, at, name, Some(result));
    }
    if role != Role::Top {
        field(source, tokens, lines, state, at, next, name);
    }
    // Вызовы, лямбды и анонимные классы в значении обходятся как обычный код.
    let level = state.top();
    level.value = true;
    level.chain = Chain::new();
    name
}

fn enum_constant(
    source: &str,
    tokens: &Tokens,
    state: &mut State,
    at: usize,
    name: usize,
) -> usize {
    if tokens.at(at).is_punct(b';') {
        state.top().constants = false;
        return at + 1;
    }
    if !is_name(source, tokens.at(name)) {
        // Модификаторы уже просмотрены, начинать с каждого из них заново незачем.
        return name.max(at + 1);
    }
    let next = tokens.at(name + 1);
    let role = if next.is_open(b'(') {
        Role::Creation
    } else if next.is_open(b'{') {
        Role::Class
    } else {
        return name + 1;
    };
    state.push(role, tokens.partner(name + 1));
    name + 2
}

/// Javadoc — комментарий `/** ... */` вплотную перед объявлением.
fn javadoc(source: &str, tokens: &Tokens, at: usize) -> Option<String> {
    let (start, end) = tokens.notes_before(at, at).last().copied()?;
    let comment = slice(source, start, end);
    if comment.starts_with("/**") {
        Some(String::from(comment))
    } else {
        None
    }
}

/// Объявление типа: `start_at` — начало с модификаторами, `keyword` — `class`,
/// `interface`, `enum`, `record` или `@` у `@interface`.
fn declaration(
    source: &str,
    tokens: &Tokens,
    lines: &LineIndex,
    state: &mut State,
    start_at: usize,
    keyword: usize,
) -> usize {
    let kind = if tokens.at(keyword).is_punct(b'@') {
        "@interface"
    } else {
        text(source, tokens.at(keyword))
    };
    let name_at = if kind == "@interface" {
        keyword + 2
    } else {
        keyword + 1
    };
    let mut at = name_at + 1;
    if tokens.at(at).is_punct(b'<') {
        at = skip_angle(tokens, at);
    }
    if tokens.at(at).is_open(b'(') {
        at = tokens.after(at);
    }
    let mut bases = String::new();
    if kind != "class" {
        bases.push_str(kind);
    }
    loop {
        let clause = tokens.at(at);
        if clause.kind != Kind::Ident {
            break;
        }
        let word = text(source, clause);
        let end = skip_type_list(source, tokens, at + 1);
        let parents = match word {
            "extends" => kind == "class" || kind == "interface",
            "implements" => kind != "interface",
            "permits" => false,
            _ => break,
        };
        if parents {
            if !bases.is_empty() {
                bases.push(' ');
            }
            bases.push_str(slice(source, clause.start, tokens.at(end - 1).end));
        }
        at = end;
    }
    if !tokens.at(at).is_open(b'{') {
        return at;
    }
    let nested = state.top().nested;
    if nested >= MAX_NESTED {
        return tokens.after(at);
    }
    state.top().chain.stop();
    let role = match kind {
        "interface" => Role::Interface,
        "@interface" => Role::Annotation,
        _ => Role::Class,
    };
    state.push(role, tokens.partner(at));
    let start = tokens.at(start_at).start;
    let end = tokens.group_end(at);
    let body = slice(source, start, end);
    let index = state.result.classes.len();
    state.result.classes.push(ParsedClass {
        name: String::from(text(source, tokens.at(name_at))),
        line_start: lines.line_of(start),
        line_end: lines.line_of(end),
        bases: if bases.is_empty() { None } else { Some(bases) },
        docstring: javadoc(source, tokens, start_at),
        node_hash: node_hash(body),
        body: String::from(body),
    });
    let level = state.top();
    level.class = index;
    level.nested = nested + 1;
    level.constants = kind == "enum";
    at + 1
}

/// Метод или конструктор; `result` — границы типа результата.
fn method(
    source: &str,
    tokens: &Tokens,
    lines: &LineIndex,
    state: &mut State,
    start_at: usize,
    name_at: usize,
    result: Option<Span>,
) -> usize {
    let open = name_at + 1;
    let mut at = skip_dimensions(source, tokens, tokens.after(open));
    if is_word(source, tokens.at(at), "throws") {
        at = skip_type_list(source, tokens, at + 1);
    }
    // `String value() default "x";` — элемент `@interface`: параметров у него нет, а
    // значение по умолчанию входит в текст, но вызовов из него нет.
    let element = state.top().role == Role::Annotation;
    if element {
        at = statement_end(tokens, at);
    }
    let has_body = !element && tokens.at(at).is_open(b'{');
    let end = if has_body {
        tokens.group_end(at)
    } else if tokens.at(at).is_punct(b';') {
        tokens.at(at).end
    } else {
        tokens.at(at - 1).end
    };
    let nested = state.top().nested;
    if nested >= MAX_NESTED {
        return if has_body { tokens.after(at) } else { at + 1 };
    }
    let start = tokens.at(start_at).start;
    let body = slice(source, start, end);
    let name = String::from(text(source, tokens.at(name_at)));
    let qualified_name = qualified(state, name.as_str());
    let index = state.result.functions.len();
    state.result.functions.push(ParsedFunction {
        name,
        qualified_name,
        line_start: lines.line_of(start),
        line_end: lines.line_of(end),
        args: if element {
            None
        } else {
            let list = slice(source, tokens.at(open).start, tokens.group_end(open));
            Some(String::from(list))
        },
        return_type: result.map(|span: Span| String::from(slice(source, span.0, span.1))),
        docstring: javadoc(source, tokens, start_at),
        node_hash: node_hash(body),
        body: String::from(body),
        ..ParsedFunction::default()
    });
    if !has_body {
        return at + usize::from(tokens.at(at).is_punct(b';'));
    }
    state.push(Role::Block, tokens.partner(at));
    let level = state.top();
    level.function = index;
    level.nested = nested + 1;
    at + 1
}

/// Краткий конструктор записи `Point { ... }`: параметров и результата нет.
fn compact_constructor(
    source: &str,
    tokens: &Tokens,
    lines: &LineIndex,
    state: &mut State,
    start_at: usize,
    name_at: usize,
) -> usize {
    let at = name_at + 1;
    let nested = state.top().nested;
    if nested >= MAX_NESTED {
        return tokens.after(at);
    }
    let start = tokens.at(start_at).start;
    let end = tokens.group_end(at);
    let body = slice(source, start, end);
    let name = String::from(text(source, tokens.at(name_at)));
    let index = state.result.functions.len();
    state.result.functions.push(ParsedFunction {
        qualified_name: qualified(state, name.as_str()),
        name,
        line_start: lines.line_of(start),
        line_end: lines.line_of(end),
        docstring: javadoc(source, tokens, start_at),
        node_hash: node_hash(body),
        body: String::from(body),
        ..ParsedFunction::default()
    });
    state.push(Role::Block, tokens.partner(at));
    let level = state.top();
    level.function = index;
    level.nested = nested + 1;
    at + 1
}

/// Имя метода вместе с ближайшим классом.
fn qualified(state: &State, name: &str) -> Option<String> {
    let class = state.levels[state.levels.len() - 1].class;
    let class = state.result.classes.get(class)?;
    Some(format!("{}.{}", cut(class.name.as_str(), MAX_OWNER), name))
}

/// Поле класса или константа интерфейса. В результат идут константы и поля `static` и
/// `final`; вызовы из значений собирает общий обход.
fn field(
    source: &str,
    tokens: &Tokens,
    lines: &LineIndex,
    state: &mut State,
    start_at: usize,
    type_at: usize,
    name_at: usize,
) {
    let start = tokens.at(start_at).start;
    // В интерфейсе `static final` подразумевается.
    let mut constant = state.top().role != Role::Class;
    if !constant && type_at > start_at {
        let modifiers = slice(source, start, tokens.at(type_at - 1).end);
        constant = modifiers.contains("static") || modifiers.contains("final");
    }
    if !constant {
        return;
    }
    let line = lines.line_of(start);
    let end = statement_end(tokens, name_at);
    let mut at = name_at;
    while at < end {
        at = declarator(source, tokens, state, at, end, line);
    }
}

/// Одна переменная `name [] = value`; возвращает место за запятой.
fn declarator(
    source: &str,
    tokens: &Tokens,
    state: &mut State,
    from: usize,
    end: usize,
    line: usize,
) -> usize {
    let name_at = from;
    let mut at = skip_dimensions(source, tokens, name_at + 1);
    let mut value = None;
    if tokens.at(at).is_punct(b'=') {
        let first = at + 1;
        at = first;
        while at < end && !tokens.at(at).is_punct(b',') {
            at = value_step(source, tokens, at);
        }
        let last = if at < end { at } else { end };
        if last > first {
            let text = slice(source, tokens.at(first).start, tokens.at(last - 1).end);
            value = Some(value_text(text));
        }
    }
    while at < end && !tokens.at(at).is_punct(b',') {
        at += 1;
    }
    if is_name(source, tokens.at(name_at)) {
        let name = String::from(text(source, tokens.at(name_at)));
        state
            .result
            .variables
            .push(ParsedVariable { name, value, line });
    }
    at + 1
}

/// Шаг по значению поля: запятые в скобках и в аргументах типа его не делят.
fn value_step(source: &str, tokens: &Tokens, at: usize) -> usize {
    let token = tokens.at(at);
    if token.kind == Kind::Open {
        return tokens.after(at);
    }
    if is_word(source, token, "new") {
        let start = skip_annotations(source, tokens, at + 1);
        let end = skip_named(source, tokens, start);
        return if end > at { end } else { at + 1 };
    }
    if token.is_punct(b'<') {
        // `Foo.<A, B>bar()` и `Foo<A, B>::new`, но не сравнение.
        let end = skip_angle(tokens, at);
        let explicit = at > 0 && tokens.at(at - 1).is_punct(b'.');
        if end > at && (explicit || tokens.at(end).is_punct(REFERENCE)) {
            return end;
        }
    }
    at + 1
}

/// `import a.b.C;` и `import a.b.*;`. Вид всегда `import`: поля `static` в
/// грамматике нет, и оригинал статический импорт не отличает.
fn import(source: &str, tokens: &Tokens, lines: &LineIndex, state: &mut State, at: usize) -> usize {
    let mut first = at + 1;
    if is_word(source, tokens.at(first), "static") {
        first += 1;
    }
    let end = statement_end(tokens, first);
    let mut last = first;
    // `import module a.b;` грамматике незнаком, и слово остаётся частью пути.
    if is_word(source, tokens.at(first), "module") && tokens.at(first + 1).kind == Kind::Ident {
        last += 1;
    }
    if tokens.at(last).kind == Kind::Ident {
        last += 1;
        while tokens.at(last).is_punct(b'.') && tokens.at(last + 1).kind == Kind::Ident {
            last += 2;
        }
    }
    if last == first {
        return end;
    }
    let mut path = String::from(slice(
        source,
        tokens.at(first).start,
        tokens.at(last - 1).end,
    ));
    if tokens.at(last).is_punct(b'.') && tokens.at(last + 1).is_punct(b'*') {
        path.push_str(".*");
    }
    let (module, name) = match path.rfind('.') {
        Some(dot) => (
            Some(String::from(slice(path.as_str(), 0, dot))),
            String::from(slice(path.as_str(), dot + 1, path.len())),
        ),
        None => (None, path),
    };
    state.result.imports.push(ParsedImport {
        module,
        name: Some(name),
        alias: None,
        line: lines.line_of(tokens.at(at).start),
        kind: String::from("import"),
    });
    end
}

/// Начало инструкции: здесь бывает локальный класс и `yield`.
fn statement(
    source: &str,
    tokens: &Tokens,
    lines: &LineIndex,
    state: &mut State,
    at: usize,
    token: Token,
) -> usize {
    let next = skip_modifiers(source, tokens, at);
    if declares_type(source, tokens, next) {
        return declaration(source, tokens, lines, state, at, next);
    }
    if next > at {
        return next;
    }
    if text(source, token) == "yield" {
        let after = tokens.at(at + 1);
        let value = match after.kind {
            Kind::Ident | Kind::Number | Kind::Text => true,
            Kind::Open => after.op == b'(' && holds_operand(tokens, at + 1),
            _ => false,
        };
        if value {
            state.top().chain.stop();
            return at + 1;
        }
    }
    word(source, tokens, state, at, token)
}

/// `yield (x)` — инструкция, а `yield()` и `yield(x, y)` — вызовы метода.
fn holds_operand(tokens: &Tokens, open: usize) -> bool {
    if tokens.at(tokens.after(open)).is_punct(ARROW) {
        return true;
    }
    let close = tokens.partner(open);
    let mut at = open + 1;
    while at < close && !tokens.at(at).is_punct(b',') {
        at = if tokens.at(at).kind == Kind::Open {
            tokens.after(at)
        } else {
            at + 1
        };
    }
    at >= close && close > open + 1
}

fn word(source: &str, tokens: &Tokens, state: &mut State, at: usize, token: Token) -> usize {
    let word = text(source, token);
    let level = state.top();
    if level.chain.active && level.chain.dot {
        match word {
            "new" => return creation(source, tokens, state, at),
            "class" | "this" | "super" => level.chain.value(),
            _ => level.chain.member(token.start, token.end),
        }
        return at + 1;
    }
    match word {
        "new" => {
            level.chain.begin(token.start, None);
            // `Foo::new` ничего не создаёт.
            if at > 0 && tokens.at(at - 1).is_punct(REFERENCE) {
                return at + 1;
            }
            creation(source, tokens, state, at)
        }
        "if" | "for" | "while" => {
            level.chain.stop();
            level.header = true;
            at + 1
        }
        "else" | "do" => {
            level.chain.stop();
            level.fresh = true;
            at + 1
        }
        "this" | "super" | "true" | "false" | "null" => {
            level.chain.begin(token.start, None);
            at + 1
        }
        "case" | "instanceof" => {
            level.chain.stop();
            if word == "case" {
                level.case = true;
            }
            // Образец записи `Point(int x, var y)` похож на вызов.
            let start = skip_modifiers(source, tokens, at + 1);
            let end = skip_named(source, tokens, start);
            if end > start && tokens.at(end).is_open(b'(') {
                level.chain.begin(token.start, None);
                return tokens.after(end);
            }
            start
        }
        "when" if level.case && level.chain.active => {
            level.chain.stop();
            at + 1
        }
        _ => {
            if is_keyword(word) {
                level.chain.stop();
            } else {
                level.chain.begin_name(token.start, token.end);
            }
            at + 1
        }
    }
}

/// `new T(...)`, `new T[...]`: цепочка уже начата.
fn creation(source: &str, tokens: &Tokens, state: &mut State, at: usize) -> usize {
    state.top().chain.value();
    let mut next = skip_annotations(source, tokens, at + 1);
    if tokens.at(next).is_punct(b'<') {
        next = skip_annotations(source, tokens, skip_angle(tokens, next));
    }
    next = skip_named(source, tokens, next);
    if tokens.at(next).is_open(b'(') {
        state.push(Role::Creation, tokens.partner(next));
        return next + 1;
    }
    if next > at { next } else { at + 1 }
}

fn punct(
    source: &str,
    tokens: &Tokens,
    lines: &LineIndex,
    state: &mut State,
    at: usize,
    token: Token,
) -> usize {
    let level = state.top();
    match token.op {
        b'.' if level.chain.active => {
            level.chain.dot = true;
            return at + 1;
        }
        b'<' if level.chain.active && level.chain.dot => {
            // `foo.<T>bar()`: аргументы типа цепочку не обрывают.
            let end = skip_angle(tokens, at);
            return if end > at { end } else { at + 1 };
        }
        b'@' => {
            if level.fresh && level.role == Role::Block {
                level.fresh = false;
                return statement(source, tokens, lines, state, at, token);
            }
            level.chain.stop();
            return skip_annotation(tokens, at);
        }
        b';' => {
            level.value = false;
            level.fresh = true;
        }
        b':' | ARROW => {
            level.case = false;
            level.fresh = true;
        }
        _ => level.fresh = false,
    }
    level.chain.stop();
    at + 1
}

fn open(tokens: &Tokens, state: &mut State, at: usize, token: Token) -> usize {
    let close = tokens.partner(at);
    let level = state.top();
    level.fresh = false;
    match token.op {
        b'(' => {
            if level.chain.active && !level.chain.dot && level.chain.name.is_some() {
                let start = level.chain.start;
                let call = level.chain.name.map(|name: Span| (start, name));
                state.push(Role::Call, close);
                state.top().call = call;
            } else {
                level.chain.begin(token.start, None);
                state.push(Role::Group, close);
            }
        }
        b'[' => {
            if !level.chain.active {
                level.chain.begin(token.start, None);
            }
            state.push(Role::Index, close);
        }
        _ => {
            if level.role == Role::Array || opens_array(tokens, at) {
                state.push(Role::Array, close);
            } else {
                level.chain.stop();
                state.push(Role::Block, close);
            }
        }
    }
    at + 1
}

/// `= {` и `new T[] {` начинают массив, всё остальное — блок.
fn opens_array(tokens: &Tokens, at: usize) -> bool {
    if at == 0 {
        return false;
    }
    let before = tokens.at(at - 1);
    before.is_punct(b'=') || before.is_close(b']')
}

fn close(tokens: &Tokens, state: &mut State, at: usize, token: Token) -> usize {
    let mut inner: Option<Level> = None;
    while state.levels.len() > 1 && state.top().close == at {
        inner = state.levels.pop();
    }
    let level = state.top();
    let Some(closed) = inner else {
        level.chain.stop();
        return at + 1;
    };
    match closed.role {
        Role::Call => {
            level.chain.value();
            if let Some((start, name)) = closed.call {
                let caller = closed.function;
                state.calls.push(RawCall {
                    start,
                    end: token.end,
                    caller,
                    name,
                });
            }
        }
        Role::Creation => {
            level.chain.value();
            let next = at + 1;
            if tokens.at(next).is_open(b'{') {
                state.push(Role::Class, tokens.partner(next));
                return next + 1;
            }
        }
        Role::Group if level.header => {
            level.chain.stop();
            level.header = false;
            level.fresh = true;
        }
        Role::Group | Role::Index | Role::Array => level.chain.value(),
        Role::Class if level.chain.active => level.chain.value(),
        _ => {
            level.chain.stop();
            level.fresh = true;
            if level.role == Role::Top {
                level.value = false;
            }
        }
    }
    at + 1
}
