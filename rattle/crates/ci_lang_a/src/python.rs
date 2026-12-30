//! Разбор Python: блоки по отступам, объявления, импорты, вызовы.
//! Соответствует `parser/python.rs` оригинала.

use crate::chain::{RawCall, Span, finish_calls};
use crate::python_calls::{ends_operand, expression};
use crate::python_lexer::lex;
use crate::token::{
    ARROW, AUGMENTED, ELLIPSIS, Kind, MAX_MODULE, MAX_OWNER, NONE, Token, Tokens, cut, is_word,
    slice, text, value_text,
};
use ci_base::lines::LineIndex;
use ci_base::types::{
    ParseResult, ParsedClass, ParsedFunction, ParsedImport, ParsedVariable, node_hash,
};

/// Предел вложенности объявлений друг в друга. Тело каждого копируется целиком,
/// поэтому без предела файл из одних вложенных `def` занял бы память квадратично.
const MAX_NESTED: usize = 100;

/// Чьё это тело.
#[derive(Clone, Copy, PartialEq)]
enum Owner {
    Plain,
    /// Тело `match`: его инструкции — ветки `case`.
    Match,
    Function,
    Class,
}

/// Открытый блок и то, что надо вернуть на место, когда он закроется.
#[derive(Clone, Copy)]
struct Block {
    indent: usize,
    /// Тело на строке заголовка: `if x: return`.
    inline: bool,
    owner: Owner,
    /// Номер функции или класса в результате.
    index: usize,
    start: usize,
    outer_class: usize,
    outer_function: usize,
}

pub struct State {
    result: ParseResult,
    pub calls: Vec<RawCall>,
    blocks: Vec<Block>,
    /// Ближайший класс и функция: номера в результате или `NONE`.
    class: usize,
    pub function: usize,
    /// Сколько открыто функций и классов.
    nested: usize,
    /// Конец последней разобранной лексемы, байт: здесь кончаются блоки.
    pub last_end: usize,
}

pub fn parse(source: &str) -> ParseResult {
    let tokens = lex(source);
    let lines = LineIndex::new(source);
    let mut state = State {
        result: ParseResult {
            lines_total: source.lines().count(),
            ..ParseResult::default()
        },
        calls: Vec::new(),
        blocks: Vec::new(),
        class: NONE,
        function: NONE,
        nested: 0,
        last_end: 0,
    };
    module(source, &tokens, &lines, &mut state);
    while !state.blocks.is_empty() {
        close_block(source, &lines, &mut state);
    }
    let State {
        mut result, calls, ..
    } = state;
    result.calls = finish_calls(source, &lines, &result.functions, calls);
    result
}

fn module(source: &str, tokens: &Tokens, lines: &LineIndex, state: &mut State) {
    let mut at = 0;
    let mut line_start = true;
    // Первая значимая лексема не левее `at`: её отступ решает судьбу блоков.
    let mut next = 0;
    while at < tokens.len() {
        let token = tokens.at(at);
        if line_start {
            while next < at || is_blank(tokens.at(next)) {
                next += 1;
            }
            dedent(source, lines, state, token, tokens.at(next));
        }
        match token.kind {
            Kind::Comment => {
                state.last_end = token.end;
                at += 1;
            }
            Kind::Newline => {
                while matches!(state.blocks.last(), Some(block) if block.inline) {
                    close_block(source, lines, state);
                }
                line_start = true;
                at += 1;
            }
            Kind::Punct if token.op == b';' => {
                state.last_end = token.end;
                line_start = false;
                at += 1;
            }
            _ => {
                line_start = false;
                let end = statement(source, tokens, lines, state, at);
                // Разбор обязан двигаться вперёд на любом мусоре.
                at = if end > at { end } else { at + 1 };
            }
        }
    }
}

fn is_blank(token: Token) -> bool {
    token.kind == Kind::Comment || token.kind == Kind::Newline
}

/// Закрывает блоки перед строкой. Комментарий остаётся в блоке, если стоит не
/// левее его тела или если код блока за ним ещё продолжается.
fn dedent(source: &str, lines: &LineIndex, state: &mut State, token: Token, next: Token) {
    if token.kind == Kind::Newline {
        return;
    }
    while let Some(block) = state.blocks.last() {
        let indent = block.indent;
        if next.indent >= indent || (token.kind == Kind::Comment && token.indent >= indent) {
            return;
        }
        close_block(source, lines, state);
    }
}

