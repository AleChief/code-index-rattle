//! Разбор Go: объявления верхнего уровня, вложенные типы, вызовы.
//! Соответствует `parser/go.rs` оригинала.

use crate::c_lexer::{is_go_keyword, lex};
use crate::chain::{Chain, RawCall, Span, finish_calls};
use crate::go_types::{is_type_list, names_types, skip_type};
use crate::token::{ELLIPSIS, Kind, NONE, Token, Tokens, is_word, slice, text, value_text};
use ci_base::lines::LineIndex;
use ci_base::types::{
    ParseResult, ParsedClass, ParsedFunction, ParsedImport, ParsedVariable, node_hash,
};

/// Предел вложенности длин массивов в типах: `struct { a [f([1]struct { … }{})]int }`.
const MAX_LENGTHS: usize = 32;

struct State {
    result: ParseResult,
    calls: Vec<RawCall>,
    function: usize,
    /// Сколько длин массивов вложено друг в друга сейчас.
    lengths: usize,
}

pub fn parse(source: &str) -> ParseResult {
    let tokens = lex(source, true);
    let lines = LineIndex::new(source);
    let mut state = State {
        result: ParseResult {
            lines_total: source.lines().count(),
            ..ParseResult::default()
        },
        calls: Vec::new(),
        function: NONE,
        lengths: 0,
    };
    let mut at = 0;
    while at < tokens.len() {
        let end = top_level(source, &tokens, &lines, &mut state, at);
        at = if end > at { end } else { at + 1 };
    }
    let State {
        mut result, calls, ..
    } = state;
    result.calls = finish_calls(source, &lines, &result.functions, calls);
    result
}

fn top_level(
    source: &str,
    tokens: &Tokens,
    lines: &LineIndex,
    state: &mut State,
    at: usize,
) -> usize {
    let token = tokens.at(at);
    if token.kind == Kind::Newline || token.is_punct(b';') {
        return at + 1;
    }
    let word = if token.kind == Kind::Ident {
        text(source, token)
    } else {
        ""
    };
    match word {
        "func" => {
            let end = function(source, tokens, lines, state, at);
            if end > at {
                return end;
            }
        }
        "import" => return import(source, tokens, lines, state, at),
        "var" | "const" => return variables(source, tokens, lines, state, at),
        "type" => return type_declaration(source, tokens, lines, state, at),
        "package" => return statement_end(tokens, at),
        _ => {}
    }
    // Инструкции вне функций Go запрещает, но грамматика принимает их ради
    // отрывков кода, и вызовы в них оригинал собирает.
    let end = statement_end(tokens, at);
    block(source, tokens, lines, state, at, end);
    end
}

/// Конец инструкции: `;`, конец строки или чужая закрывающая скобка.
fn statement_end(tokens: &Tokens, from: usize) -> usize {
    let mut at = from;
    loop {
        let token = tokens.at(at);
        match token.kind {
            Kind::Newline | Kind::End | Kind::Close => return at,
            Kind::Punct if token.op == b';' => return at,
            Kind::Open => at = tokens.after(at),
            _ => at += 1,
        }
    }
}

/// Комментарии прямо перед объявлением. Концы строк их не разделяют: в дереве
/// tree-sitter-go такого узла нет, поэтому комментарий в конце строки прошлого
/// объявления тоже попадает сюда — так делает и оригинал.
fn doc_before(source: &str, tokens: &Tokens, at: usize) -> Option<String> {
    let mut first = at;
    while first > 0 && tokens.at(first - 1).kind == Kind::Newline {
        first -= 1;
    }
    let mut doc: Option<String> = None;
    for (start, end) in tokens.notes_before(first, at) {
        let mut all = match doc.take() {
            Some(before) => before + "\n",
            None => String::new(),
        };
        all.push_str(slice(source, start, end));
        doc = Some(all);
    }
    doc
}

