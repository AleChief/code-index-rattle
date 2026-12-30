//! Разбор C#: объявления находит `scan`, вызовы собирает этот модуль.

pub mod lexer;
pub mod scan;

use crate::outline::{Outline, SKIPPED, Span, outline};
use crate::text::{CallSpan, NONE, finish_calls, line_end, owner_name, slice, truncate_200};
use crate::tokens::{
    AND_AND, FAT_ARROW, Kind, SAFE_DOT, SCOPE, Token, match_brackets, settle_branches, token,
};
use ci_base::lines::LineIndex;
use ci_base::types::{
    ParseResult, ParsedClass, ParsedFunction, ParsedImport, ParsedVariable, node_hash,
};
use lexer::{
    ASYNC, CONTEXTUAL, CONTROL, LITERAL, Lexed, NEW, PRIMITIVE, QUERY, SPECIAL, VERBATIM, WHERE,
};

/// Что за объявление.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Function,
    Class,
    /// Поле: переменные записаны отдельно, а вызовы из значений — того же, кого и вокруг.
    Field,
}

/// Объявление; границы — номера токенов, конец не входит.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Item {
    pub role: Role,
    pub start: usize,
    pub end: usize,
    pub name: usize,
    /// Аргументы `: base(…)` у конструктора и `: Base(…)` у класса.
    pub head: usize,
    pub head_end: usize,
    pub body: usize,
    pub body_end: usize,
    /// Тип результата функции либо список базовых типов.
    pub type_start: usize,
    pub type_end: usize,
    pub parameters: usize,
    pub is_async: bool,
}

/// Поле класса.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Field {
    /// Номер объявления в `items`.
    pub item: usize,
    pub name: usize,
    pub value_start: usize,
    pub value_end: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Import {
    pub start: usize,
    pub alias: usize,
    pub module_start: usize,
    pub module_end: usize,
}

#[derive(Debug, Clone, Default)]
pub struct Unit {
    pub tokens: Vec<Token>,
    pub pairs: Vec<usize>,
    pub angles: Vec<usize>,
    pub not_call: Vec<bool>,
    pub items: Vec<Item>,
    pub fields: Vec<Field>,
    pub imports: Vec<Import>,
}

impl Unit {
    pub fn word(&self, i: usize) -> u8 {
        if i < self.tokens.len() && self.tokens[i].kind == Kind::Word {
            self.tokens[i].code
        } else {
            255
        }
    }

    pub fn punct(&self, i: usize) -> u8 {
        if i < self.tokens.len() && self.tokens[i].kind == Kind::Punct {
            self.tokens[i].code
        } else {
            0
        }
    }

    /// Имя, в том числе слово вроде `record` или `async`, стоящее как имя.
    pub fn is_name(&self, i: usize) -> bool {
        let code = self.word(i);
        code == 0 || (code >= CONTEXTUAL && code != 255)
    }

    pub fn pair(&self, i: usize) -> usize {
        if i < self.pairs.len() {
            self.pairs[i]
        } else {
            NONE
        }
    }

    pub fn close_of(&self, i: usize, to: usize) -> usize {
        let close = self.pair(i);
        if close != NONE && close > i && close < to {
            close
        } else {
            NONE
        }
    }

    pub fn angle(&self, i: usize) -> usize {
        if i < self.angles.len() {
            self.angles[i]
        } else {
            NONE
        }
    }

    /// Парная `>` для `<` в позиции `i`, если она раньше `to`.
    pub fn angle_close(&self, i: usize, to: usize) -> usize {
        let close = self.angle(i);
        if self.punct(i) == b'<' && close != NONE && close > i && close < to {
            close
        } else {
            NONE
        }
    }

    /// Кончается ли на токене выражение, к которому можно приписать `(…)`.
    fn ends_primary(&self, i: usize) -> bool {
        let code = self.word(i);
        if code != 255 {
            return code == 0
                || code == PRIMITIVE
                || code == LITERAL
                || (code >= CONTEXTUAL && code != QUERY && code != lexer::AWAIT);
        }
        let p = self.punct(i);
        if p == b')' {
            let open = self.pair(i);
            return !(open != NONE && open > 0 && open < i && self.word(open - 1) == CONTROL);
        }
        p == b']' || (p == b'>' && self.angle(i) != NONE) || p == b'!'
    }
}