fn close_block(source: &str, lines: &LineIndex, state: &mut State) {
    let Some(block) = state.blocks.pop() else {
        return;
    };
    let end = if state.last_end > block.start {
        state.last_end
    } else {
        block.start
    };
    if block.owner == Owner::Function || block.owner == Owner::Class {
        state.nested -= 1;
        let body = slice(source, block.start, end);
        let line_end = lines.line_of(end);
        if block.owner == Owner::Function {
            if let Some(function) = state.result.functions.get_mut(block.index) {
                function.line_end = line_end;
                function.node_hash = node_hash(body);
                function.body = String::from(body);
            }
        } else if let Some(class) = state.result.classes.get_mut(block.index) {
            class.line_end = line_end;
            class.node_hash = node_hash(body);
            class.body = String::from(body);
        }
    }
    state.class = block.outer_class;
    state.function = block.outer_function;
}

/// Одна инструкция или заголовок составной; возвращает номер следующей лексемы.
fn statement(
    source: &str,
    tokens: &Tokens,
    lines: &LineIndex,
    state: &mut State,
    at: usize,
) -> usize {
    let token = tokens.at(at);
    if token.kind != Kind::Ident {
        if state.blocks.is_empty() {
            module_variable(source, tokens, lines, state, at);
        }
        return expression(source, tokens, state, at, false);
    }
    match text(source, token) {
        "def" => function(source, tokens, lines, state, at, at),
        "async" if is_word(source, tokens.at(at + 1), "def") => {
            function(source, tokens, lines, state, at, at + 1)
        }
        "class" => class(source, tokens, lines, state, at),
        "if" | "while" | "for" | "with" | "elif" | "else" | "try" | "except" | "finally"
        | "async"
            if ends_operand(source, tokens, at) =>
        {
            // Звёздочка в `except* E(1)` — часть слова, а не распаковка.
            let group = is_word(source, token, "except") && tokens.at(at + 1).is_punct(b'*');
            let from = if group { at + 2 } else { at + 1 };
            let colon = expression(source, tokens, state, from, true);
            suite(
                source,
                tokens,
                lines,
                state,
                colon,
                Owner::Plain,
                NONE,
                token.start,
            )
        }
        "match" if opens_match(source, tokens, at) => {
            let colon = expression(source, tokens, state, at + 1, true);
            suite(
                source,
                tokens,
                lines,
                state,
                colon,
                Owner::Match,
                NONE,
                token.start,
            )
        }
        "case" if matches!(state.blocks.last(), Some(block) if block.owner == Owner::Match) => {
            let guard = case_pattern(source, tokens, at + 1);
            let colon = if is_word(source, tokens.at(guard), "if") {
                expression(source, tokens, state, guard + 1, true)
            } else {
                guard
            };
            suite(
                source,
                tokens,
                lines,
                state,
                colon,
                Owner::Plain,
                NONE,
                token.start,
            )
        }
        "import" => import(source, tokens, lines, state, at),
        "from" => from_import(source, tokens, lines, state, at),
        _ => {
            if state.blocks.is_empty() && !ends_operand(source, tokens, at) {
                module_variable(source, tokens, lines, state, at);
            }
            expression(source, tokens, state, at, false)
        }
    }
}