/// `func Name(...)` или `func (r *T) Name(...)`; возвращает `at`, если это не
/// объявление.
fn function(
    source: &str,
    tokens: &Tokens,
    lines: &LineIndex,
    state: &mut State,
    at: usize,
) -> usize {
    let mut next = at + 1;
    let mut qualifier = None;
    if tokens.at(next).is_open(b'(') {
        qualifier = receiver(source, tokens, next);
        next = tokens.after(next);
    }
    let name = tokens.at(next);
    if name.kind != Kind::Ident || is_go_keyword(text(source, name)) {
        return at;
    }
    next += 1;
    if tokens.at(next).is_open(b'[') {
        next = tokens.after(next);
    }
    if !tokens.at(next).is_open(b'(') {
        return at;
    }
    let args = String::from(slice(source, tokens.at(next).start, tokens.group_end(next)));
    next = tokens.after(next);
    let mut return_type = None;
    if !tokens.at(next).is_open(b'{') {
        let end = skip_type(source, tokens, next);
        if end > next {
            let (from, to) = (tokens.at(next).start, tokens.at(end - 1).end);
            return_type = Some(String::from(slice(source, from, to)));
            next = end;
        }
    }
    let start = tokens.at(at).start;
    let body_at = next;
    let has_body = tokens.at(body_at).is_open(b'{');
    let end = if has_body {
        tokens.group_end(body_at)
    } else {
        tokens.at(next - 1).end
    };
    let body = slice(source, start, end);
    let name = String::from(text(source, name));
    let index = state.result.functions.len();
    state.result.functions.push(ParsedFunction {
        qualified_name: qualifier.map(|owner: String| format!("{owner}.{name}")),
        name,
        line_start: lines.line_of(start),
        line_end: lines.line_of(end),
        args: Some(args),
        return_type,
        docstring: doc_before(source, tokens, at),
        node_hash: node_hash(body),
        body: String::from(body),
        ..ParsedFunction::default()
    });
    if !has_body {
        return next;
    }
    state.function = index;
    block(
        source,
        tokens,
        lines,
        state,
        body_at + 1,
        tokens.partner(body_at),
    );
    state.function = NONE;
    tokens.after(body_at)
}

/// Тип получателя: `(s *Server)` → `Server`, `(s *List[T])` → `List`.
fn receiver(source: &str, tokens: &Tokens, open: usize) -> Option<String> {
    let close = tokens.partner(open);
    let mut at = open + 1;
    // Имя получателя — если за ним есть ещё и тип.
    if tokens.at(at).kind == Kind::Ident {
        let next = tokens.at(at + 1);
        if next.kind == Kind::Ident || next.is_punct(b'*') || next.is_open(b'(') {
            at = at + 1;
        }
    }
    if at >= close {
        return None;
    }
    while tokens.at(at).is_punct(b'*') || tokens.at(at).is_open(b'(') {
        at += 1;
    }
    let name = tokens.at(at);
    if name.kind != Kind::Ident || is_go_keyword(text(source, name)) {
        return None;
    }
    Some(String::from(text(source, name)))
}

fn import(source: &str, tokens: &Tokens, lines: &LineIndex, state: &mut State, at: usize) -> usize {
    let open = at + 1;
    if !tokens.at(open).is_open(b'(') {
        let end = statement_end(tokens, at);
        import_spec(
            source,
            tokens,
            state,
            at + 1,
            lines.line_of(tokens.at(at).start),
        );
        return end;
    }
    let close = tokens.partner(open);
    let mut next = open + 1;
    while next < close && next < tokens.len() {
        let token = tokens.at(next);
        if token.kind == Kind::Ident || token.kind == Kind::Text || token.is_punct(b'.') {
            import_spec(source, tokens, state, next, lines.line_of(token.start));
            let end = statement_end(tokens, next);
            next = if end > next { end } else { next + 1 };
        } else {
            next += 1;
        }
    }
    tokens.after(open)
}