/// Парные угловые скобки списков типов.
fn match_angles(tokens: &[Token], pairs: &[usize]) -> Vec<usize> {
    let mut angles = vec![NONE; tokens.len()];
    let mut open: Vec<usize> = Vec::new();
    let mut floors: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let t = tokens[i];
        let floor = match floors.last() {
            Some(value) => *value,
            None => 0,
        };
        if t.kind == Kind::Punct {
            match t.code {
                b'<' => {
                    if i > 0 && tokens[i - 1].kind == Kind::Word {
                        open.push(i);
                    } else {
                        open.truncate(floor);
                    }
                }
                b'>' => {
                    if open.len() > floor {
                        if let Some(start) = open.pop() {
                            angles[start] = i;
                            angles[i] = start;
                        }
                    }
                }
                b'(' | b'[' => {
                    if pairs[i] != NONE {
                        floors.push(open.len());
                    }
                }
                b')' | b']' => {
                    if pairs[i] != NONE {
                        if let Some(value) = floors.pop() {
                            open.truncate(value);
                        }
                    }
                }
                b'{' | b'}' => {
                    open.clear();
                    floors.clear();
                }
                b',' | b'.' | b'?' | b'*' | SCOPE => {}
                _ => open.truncate(floor),
            }
        } else if t.kind != Kind::Word {
            open.truncate(floor);
        }
        i += 1;
    }
    angles
}

pub fn parse(source: &str) -> ParseResult {
    let mut lexed = lexer::tokenize(source);
    let mut conditions: Vec<String> = Vec::new();
    for line in &lexed.directives {
        if line.2 == 1 {
            let end = line_end(source.as_bytes(), line.0);
            conditions.push(String::from(slice(source, line.0 + 1, end)));
        }
    }
    settle_branches(&lexed.tokens, &mut lexed.branches, &conditions);
    let pairs = match_brackets(&lexed.tokens, &lexed.branches);
    let angles = match_angles(&lexed.tokens, &pairs);
    let mut unit = Unit {
        tokens: lexed.tokens.clone(),
        pairs,
        angles,
        not_call: vec![false; lexed.tokens.len()],
        items: Vec::new(),
        fields: Vec::new(),
        imports: Vec::new(),
    };
    scan::scan(&mut unit);
    emit(source, &unit, &lexed)
}

fn text(source: &str, unit: &Unit, start: usize, end: usize) -> String {
    if start == NONE || end <= start {
        return String::new();
    }
    slice(
        source,
        token(&unit.tokens, start).start,
        token(&unit.tokens, end - 1).end,
    )
    .to_string()
}

fn some_text(source: &str, unit: &Unit, start: usize, end: usize) -> Option<String> {
    if start == NONE || end <= start {
        None
    } else {
        Some(text(source, unit, start, end))
    }
}

fn emit(source: &str, unit: &Unit, lexed: &Lexed) -> ParseResult {
    let lines = LineIndex::new(source);
    let mut result = ParseResult {
        lines_total: source.lines().count(),
        ..ParseResult::default()
    };
    let mut spans: Vec<Span> = Vec::new();
    for item in &unit.items {
        spans.push(Span {
            start: item.start,
            end: item.end,
            head: item.head,
            head_end: item.head_end,
            body: item.body,
            body_end: item.body_end,
        });
    }
    let map = outline(&spans, unit.tokens.len());
    let mut is_class: Vec<bool> = Vec::new();
    for item in &unit.items {
        is_class.push(item.role == Role::Class);
    }
    let classes = map.classes(&is_class);
    let mut i = 0;
    while i < unit.items.len() {
        let item = unit.items[i];
        if map.parent[i] != SKIPPED && item.role != Role::Field {
            let start = item_start(unit, lexed, item.start);
            let end = token(&unit.tokens, item.end.saturating_sub(1)).end;
            let body = slice(source, start, end).to_string();
            let name = text(source, unit, item.name, item.name + 1);
            let docstring = docstring(source, lexed, item.start, start);
            let hash = node_hash(&body);
            if item.role == Role::Class {
                result.classes.push(ParsedClass {
                    name,
                    line_start: lines.line_of(start),
                    line_end: lines.line_of(end),
                    bases: some_text(source, unit, item.type_start, item.type_end),
                    docstring,
                    body,
                    node_hash: hash,
                });
            } else {
                let mut qualified_name = None;
                if classes[i] != NONE {
                    let class = token(&unit.tokens, unit.items[classes[i]].name);
                    qualified_name = Some(format!(
                        "{}.{}",
                        owner_name(slice(source, class.start, class.end)),
                        name
                    ));
                }
                let close = unit.pair(item.parameters);
                result.functions.push(ParsedFunction {
                    name,
                    qualified_name,
                    line_start: lines.line_of(start),
                    line_end: lines.line_of(end),
                    args: if close == NONE {
                        None
                    } else {
                        some_text(source, unit, item.parameters, close + 1)
                    },
                    return_type: some_text(source, unit, item.type_start, item.type_end),
                    docstring,
                    body,
                    is_async: item.is_async,
                    node_hash: hash,
                    override_type: None,
                    override_target: None,
                });
            }
        }
        i += 1;
    }
    for field in &unit.fields {
        if map.parent[field.item] == SKIPPED {
            continue;
        }
        let start = item_start(unit, lexed, unit.items[field.item].start);
        let value = some_text(source, unit, field.value_start, field.value_end);
        result.variables.push(ParsedVariable {
            name: text(source, unit, field.name, field.name + 1),
            value: value.map(|v: String| truncate_200(v.as_str())),
            line: lines.line_of(start),
        });
    }
    for import in &unit.imports {
        result.imports.push(ParsedImport {
            module: some_text(source, unit, import.module_start, import.module_end),
            name: None,
            alias: some_text(source, unit, import.alias, import.alias.saturating_add(1)),
            line: lines.line_of(token(&unit.tokens, import.start).start),
            kind: "using".to_string(),
        });
    }
    let calls = collect_calls(source, unit, &map);
    finish_calls(&mut result, calls, &lines);
    result
}