/// Тело после заголовка; `colon` — номер лексемы, где ждали двоеточие.
#[allow(clippy::too_many_arguments)]
fn suite(
    source: &str,
    tokens: &Tokens,
    lines: &LineIndex,
    state: &mut State,
    colon: usize,
    owner: Owner,
    index: usize,
    start: usize,
) -> usize {
    let mut at = colon;
    if tokens.at(at).is_punct(b':') {
        state.last_end = tokens.at(at).end;
        at += 1;
    } else if owner == Owner::Plain || owner == Owner::Match {
        // Заголовок без двоеточия — ошибка в файле, тела у него нет.
        return at;
    }
    while tokens.at(at).kind == Kind::Comment {
        state.last_end = tokens.at(at).end;
        at += 1;
    }
    let ends_line = tokens.at(at).kind == Kind::Newline || tokens.at(at).kind == Kind::End;
    let mut first = at;
    while is_blank(tokens.at(first)) {
        first += 1;
    }
    let indent = tokens.at(first).indent;
    // У тела на строке заголовка отступ внешнего блока, поэтому хватает верхнего.
    let current = match state.blocks.last() {
        Some(block) => block.indent,
        None => 0,
    };
    let empty = ends_line && (indent <= current || tokens.at(first).kind == Kind::End);
    if !empty {
        let docstring = docstring(source, tokens, first);
        if owner == Owner::Function {
            if let Some(function) = state.result.functions.get_mut(index) {
                function.docstring = docstring;
            }
        } else if owner == Owner::Class
            && let Some(class) = state.result.classes.get_mut(index)
        {
            class.docstring = docstring;
        }
    }
    state.blocks.push(Block {
        indent: if ends_line { indent } else { current },
        inline: !ends_line,
        owner,
        index,
        start,
        outer_class: state.class,
        outer_function: state.function,
    });
    if owner == Owner::Function {
        state.function = index;
        state.nested += 1;
    } else if owner == Owner::Class {
        state.class = index;
        state.nested += 1;
    }
    if empty {
        close_block(source, lines, state);
    }
    at
}

/// Docstring — первая инструкция тела, если её первое выражение — строка.
fn docstring(source: &str, tokens: &Tokens, first: usize) -> Option<String> {
    let mut at = first;
    let mut end = 0;
    loop {
        let token = tokens.at(at);
        if token.kind == Kind::Text {
            end = token.end;
            at += 1;
        } else if token.is_open(b'"') {
            end = tokens.group_end(at);
            at = tokens.after(at);
        } else {
            break;
        }
    }
    if at == first {
        return None;
    }
    let token = tokens.at(at);
    let ends = match token.kind {
        Kind::Newline | Kind::End | Kind::Comment => true,
        Kind::Punct => token.op == b';' || token.op == b',',
        _ => false,
    };
    if !ends {
        return None;
    }
    Some(String::from(slice(source, tokens.at(first).start, end)))
}

fn function(
    source: &str,
    tokens: &Tokens,
    lines: &LineIndex,
    state: &mut State,
    start_at: usize,
    def_at: usize,
) -> usize {
    let name = tokens.at(def_at + 1);
    if name.kind != Kind::Ident {
        return expression(source, tokens, state, def_at + 1, false);
    }
    // Значения параметров и аннотации вычисляет тот, кто выполняет `def`.
    expression(source, tokens, state, def_at + 2, true);
    let mut at = def_at + 2;
    if tokens.at(at).is_open(b'[') {
        at = tokens.after(at);
    }
    let mut args = None;
    if tokens.at(at).is_open(b'(') {
        args = Some(String::from(slice(
            source,
            tokens.at(at).start,
            tokens.group_end(at),
        )));
        at = tokens.after(at);
    }
    let mut return_type = None;
    if tokens.at(at).is_punct(ARROW) {
        let from = at + 1;
        at = header_end(source, tokens, from);
        if at > from {
            let (start, end) = (tokens.at(from).start, tokens.at(at - 1).end);
            return_type = Some(String::from(slice(source, start, end)));
        }
    } else {
        at = header_end(source, tokens, at);
    }
    let start = tokens.at(start_at).start;
    if state.nested >= MAX_NESTED {
        return suite(source, tokens, lines, state, at, Owner::Plain, NONE, start);
    }
    let name = String::from(text(source, name));
    let qualified_name = state
        .result
        .classes
        .get(state.class)
        .map(|class: &ParsedClass| format!("{}.{}", cut(class.name.as_str(), MAX_OWNER), name));
    let index = state.result.functions.len();
    state.result.functions.push(ParsedFunction {
        name,
        qualified_name,
        line_start: lines.line_of(start),
        args,
        return_type,
        is_async: start_at != def_at,
        ..ParsedFunction::default()
    });
    state.last_end = tokens.at(at - 1).end;
    suite(
        source,
        tokens,
        lines,
        state,
        at,
        Owner::Function,
        index,
        start,
    )
}