/// `[псевдоним] "путь"`: последняя часть пути — имя пакета.
fn import_spec(source: &str, tokens: &Tokens, state: &mut State, from: usize, line: usize) {
    let mut at = from;
    let mut alias = None;
    let first = tokens.at(at);
    if first.kind == Kind::Ident || first.is_punct(b'.') {
        alias = Some(String::from(text(source, first)));
        at += 1;
    }
    if tokens.at(at).kind != Kind::Text {
        return;
    }
    // Кавычки бывают и обратные: `raw/path`.
    let path = text(source, tokens.at(at)).trim_matches(['"', '`']);
    if path.is_empty() {
        return;
    }
    let (module, name) = match path.rfind('/') {
        Some(slash) => (
            Some(String::from(slice(path, 0, slash))),
            String::from(slice(path, slash + 1, path.len())),
        ),
        None => (None, String::from(path)),
    };
    state.result.imports.push(ParsedImport {
        module,
        name: Some(name),
        alias,
        line,
        kind: String::from("import"),
    });
}

/// `var`/`const` верхнего уровня, в том числе `var ( ... )`. Вызовы в значениях
/// принадлежат модулю: `var cfg = load()`.
fn variables(
    source: &str,
    tokens: &Tokens,
    lines: &LineIndex,
    state: &mut State,
    at: usize,
) -> usize {
    let open = at + 1;
    if !tokens.at(open).is_open(b'(') {
        variable(source, tokens, lines, state, at + 1);
        let end = statement_end(tokens, at + 1);
        block(source, tokens, lines, state, at, end);
        return end;
    }
    let close = tokens.partner(open);
    let mut next = open + 1;
    while next < close && next < tokens.len() {
        if tokens.at(next).kind == Kind::Ident {
            variable(source, tokens, lines, state, next);
            let end = statement_end(tokens, next);
            next = if end > next { end } else { next + 1 };
        } else {
            next += 1;
        }
    }
    let end = tokens.after(open);
    block(source, tokens, lines, state, at, end);
    end
}

/// `a, b T = 1, 2`: по записи на каждое имя.
fn variable(source: &str, tokens: &Tokens, lines: &LineIndex, state: &mut State, at: usize) {
    if tokens.at(at).kind != Kind::Ident {
        return;
    }
    let end = statement_end(tokens, at);
    let mut names = vec![at];
    let mut next = at + 1;
    while next + 1 < end && tokens.at(next).is_punct(b',') {
        if tokens.at(next + 1).kind != Kind::Ident {
            break;
        }
        names.push(next + 1);
        next += 2;
    }
    let mut equals = at + 1;
    while equals < end && !tokens.at(equals).is_punct(b'=') {
        let open = tokens.at(equals).kind == Kind::Open;
        equals = if open {
            tokens.after(equals)
        } else {
            equals + 1
        };
    }
    // Значений столько же, сколько имён, либо одно на всех: `a, b = f()`.
    let mut values: Vec<(usize, usize)> = Vec::new();
    let mut first = equals + 1;
    next = first;
    while next < end {
        if tokens.at(next).is_punct(b',') {
            values.push((first, next));
            first = next + 1;
        }
        next = if tokens.at(next).kind == Kind::Open {
            tokens.after(next)
        } else {
            next + 1
        };
    }
    if first < end {
        values.push((first, end));
    }
    if values.len() != names.len() && equals + 1 < end {
        values = vec![(equals + 1, end); names.len()];
    }
    let mut i = 0;
    while i < names.len() {
        let name = tokens.at(names[i]);
        let mut value = None;
        if let Some((from, to)) = values.get(i)
            && from < to
        {
            let (from, to) = (tokens.at(*from).start, tokens.at(*to - 1).end);
            value = Some(value_text(slice(source, from, to)));
        }
        state.result.variables.push(ParsedVariable {
            name: String::from(text(source, name)),
            value,
            line: lines.line_of(name.start),
        });
        i += 1;
    }
}