/// Первая из директив, стоящих прямо перед токеном `at`.
fn directives_before(lexed: &Lexed, at: usize) -> (usize, usize) {
    let to = lexed
        .directives
        .partition_point(|line: &(usize, usize, u8)| line.1 <= at);
    let mut from = to;
    while from > 0 && lexed.directives[from - 1].1 == at {
        from -= 1;
    }
    (from, to)
}

/// Начало объявления. `#if X [Атрибут] #endif` перед ним — его часть.
fn item_start(unit: &Unit, lexed: &Lexed, first: usize) -> usize {
    let start = token(&unit.tokens, first).start;
    if unit.punct(first) != b'[' {
        return start;
    }
    let (from, to) = directives_before(lexed, first);
    if from == to || lexed.directives[to - 1].2 != 1 {
        return start;
    }
    let mut i = first;
    while unit.punct(i) == b'[' {
        let close = unit.pair(i);
        if close == NONE || close < i {
            return start;
        }
        i = close + 1;
        let (below, above) = directives_before(lexed, i);
        if below < above {
            return if lexed.directives[below].2 == 3 {
                lexed.directives[to - 1].0
            } else {
                start
            };
        }
    }
    start
}

/// Комментарии `///` и `/** */` подряд перед объявлением, которое начинается с
/// позиции `start`.
fn docstring(source: &str, lexed: &Lexed, first: usize, start: usize) -> Option<String> {
    let mut after = 0;
    let (from, to) = directives_before(lexed, first);
    let mut d = from;
    while d < to {
        if lexed.directives[d].0 < start {
            after = lexed.directives[d].0;
        }
        d += 1;
    }
    let mut c = lexed
        .comments
        .partition_point(|comment: &crate::tokens::Comment| comment.before <= first);
    let mut texts: Vec<&str> = Vec::new();
    while c > 0 && lexed.comments[c - 1].before == first && lexed.comments[c - 1].start >= after {
        c -= 1;
        if lexed.comments[c].start > start {
            continue;
        }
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

/// Предел длины приведения `(Тип)` в токенах.
const MAX_CAST: usize = 64;

/// Кончается ли на `close` приведение типа `(Тип)`, а не скобки вокруг выражения.
fn is_cast(unit: &Unit, chains: &[usize], close: usize) -> bool {
    let open = unit.pair(close);
    if unit.punct(close) != b')' || open == NONE || chains[close] != open || close > open + MAX_CAST
    {
        return false;
    }
    let statement = open == 0 || matches!(unit.punct(open - 1), b';' | b'{' | b'}');
    if statement || open + 1 == close {
        return false;
    }
    let mut i = open + 1;
    while i < close {
        let part = unit.is_name(i)
            || unit.word(i) == PRIMITIVE
            || matches!(
                unit.punct(i),
                b'.' | SCOPE | b'<' | b'>' | b'[' | b']' | b'?' | b','
            );
        if !part {
            return false;
        }
        i += 1;
    }
    true
}

/// Начала цепочек `a.b(c).d` для каждого токена.
fn chains(unit: &Unit) -> Vec<usize> {
    let mut chains: Vec<usize> = Vec::with_capacity(unit.tokens.len());
    let mut i = 0;
    while i < unit.tokens.len() {
        let mut start = i;
        let p = unit.punct(i);
        if unit.word(i) != 255 {
            if i >= 2 {
                let before = unit.punct(i - 1);
                if before == b'.' || before == SCOPE || before == SAFE_DOT {
                    start = chains[i - 2];
                }
            }
        } else if p == b'!' && i > 0 && unit.ends_primary(i - 1) {
            start = chains[i - 1];
        } else if p == b')' || p == b']' || p == b'}' || p == b'>' {
            let open = if p == b'>' {
                unit.angle(i)
            } else {
                unit.pair(i)
            };
            if open != NONE && open < i {
                start = open;
                let cast =
                    p == b')' && i > open + 1 && open > 0 && is_cast(unit, &chains, open - 1);
                if open > 0
                    && !cast
                    && (unit.ends_primary(open - 1)
                        || (p == b')' && unit.word(open - 1) == SPECIAL))
                {
                    let mut head = chains[open - 1];
                    // `new M<int>.C(1)`: `M<int>` — ещё не всё имя типа.
                    if p != b'>' && head > 0 && unit.word(head - 1) == NEW {
                        head -= 1;
                    }
                    start = head;
                } else if open > 0 && unit.word(open - 1) == NEW {
                    start = open - 1;
                } else if open > 1
                    && unit.punct(open - 1) == b'?'
                    && p == b']'
                    && unit.ends_primary(open - 2)
                {
                    start = chains[open - 2];
                }
            }
        }
        chains.push(start);
        i += 1;
    }
    chains
}

fn collect_calls(source: &str, unit: &Unit, map: &Outline) -> Vec<CallSpan> {
    let chains = chains(unit);
    let mut calls = Vec::new();
    let mut i = 1;
    while i < unit.tokens.len() {
        if unit.punct(i) == b'('
            && unit.tokens[i].end > unit.tokens[i].start
            && map.owner[i] != SKIPPED
        {
            let close = unit.pair(i);
            let name = if close == NONE || close < i {
                NONE
            } else {
                callee(source, unit, &chains, i, close)
            };
            if name != NONE {
                let owner = map.owner[i];
                let mut caller = "<module>".to_string();
                if owner != NONE && unit.items[owner].role == Role::Function {
                    let name = token(&unit.tokens, unit.items[owner].name);
                    caller = owner_name(slice(source, name.start, name.end)).to_string();
                }
                let bang = unit.punct(i - 1) == b'!';
                let mut callee = text(source, unit, name, name + 1);
                if bang {
                    callee.push('!');
                }
                calls.push(CallSpan {
                    start: unit.tokens[chains[i - 1]].start,
                    end: unit.tokens[close].end,
                    caller,
                    callee,
                });
            }
        }
        i += 1;
    }
    calls
}

/// `()` либо `(int a, …)`: параметры лямбды, а не аргументы.
fn is_typed_list(unit: &Unit, open: usize, close: usize) -> bool {
    let mut i = open + 1;
    while i + 1 < close {
        let first = unit.punct(i) == b'>'
            || unit.punct(i) == b'?'
            || unit.is_name(i)
            || unit.word(i) == PRIMITIVE;
        if first && unit.is_name(i + 1) {
            return true;
        }
        i += 1;
    }
    open + 1 == close
}

/// `(a)`, `(a, b)`: одни имена через запятую.
fn is_name_list(unit: &Unit, open: usize, close: usize) -> bool {
    let mut i = open + 1;
    while i < close {
        let name = (i - open) % 2 == 1;
        if (name && !unit.is_name(i)) || (!name && unit.punct(i) != b',') {
            return false;
        }
        i += 1;
    }
    (close - open) % 2 == 0
}

/// Слово `i` — из записи образцов, `x is A(1, var b) or C`: вызовов за ним не бывает.
fn is_pattern(source: &str, unit: &Unit, i: usize) -> bool {
    matches!(unit.word(i), lexer::INFIX | lexer::CASE | QUERY)
        && matches!(
            text(source, unit, i, i + 1).as_str(),
            "is" | "case" | "not" | "and" | "or"
        )
}

/// `a ? select(x) : b`, `return from(1)`: в запросе эти слова стоят после значения, а
/// здесь — после знака.
fn is_query_name(source: &str, unit: &Unit, i: usize) -> bool {
    let starts = i > 0
        && (unit.word(i - 1) == lexer::STATEMENT
            || matches!(
                unit.punct(i - 1),
                b'=' | b'(' | b'[' | b'{' | b',' | b';' | b'?' | b':' | FAT_ARROW
            ));
    starts
        && !matches!(
            text(source, unit, i, i + 1).as_str(),
            "when" | "and" | "or" | "not"
        )
}

/// Имя вызываемого для скобки `open` — номер токена либо NONE.
fn callee(source: &str, unit: &Unit, chains: &[usize], open: usize, close: usize) -> usize {
    let mut i = open - 1;
    if unit.kind_of(i) == Kind::Str {
        return NONE;
    }
    if unit.punct(i) == b'!' && i > 0 && unit.is_name(i - 1) {
        i -= 1;
        if i > 0 && unit.punct(i - 1) == b'.' {
            return NONE;
        }
    }
    // `f<T>(x)`: имя стоит перед списком типов.
    let list = unit.angle(i);
    if unit.punct(i) == b'>' && list != NONE && list > 0 && list < i {
        if unit.not_call[i] {
            return NONE;
        }
        i = list - 1;
    }
    if unit.punct(i) == b')' {
        // `(Name)(x)` — приведение типа, `(Name)()` и `(Name)(x);` — вызов.
        let start = unit.pair(i);
        if start == NONE || start + 1 >= i || (start > 0 && unit.ends_primary(start - 1)) {
            return NONE;
        }
        let statement = start == 0
            || matches!(unit.punct(start - 1), b';' | b'{' | b'}')
                && !matches!(unit.punct(close + 1), b',' | b'}');
        if (close != open + 1 && !statement) || unit.word(i - 1) != 0 || chains[i - 1] != start + 1
        {
            return NONE;
        }
        return i - 1;
    }
    let code = unit.word(i);
    if code == VERBATIM || unit.not_call[i] || !(unit.is_name(i)) {
        return NONE;
    }
    let before = if i > 0 { unit.punct(i - 1) } else { 0 };
    if before == SCOPE {
        return NONE;
    }
    let member = before == b'.' || before == SAFE_DOT;
    if !member {
        // `with(16)` — имя: операция пишется `x with {…}`.
        let named = code != QUERY
            || text(source, unit, i, i + 1) == "with"
            || is_query_name(source, unit, i);
        if !named || code == lexer::AWAIT {
            return NONE;
        }
        if code == WHERE
            && i > 0
            && (unit.ends_primary(i - 1) || unit.kind_of(i - 1) != Kind::Punct)
        {
            return NONE;
        }
    }
    if !member && text(source, unit, i, i + 1) == "nameof" {
        // `case nameof(A):` — вызов и в образце.
        return i;
    }
    // `async (x) => …`, `Type (int x) => …` — лямбда.
    // После `when`, `!` и `&&` это всё же вызов: `x when !x.A() => …`.
    let head = chains[i];
    let condition = head > 0
        && (unit.word(head - 1) == QUERY || matches!(unit.punct(head - 1), b'!' | AND_AND));
    if unit.punct(close + 1) == FAT_ARROW
        && !condition
        && (code == ASYNC || is_typed_list(unit, open, close))
    {
        return NONE;
    }
    // `Type(1) => …`, `Type(1) or …` в `switch` — образец, а `when f(1) => …` — вызов.
    let after = close + 1;
    let arm =
        head > 0 && matches!(unit.punct(head - 1), b'{' | b',') && unit.punct(after) == FAT_ARROW;
    if arm || (unit.word(after) == QUERY && is_pattern(source, unit, after)) {
        return NONE;
    }
    // `var (a, b) = …`, `Type(a) = …`, `foreach (var (a, b) in …)` — разбор по частям.
    let assigned = unit.punct(after) == b'=';
    if assigned && is_name_list(unit, open, close) {
        return NONE;
    }
    if code == lexer::VAR && !member && (assigned || unit.word(after) == lexer::INFIX) {
        return NONE;
    }
    // `new A(1)` и образец: `x is A(1, var b)`, `case A(1):`, `not A(1)`.
    if head > 0 && (unit.word(head - 1) == NEW || is_pattern(source, unit, head - 1)) {
        return NONE;
    }
    i
}

impl Unit {
    pub fn kind_of(&self, i: usize) -> Kind {
        if i < self.tokens.len() {
            self.tokens[i].kind
        } else {
            Kind::Other
        }
    }
}