fn class(
    source: &str,
    tokens: &Tokens,
    lines: &LineIndex,
    state: &mut State,
    start_at: usize,
) -> usize {
    let name = tokens.at(start_at + 1);
    if name.kind != Kind::Ident {
        return expression(source, tokens, state, start_at + 1, false);
    }
    expression(source, tokens, state, start_at + 2, true);
    let mut at = start_at + 2;
    if tokens.at(at).is_open(b'[') {
        at = tokens.after(at);
    }
    let mut bases = None;
    if tokens.at(at).is_open(b'(') {
        bases = Some(String::from(slice(
            source,
            tokens.at(at).start,
            tokens.group_end(at),
        )));
        at = tokens.after(at);
    }
    at = header_end(source, tokens, at);
    let start = tokens.at(start_at).start;
    if state.nested >= MAX_NESTED {
        return suite(source, tokens, lines, state, at, Owner::Plain, NONE, start);
    }
    let index = state.result.classes.len();
    state.result.classes.push(ParsedClass {
        name: String::from(text(source, name)),
        line_start: lines.line_of(start),
        bases,
        ..ParsedClass::default()
    });
    state.last_end = tokens.at(at - 1).end;
    suite(source, tokens, lines, state, at, Owner::Class, index, start)
}

/// Двоеточие, которое кончает заголовок `def` или `class`, либо конец строки.
fn header_end(source: &str, tokens: &Tokens, from: usize) -> usize {
    let mut at = from;
    let mut lambdas = 0;
    loop {
        let token = tokens.at(at);
        match token.kind {
            Kind::Newline | Kind::End | Kind::Comment => return at,
            Kind::Open => {
                at = tokens.after(at);
                continue;
            }
            Kind::Punct if token.op == b':' => {
                if lambdas == 0 {
                    return at;
                }
                lambdas -= 1;
            }
            Kind::Ident if text(source, token) == "lambda" => lambdas += 1,
            _ => {}
        }
        at += 1;
    }
}

/// `match` — мягкое ключевое слово: это инструкция, только если строка кончается
/// двоеточием, а следующая начинается с `case`.
fn opens_match(source: &str, tokens: &Tokens, at: usize) -> bool {
    let colon = header_end(source, tokens, at + 1);
    if colon == at + 1 || !tokens.at(colon).is_punct(b':') {
        return false;
    }
    let mut next = tokens.skip_comments(colon + 1);
    if tokens.at(next).kind != Kind::Newline {
        return false;
    }
    while is_blank(tokens.at(next)) {
        next += 1;
    }
    is_word(source, tokens.at(next), "case")
}

/// Образец `case`: вызовов в нём нет, `Point(x)` — это образец класса.
/// Возвращает номер `if` или двоеточия.
fn case_pattern(source: &str, tokens: &Tokens, from: usize) -> usize {
    let mut at = from;
    loop {
        let token = tokens.at(at);
        match token.kind {
            Kind::Newline | Kind::End => return at,
            Kind::Open => {
                at = tokens.after(at);
                continue;
            }
            Kind::Punct if token.op == b':' => return at,
            Kind::Ident if text(source, token) == "if" => return at,
            _ => {}
        }
        at += 1;
    }
}

/// Конец имени с точками: `os.path`.
fn dotted_end(tokens: &Tokens, from: usize) -> usize {
    let mut at = from;
    if tokens.at(at).kind != Kind::Ident {
        return at;
    }
    at += 1;
    while tokens.at(at).is_punct(b'.') && tokens.at(at + 1).kind == Kind::Ident {
        at += 2;
    }
    at
}

/// Одно импортируемое имя с псевдонимом: границы имени, псевдоним, конец.
fn import_name(source: &str, tokens: &Tokens, from: usize) -> (Span, Option<String>, usize) {
    let end = dotted_end(tokens, from);
    let last = if end > from { end - 1 } else { from };
    let name = (tokens.at(from).start, tokens.at(last).end);
    if is_word(source, tokens.at(end), "as") && tokens.at(end + 1).kind == Kind::Ident {
        let alias = String::from(text(source, tokens.at(end + 1)));
        return (name, Some(alias), end + 2);
    }
    (name, None, end)
}