/// `type ...`: в результат идут только структуры и интерфейсы.
fn type_declaration(
    source: &str,
    tokens: &Tokens,
    lines: &LineIndex,
    state: &mut State,
    at: usize,
) -> usize {
    let doc = doc_before(source, tokens, at);
    let open = at + 1;
    if !tokens.at(open).is_open(b'(') {
        type_spec(source, tokens, lines, state, open, &doc);
        let end = statement_end(tokens, open);
        array_lengths(source, tokens, lines, state, open, end);
        return end;
    }
    let close = tokens.partner(open);
    let mut next = open + 1;
    while next < close && next < tokens.len() {
        if tokens.at(next).kind == Kind::Ident {
            type_spec(source, tokens, lines, state, next, &doc);
            let end = statement_end(tokens, next);
            array_lengths(source, tokens, lines, state, next, end);
            next = if end > next { end } else { next + 1 };
        } else {
            next += 1;
        }
    }
    tokens.after(open)
}

/// Вызовы из длин массивов в пропущенном типе: `struct { a [len(x)]int }`,
/// `map[[len(x)]int]string`. Остальное в типе вызовом не бывает: `Get(a int) error`.
fn array_lengths(
    source: &str,
    tokens: &Tokens,
    lines: &LineIndex,
    state: &mut State,
    from: usize,
    end: usize,
) {
    if state.lengths == MAX_LENGTHS {
        return;
    }
    state.lengths += 1;
    let mut at = from;
    while at < end && at < tokens.len() {
        if tokens.at(at).is_open(b'[') && !is_type_list(source, tokens, at) {
            let after = tokens.after(at);
            block(source, tokens, lines, state, at + 1, tokens.partner(at));
            at = if after > at { after } else { at + 1 };
        } else {
            at += 1;
        }
    }
    state.lengths -= 1;
}

fn type_spec(
    source: &str,
    tokens: &Tokens,
    lines: &LineIndex,
    state: &mut State,
    at: usize,
    doc: &Option<String>,
) {
    let name = tokens.at(at);
    let mut next = at + 1;
    if name.kind != Kind::Ident {
        return;
    }
    if tokens.at(next).is_open(b'[') && has_type_parameters(source, tokens, next) {
        next = tokens.after(next);
    }
    if tokens.at(next).is_punct(b'=') {
        // `type R = struct {…}` объявляет тип так же, как `type R struct {…}`.
        next += 1;
    }
    let bases = if is_word(source, tokens.at(next), "struct") {
        None
    } else if is_word(source, tokens.at(next), "interface") {
        Some(String::from("interface"))
    } else {
        return;
    };
    let body_at = next + 1;
    let end = if tokens.at(body_at).is_open(b'{') {
        tokens.group_end(body_at)
    } else {
        tokens.at(next).end
    };
    let body = slice(source, name.start, end);
    state.result.classes.push(ParsedClass {
        name: String::from(text(source, name)),
        line_start: lines.line_of(name.start),
        line_end: lines.line_of(end),
        bases,
        docstring: doc.clone(),
        node_hash: node_hash(body),
        body: String::from(body),
    });
}

/// `type A[T any] struct` против массива `type A [N]struct`: у параметра за
/// именем идёт ограничение.
fn has_type_parameters(source: &str, tokens: &Tokens, open: usize) -> bool {
    let first = open + 1;
    if tokens.at(first).kind != Kind::Ident {
        return false;
    }
    let next = first + 1;
    if tokens.at(next).is_punct(b',') {
        return true;
    }
    next < tokens.partner(open) && skip_type(source, tokens, next) > next
}