fn import(
    source: &str,
    tokens: &Tokens,
    lines: &LineIndex,
    state: &mut State,
    start_at: usize,
) -> usize {
    let line = lines.line_of(tokens.at(start_at).start);
    let mut at = start_at + 1;
    while tokens.at(at).kind == Kind::Ident {
        let (name, alias, end) = import_name(source, tokens, at);
        state.result.imports.push(ParsedImport {
            module: Some(String::from(slice(source, name.0, name.1))),
            name: None,
            alias,
            line,
            kind: String::from("import"),
        });
        at = end;
        if !tokens.at(at).is_punct(b',') {
            break;
        }
        at += 1;
    }
    state.last_end = tokens.at(at - 1).end;
    expression(source, tokens, state, at, false)
}

fn from_import(
    source: &str,
    tokens: &Tokens,
    lines: &LineIndex,
    state: &mut State,
    start_at: usize,
) -> usize {
    let line = lines.line_of(tokens.at(start_at).start);
    let first = start_at + 1;
    let mut at = first;
    while tokens.at(at).is_punct(b'.') || tokens.at(at).is_punct(ELLIPSIS) {
        at += 1;
    }
    if !is_word(source, tokens.at(at), "import") {
        at = dotted_end(tokens, at);
    }
    if at == first || !is_word(source, tokens.at(at), "import") {
        return expression(source, tokens, state, at, false);
    }
    let module = slice(source, tokens.at(first).start, tokens.at(at - 1).end);
    at += 1;
    if tokens.at(at).is_punct(b'*') {
        push_from(state, module, String::from("*"), None, line);
        at += 1;
    } else {
        let group = tokens.at(at).is_open(b'(');
        if group {
            at += 1;
        }
        while tokens.at(at).kind == Kind::Ident {
            let (name, alias, end) = import_name(source, tokens, at);
            push_from(
                state,
                module,
                String::from(slice(source, name.0, name.1)),
                alias,
                line,
            );
            at = end;
            if !tokens.at(at).is_punct(b',') {
                break;
            }
            at += 1;
        }
        if group && tokens.at(at).is_close(b')') {
            state.last_end = tokens.at(at).end;
            at += 1;
        }
    }
    state.last_end = tokens.at(at - 1).end;
    expression(source, tokens, state, at, false)
}

fn push_from(state: &mut State, module: &str, name: String, alias: Option<String>, line: usize) {
    state.result.imports.push(ParsedImport {
        module: Some(String::from(cut(module, MAX_MODULE))),
        name: Some(name),
        alias,
        line,
        kind: String::from("from"),
    });
}

/// Присваивание на уровне модуля. `x: int = 1` даёт значение `1`, а `x: int` —
/// `int`: оригинал берёт третьего ребёнка узла.
fn module_variable(
    source: &str,
    tokens: &Tokens,
    lines: &LineIndex,
    state: &mut State,
    from: usize,
) {
    let mut at = from;
    let mut colon = NONE;
    let mut equals = NONE;
    let mut end = from;
    loop {
        let token = tokens.at(at);
        match token.kind {
            Kind::Newline | Kind::End | Kind::Comment => break,
            Kind::Open => {
                at = tokens.after(at);
                end = at;
                continue;
            }
            Kind::Punct if token.op == b';' => break,
            Kind::Punct if equals == NONE && token.op == b'=' => equals = at,
            Kind::Punct if equals == NONE && token.op == AUGMENTED => return,
            Kind::Punct if equals == NONE && colon == NONE && token.op == b':' => colon = at,
            Kind::Ident if equals == NONE && colon == NONE => {
                // Два имени подряд — `type X = int` или `print x`, а не присваивание.
                if ends_operand(source, tokens, at) || tokens.at(at + 1).kind == Kind::Ident {
                    return;
                }
            }
            _ => {}
        }
        at += 1;
        end = at;
    }
    let left = if colon != NONE { colon } else { equals };
    if left == NONE || left == from {
        return;
    }
    let right = if equals != NONE {
        equals + 1
    } else {
        colon + 1
    };
    if right >= end {
        return;
    }
    let name = slice(source, tokens.at(from).start, tokens.at(left - 1).end);
    let value = slice(source, tokens.at(right).start, tokens.at(end - 1).end);
    state.result.variables.push(ParsedVariable {
        name: String::from(name),
        value: Some(value_text(value)),
        line: lines.line_of(tokens.at(from).start),
    });
}