/// Что открыло уровень скобок.
#[derive(Clone, Copy, PartialEq)]
enum Role {
    /// Инструкции: тело функции, ветка, блок.
    Block,
    /// Тело литерала функции; после него цепочка продолжается: `func() {}()`.
    Literal,
    /// `( ... )` вокруг выражения.
    Group,
    /// Аргументы вызова или приведения типа.
    Call,
    /// `[ ... ]` после выражения.
    Index,
    /// `[ ... ]` перед типом элемента: `[f(1)]int`.
    Length,
    /// `{ ... }` составного литерала.
    Value,
    /// `var ( ... )` или `const ( ... )`.
    Specs,
}

struct Level {
    role: Role,
    close: usize,
    open: usize,
    chain: Chain,
    /// Следующая лексема начинает инструкцию.
    fresh_statement: bool,
    /// Между `if`/`for`/`switch`/`select` и их `{`.
    header: bool,
    /// Имя вызываемого и начало вызова (`Role::Call`).
    call: Option<(usize, Span)>,
    /// `hooks[i](x)` с одним операндом: оригинал читает его приведением типа.
    conversion: bool,
    commas: usize,
    /// Сразу после запятой ничего не было.
    trailing: bool,
    variadic: bool,
}

impl Level {
    fn new(role: Role, open: usize, close: usize) -> Level {
        Level {
            role,
            close,
            open,
            chain: Chain::new(),
            fresh_statement: true,
            header: false,
            call: None,
            conversion: false,
            commas: 0,
            trailing: false,
            variadic: false,
        }
    }

    fn statements(&self) -> bool {
        self.role == Role::Block || self.role == Role::Literal
    }
}

/// Проходит инструкции от `from` до `end`: собирает вызовы и вложенные типы.
fn block(
    source: &str,
    tokens: &Tokens,
    lines: &LineIndex,
    state: &mut State,
    from: usize,
    end: usize,
) {
    let mut levels = vec![Level::new(Role::Block, NONE, end)];
    let mut at = from;
    while at < end && at < tokens.len() {
        let token = tokens.at(at);
        while levels.len() > 1 {
            let close = levels[levels.len() - 1].close;
            if close < at || (close == at && token.kind != Kind::Close) {
                levels.pop();
            } else {
                break;
            }
        }
        let top = levels.len() - 1;
        if token.kind != Kind::Close {
            levels[top].trailing = false;
        }
        let declares = token.kind == Kind::Ident && text(source, token) == "type";
        let next = match token.kind {
            Kind::Newline => {
                end_statement(source, tokens, &mut levels[top], at, true);
                at + 1
            }
            Kind::Punct => punct(source, tokens, &mut levels[top], at, token),
            Kind::Number => {
                levels[top].fresh_statement = false;
                levels[top].chain.begin(token.start, None);
                at + 1
            }
            Kind::Text => {
                levels[top].fresh_statement = false;
                levels[top].chain.begin(token.start, None);
                at + 1
            }
            Kind::Open => open(source, tokens, &mut levels, at, token),
            Kind::Close => close(source, tokens, state, &mut levels, at, token),
            _ => {
                let fresh = levels[top].fresh_statement;
                levels[top].fresh_statement = false;
                if fresh && levels[top].statements() {
                    statement(source, tokens, lines, state, &mut levels, at)
                } else if fresh && levels[top].role == Role::Specs {
                    names_end(source, tokens, at)
                } else {
                    word(source, tokens, &mut levels, at, token)
                }
            }
        };
        // Тип пропущен целиком; объявление `type` свои длины уже прочитало.
        if next > at + 1 && !declares {
            array_lengths(source, tokens, lines, state, at + 1, next);
        }
        at = next;
    }
}

fn end_statement(source: &str, tokens: &Tokens, level: &mut Level, at: usize, newline: bool) {
    level.chain.stop();
    level.fresh_statement = true;
    // `;` в заголовке `if x := f(); x` инструкцию `if` не кончает, а конец
    // строки кончает, если дальше не тело.
    if newline && level.header {
        let next = tokens.at(at + 1);
        level.header = next.is_open(b'{') || is_word(source, next, "case");
    }
}

fn punct(source: &str, tokens: &Tokens, level: &mut Level, at: usize, token: Token) -> usize {
    match token.op {
        b';' => {
            end_statement(source, tokens, level, at, false);
            return at + 1;
        }
        b'.' if level.chain.active => {
            level.chain.dot = true;
            return at + 1;
        }
        b',' => {
            level.commas += 1;
            level.trailing = true;
        }
        ELLIPSIS => level.variadic = true,
        _ => {}
    }
    level.chain.stop();
    // Двоеточие метки или `case` начинает инструкцию.
    level.fresh_statement = token.op == b':' && level.statements();
    at + 1
}

/// Начало инструкции с имени или ключевого слова.
fn statement(
    source: &str,
    tokens: &Tokens,
    lines: &LineIndex,
    state: &mut State,
    levels: &mut Vec<Level>,
    at: usize,
) -> usize {
    let top = levels.len() - 1;
    let token = tokens.at(at);
    match text(source, token) {
        "type" => return type_declaration(source, tokens, lines, state, at),
        "var" | "const" => {
            levels[top].chain.stop();
            if tokens.at(at + 1).is_open(b'(') {
                let close = tokens.partner(at + 1);
                levels.push(Level::new(Role::Specs, at + 1, close));
                return at + 2;
            }
            return names_end(source, tokens, at + 1);
        }
        "if" | "for" | "switch" | "select" => {
            levels[top].chain.stop();
            levels[top].header = true;
            levels[top].fresh_statement = true;
            return at + 1;
        }
        "else" => {
            levels[top].fresh_statement = true;
            return at + 1;
        }
        _ => {}
    }
    word(source, tokens, levels, at, token)
}

/// Имена и тип в `var a, b T = ...`: возвращает место, где начинается `=`.
fn names_end(source: &str, tokens: &Tokens, from: usize) -> usize {
    let mut at = from;
    while tokens.at(at).kind == Kind::Ident && !is_go_keyword(text(source, tokens.at(at))) {
        at += 1;
        if !tokens.at(at).is_punct(b',') {
            break;
        }
        at = at + 1;
    }
    if at == from {
        return at;
    }
    let mut element = at;
    while tokens.at(element).is_punct(b'*') {
        element += 1;
    }
    // Длина массива — выражение, в ней бывают вызовы.
    if tokens.at(element).is_open(b'[') {
        return element;
    }
    skip_type(source, tokens, at)
}

fn word(source: &str, tokens: &Tokens, levels: &mut Vec<Level>, at: usize, token: Token) -> usize {
    let top = levels.len() - 1;
    let level = &mut levels[top];
    if level.chain.active && level.chain.dot {
        level.chain.member(token.start, token.end);
        return at + 1;
    }
    match text(source, token) {
        "map" | "chan" | "struct" | "interface" => {
            let end = skip_type(source, tokens, at);
            after_type(tokens, levels, at, end)
        }
        "func" => {
            let end = skip_type(source, tokens, at);
            level.chain.begin(token.start, None);
            if !tokens.at(end).is_open(b'{') {
                return after_type(tokens, levels, at, end);
            }
            levels.push(Level::new(Role::Literal, end, tokens.partner(end)));
            end + 1
        }
        word if is_go_keyword(word) => {
            level.chain.stop();
            at + 1
        }
        _ => {
            level.chain.begin_name(token.start, token.end);
            at + 1
        }
    }
}

/// После типа на месте операнда: `T{...}` — литерал, `T(...)` — приведение.
fn after_type(tokens: &Tokens, levels: &mut Vec<Level>, start_at: usize, end: usize) -> usize {
    let top = levels.len() - 1;
    levels[top].chain.begin(tokens.at(start_at).start, None);
    let next = tokens.at(end);
    let role = if next.is_open(b'{') {
        Role::Value
    } else if next.is_open(b'(') {
        Role::Call
    } else {
        return if end > start_at { end } else { start_at + 1 };
    };
    levels.push(Level::new(role, end, tokens.partner(end)));
    end + 1
}

fn open(source: &str, tokens: &Tokens, levels: &mut Vec<Level>, at: usize, token: Token) -> usize {
    let top = levels.len() - 1;
    let level = &mut levels[top];
    let close = tokens.partner(at);
    let fresh = level.fresh_statement;
    level.fresh_statement = false;
    let mut next = Level::new(Role::Group, at, close);
    if token.op == b'(' {
        if level.chain.active && level.chain.dot {
            // `x.(T)`: внутри тип, вызовов нет.
            level.chain.value();
            return tokens.after(at);
        }
        if level.chain.active {
            next.role = Role::Call;
            next.call = level.chain.name.map(|name: Span| (level.chain.start, name));
            // Перед скобкой `]` — значит, это были аргументы типа.
            next.conversion = level.chain.links <= 2
                && at > 0
                && tokens.at(at - 1).is_close(b']')
                && !names_types(source, tokens, tokens.partner(at - 1));
        } else {
            level.chain.begin(token.start, None);
        }
    } else if token.op == b'[' {
        if level.chain.active {
            next.role = Role::Index;
        } else {
            let first = tokens.at(at + 1);
            if first.is_close(b']') || first.is_punct(ELLIPSIS) {
                let element = tokens.after(at);
                if tokens.at(element).is_open(b'[') {
                    // `[][f(1)]int`: длину прочитает следующая скобка.
                    return element;
                }
                let end = skip_type(source, tokens, element);
                return after_type(tokens, levels, at, end);
            }
            level.chain.begin(token.start, None);
            next.role = Role::Length;
        }
    } else if level.statements() && (level.header || fresh || !level.chain.active) {
        level.header = false;
        level.chain.stop();
        next.role = Role::Block;
    } else {
        if !level.chain.active {
            level.chain.begin(token.start, None);
        }
        next.role = Role::Value;
    }
    // Имя в скобках видно, только если перед ним нет комментария.
    next.chain.fresh = !tokens.has_note_before(at + 1);
    levels.push(next);
    at + 1
}

fn close(
    source: &str,
    tokens: &Tokens,
    state: &mut State,
    levels: &mut Vec<Level>,
    at: usize,
    token: Token,
) -> usize {
    let mut inner: Option<Level> = None;
    while levels.len() > 1 && levels[levels.len() - 1].close == at {
        inner = levels.pop();
    }
    let top = levels.len() - 1;
    let level = &mut levels[top];
    let Some(closed) = inner else {
        level.chain.stop();
        return at + 1;
    };
    match closed.role {
        Role::Block => {
            level.chain.stop();
            level.fresh_statement = true;
        }
        Role::Specs => level.chain.stop(),
        Role::Literal | Role::Value => level.chain.value(),
        Role::Group => {
            level.chain.value();
            level.chain.name = closed.chain.group_name();
        }
        Role::Length => {
            // За длиной массива идёт тип элемента.
            let end = skip_type(source, tokens, at + 1);
            return after_type(tokens, levels, closed.open, end);
        }
        Role::Index => {
            let typed =
                tokens.at(at + 1).is_open(b'(') && is_type_list(source, tokens, closed.open);
            if !typed {
                level.chain.value();
            }
        }
        Role::Call => {
            let operands = closed.commas + usize::from(!closed.trailing);
            let empty = closed.open + 1 == at;
            let converts = closed.conversion && operands == 1 && !empty && !closed.variadic;
            level.chain.value();
            if let Some((start, name)) = closed.call
                && !converts
            {
                state.calls.push(RawCall {
                    start,
                    end: token.end,
                    caller: state.function,
                    name,
                });
            }
        }
    }
    at + 1
}
