//! Разбор PHP: объявления начинаются с ключевых слов, поэтому хватает одного
//! прохода по токенам; вызовы узнаются по имени перед скобкой.

pub mod lexer;

use crate::outline::{MAX_IMPORTS, Outline, SKIPPED, Span, outline};
use crate::text::{CallSpan, NONE, finish_calls, owner_name, slice, truncate_200};
use crate::tokens::{ARROW, Kind, SAFE_DOT, SCOPE, Token, match_brackets, token};
use ci_base::lines::LineIndex;
use ci_base::types::{
    ParseResult, ParsedClass, ParsedFunction, ParsedImport, ParsedVariable, node_hash,
};
use lexer::{
    AS, CLASS, CONST, CONTROL, ELSE, END, ENUM, EXTENDS, FUNCTION, IMPLEMENTS, INCLUDE, INLINE,
    INTERFACE, KEYWORD, Lexed, MODIFIER, NEW, PATH, STATIC, TYPE, USE, VARIABLE,
};

/// Пределы просмотра вперёд: части пути в `include` и токены заголовка класса.
const MAX_ARGUMENT: usize = 200;
const MAX_HEADER: usize = 1000;

/// Функция либо класс; границы — номера токенов, конец не входит.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Item {
    is_class: bool,
    start: usize,
    end: usize,
    name: usize,
    body: usize,
    body_end: usize,
    /// Тип результата либо `extends …`.
    type_start: usize,
    type_end: usize,
    /// Скобка параметров либо `implements …`.
    second: usize,
    second_end: usize,
}

struct Unit {
    tokens: Vec<Token>,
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

    /// Токен перед `i` — `->`, `?->` или `::`: дальше имя члена, даже если это
    /// ключевое слово.
    fn is_member(&self, i: usize) -> bool {
        if i == 0 {
            return false;
        }
        let p = self.punct(i - 1);
        p == ARROW || p == SAFE_DOT || p == SCOPE
    }

    /// Токен `i` продолжает имя: `->b`, `::b`, `${b}`.
    fn continues(&self, i: usize) -> bool {
        self.is_member(i) || (i > 0 && self.punct(i - 1) == b'$')
    }

    /// `{` на `i` — часть выражения, `$a->{'b'}`, `${'a'}`, `$a{0}`, а не блок.
    fn is_index(&self, i: usize) -> bool {
        self.continues(i) || (i > 0 && (self.word(i - 1) == VARIABLE || self.punct(i - 1) == b']'))
    }

    /// `;`, кусок HTML либо конец файла.
    fn ends_statement(&self, i: usize) -> bool {
        i >= self.tokens.len() || self.punct(i) == b';' || self.punct(i) == INLINE
    }

    fn text(&self, source: &str, start: usize, end: usize) -> String {
        if start == NONE || end <= start {
            return String::new();
        }
        slice(
            source,
            token(&self.tokens, start).start,
            token(&self.tokens, end - 1).end,
        )
        .to_string()
    }

    fn some_text(&self, source: &str, start: usize, end: usize) -> Option<String> {
        if start == NONE || end <= start {
            None
        } else {
            Some(self.text(source, start, end))
        }
    }
}

pub fn parse(source: &str) -> ParseResult {
    let lexed = lexer::tokenize(source);
    let pairs = match_brackets(&lexed.tokens, &[]);
    let unit = Unit {
        tokens: lexed.tokens.clone(),
        pairs,
    };
    let mut items: Vec<Item> = Vec::new();
    let mut i = 0;
    while i < unit.tokens.len() {
        let code = unit.word(i);
        if !unit.is_member(i) {
            if code == FUNCTION {
                function(&unit, i, &mut items);
            } else if code == CLASS || code == INTERFACE || code == ENUM {
                class(&unit, i, &mut items);
            }
        }
        i += 1;
    }
    items.sort_by(|a, b| a.start.cmp(&b.start));
    emit(source, &unit, &lexed, &items)
}

/// Начало объявления: модификаторы и атрибуты `#[…]` перед ключевым словом.
fn declaration_start(unit: &Unit, keyword: usize) -> usize {
    let mut i = keyword;
    while i > 0 {
        let code = unit.word(i - 1);
        if code == MODIFIER || code == STATIC {
            i -= 1;
            continue;
        }
        if unit.punct(i - 1) == b']' {
            let open = unit.open_of(i - 1);
            if open != NONE && open > 0 && unit.punct(open - 1) == b'#' {
                i = open - 1;
                continue;
            }
        }
        break;
    }
    i
}

fn function(unit: &Unit, at: usize, items: &mut Vec<Item>) {
    let mut name = at + 1;
    if unit.punct(name) == b'&' {
        name += 1;
    }
    let open = name + 1;
    let known = unit.word(name) != 255 && unit.word(name) != VARIABLE && unit.word(name) != PATH;
    if !known || unit.punct(open) != b'(' || (at > 0 && unit.word(at - 1) == USE) {
        return;
    }
    let close = unit.close_of(open);
    if close == NONE {
        return;
    }
    let mut item = Item {
        is_class: false,
        start: declaration_start(unit, at),
        end: 0,
        name,
        body: NONE,
        body_end: NONE,
        type_start: NONE,
        type_end: NONE,
        second: open,
        second_end: close + 1,
    };
    let mut i = close + 1;
    if unit.punct(i) == b':' {
        i += 1;
        item.type_start = i;
        while !unit.ends_statement(i)
            && unit.punct(i) != b'{'
            && unit.punct(i) != b'}'
            && unit.punct(i) != b'='
            && unit.word(i) != FUNCTION
        {
            i += 1;
        }
        item.type_end = i;
    }
    if unit.punct(i) == b'{' {
        let end = unit.close_of(i);
        if end == NONE {
            return;
        }
        item.body = i + 1;
        item.body_end = end;
        item.end = end + 1;
    } else if unit.punct(i) == b';' {
        item.end = i + 1;
    } else {
        return;
    }
    items.push(item);
}

fn class(unit: &Unit, at: usize, items: &mut Vec<Item>) {
    let name = at + 1;
    if unit.word(name) == 255 || unit.word(name) == VARIABLE || unit.word(name) == EXTENDS {
        return;
    }
    let next = unit.word(name + 1);
    let opened = matches!(unit.punct(name + 1), b'{' | b':');
    if !opened && next != EXTENDS && next != IMPLEMENTS {
        return;
    }
    let start = declaration_start(unit, at);
    if start > 0 && unit.word(start - 1) == NEW {
        return;
    }
    let mut item = Item {
        is_class: true,
        start,
        end: 0,
        name,
        body: NONE,
        body_end: NONE,
        type_start: NONE,
        type_end: NONE,
        second: NONE,
        second_end: NONE,
    };
    let mut i = name + 1;
    while i < unit.tokens.len() && unit.punct(i) != b'{' {
        if i > name + MAX_HEADER {
            return;
        }
        let code = unit.word(i);
        if code == EXTENDS {
            item.type_start = i;
        } else if code == IMPLEMENTS {
            item.second = i;
            if item.type_start != NONE {
                item.type_end = i;
            }
        } else if unit.ends_statement(i)
            || matches!(unit.punct(i), b'}' | b'(')
            || matches!(code, CLASS | FUNCTION)
        {
            return;
        }
        i += 1;
    }
    let end = unit.close_of(i);
    if end == NONE {
        return;
    }
    if item.second != NONE {
        item.second_end = i;
    } else if item.type_start != NONE {
        item.type_end = i;
    }
    item.body = i + 1;
    item.body_end = end;
    item.end = end + 1;
    items.push(item);
}

/// Комментарий `/** … */` прямо перед объявлением.
fn docstring(source: &str, lexed: &Lexed, first: usize) -> Option<String> {
    let c = lexed
        .comments
        .partition_point(|comment: &crate::tokens::Comment| comment.before <= first);
    if c == 0 || lexed.comments[c - 1].before != first {
        return None;
    }
    let text = slice(
        source,
        lexed.comments[c - 1].start,
        lexed.comments[c - 1].end,
    );
    if text.starts_with("/**") {
        Some(text.to_string())
    } else {
        None
    }
}

fn emit(source: &str, unit: &Unit, lexed: &Lexed, items: &[Item]) -> ParseResult {
    let lines = LineIndex::new(source);
    let mut result = ParseResult {
        lines_total: source.lines().count(),
        ..ParseResult::default()
    };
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
        let item = items[i];
        if map.parent[i] != SKIPPED {
            let start = token(&unit.tokens, item.start).start;
            let end = token(&unit.tokens, item.end - 1).end;
            let body = slice(source, start, end).to_string();
            let name = unit.text(source, item.name, item.name + 1);
            let first = unit.some_text(source, item.type_start, item.type_end);
            let second = unit.some_text(source, item.second, item.second_end);
            let hash = node_hash(&body);
            let docstring = docstring(source, lexed, item.start);
            if item.is_class {
                let bases = match (first, second) {
                    (Some(a), Some(b)) => Some(format!("{a} {b}")),
                    (Some(a), None) => Some(a),
                    (None, b) => b,
                };
                result.classes.push(ParsedClass {
                    name,
                    line_start: lines.line_of(start),
                    line_end: lines.line_of(end),
                    bases,
                    docstring,
                    body,
                    node_hash: hash,
                });
            } else {
                let mut qualified_name = None;
                if classes[i] != NONE {
                    let class = token(&unit.tokens, items[classes[i]].name);
                    qualified_name = Some(format!(
                        "{}::{}",
                        owner_name(slice(source, class.start, class.end)),
                        name
                    ));
                }
                result.functions.push(ParsedFunction {
                    name,
                    qualified_name,
                    line_start: lines.line_of(start),
                    line_end: lines.line_of(end),
                    args: second,
                    return_type: first,
                    docstring,
                    body,
                    is_async: false,
                    node_hash: hash,
                    override_type: None,
                    override_target: None,
                });
            }
        }
        i += 1;
    }
    imports(source, unit, items, &map, &lines, &mut result);
    variables(source, unit, &map, &lines, &mut result);
    let calls = collect_calls(source, unit, items, &map);
    finish_calls(&mut result, calls, &lines);
    result
}

fn is_class_body(items: &[Item], owner: usize) -> bool {
    owner < items.len() && items[owner].is_class
}

/// Тела безымянных классов: `new class(…) extends X { … }`.
fn anonymous_bodies(unit: &Unit) -> Vec<bool> {
    let mut inside: Vec<bool> = Vec::with_capacity(unit.tokens.len());
    let mut until = 0;
    let mut i = 0;
    while i < unit.tokens.len() {
        inside.push(i < until);
        if i >= until && unit.word(i) == CLASS && !unit.is_member(i) {
            until = anonymous_end(unit, i);
        }
        i += 1;
    }
    inside
}

/// Конец тела безымянного класса с ключевым словом `at`; 0, если класс обычный.
fn anonymous_end(unit: &Unit, at: usize) -> usize {
    let start = declaration_start(unit, at);
    if start == 0 || unit.word(start - 1) != NEW {
        return 0;
    }
    let mut i = at + 1;
    if unit.punct(i) == b'(' && unit.close_of(i) != NONE {
        i = unit.close_of(i) + 1;
    }
    while !unit.ends_statement(i)
        && !matches!(unit.punct(i), b'{' | b'}' | b')' | b']')
        && unit.word(i) != CLASS
    {
        i += 1;
    }
    let close = unit.close_of(i);
    if unit.punct(i) == b'{' && close != NONE {
        close
    } else {
        0
    }
}

/// `use A\B as C, D;` и `require 'x.php'`.
fn imports(
    source: &str,
    unit: &Unit,
    items: &[Item],
    map: &Outline,
    lines: &LineIndex,
    result: &mut ParseResult,
) {
    let anonymous = anonymous_bodies(unit);
    // Концы `include`, внутри которых стоит текущий токен. Каждый хранит свой
    // текст целиком, поэтому вложенность ограничена, как у объявлений.
    let mut outer: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < unit.tokens.len() {
        let code = unit.word(i);
        if (code != USE && code != INCLUDE) || map.owner[i] == SKIPPED || unit.is_member(i) {
            i += 1;
            continue;
        }
        let line = lines.line_of(unit.tokens[i].start);
        if code == INCLUDE {
            while outer.last().is_some_and(|end: &usize| *end <= i) {
                let _ = outer.pop();
            }
            if outer.len() == MAX_IMPORTS {
                i += 1;
                continue;
            }
            let end = expression_end(unit, i + 1, true);
            outer.push(match outer.last() {
                Some(last) => end.min(*last),
                None => end,
            });
            let word = slice(source, unit.tokens[i].start, unit.tokens[i].end).to_ascii_lowercase();
            let kind = if word.starts_with("require") {
                "require"
            } else {
                "include"
            };
            result.imports.push(ParsedImport {
                module: unit.some_text(source, i + 1, end),
                name: None,
                alias: None,
                line,
                kind: kind.to_string(),
            });
            i += 1;
            continue;
        }
        if anonymous[i]
            || is_class_body(items, map.owner[i])
            || (i > 0 && unit.punct(i - 1) == b')')
        {
            i += 1;
            continue;
        }
        i = use_clauses(source, unit, i + 1, line, result);
    }
}

/// Имена после `use`: `A\B as C, D` и группа `A\{B, C as D}`, где у каждого имени
/// общее начало `A\`.
fn use_clauses(
    source: &str,
    unit: &Unit,
    from: usize,
    line: usize,
    result: &mut ParseResult,
) -> usize {
    let mut i = from;
    let mut prefix = String::new();
    loop {
        if (unit.word(i) == FUNCTION || unit.word(i) == CONST) && unit.word(i + 1) != 255 {
            i += 1;
        }
        let module = i;
        if unit.word(i) == 255 || unit.word(i) == VARIABLE {
            return i.max(from);
        }
        i += 1;
        if unit.punct(i) == b'\\' && unit.punct(i + 1) == b'{' && prefix.is_empty() {
            // Начало повторяет каждое имя группы, поэтому длина его ограничена.
            let start = token(&unit.tokens, module).start;
            let end = token(&unit.tokens, module).end;
            prefix = format!("{}\\", owner_name(slice(source, start, end)));
            i += 2;
            continue;
        }
        let mut alias = None;
        if unit.word(i) == AS {
            alias = unit.some_text(source, i + 1, i + 2);
            i += 2;
        }
        if unit.kind(i) == Kind::Other || unit.punct(i) == b'\\' || unit.punct(i) == b'{' {
            return i;
        }
        result.imports.push(ParsedImport {
            module: Some(format!("{prefix}{}", unit.text(source, module, module + 1))),
            name: None,
            alias,
            line,
            kind: "use".to_string(),
        });
        if unit.punct(i) != b',' {
            return i;
        }
        i += 1;
        if unit.ends_statement(i) {
            return i;
        }
    }
}

/// Конец выражения: `;`, запятая, закрывающая скобка, `?>`; при
/// `in_condition` — ещё и `:` внешнего `… ? … : …`.
fn expression_end(unit: &Unit, from: usize, in_condition: bool) -> usize {
    let mut i = from;
    let mut conditions: usize = 0;
    let mut steps = 0;
    while !unit.ends_statement(i) && (!in_condition || steps < MAX_ARGUMENT) {
        steps += 1;
        match unit.punct(i) {
            b',' | b')' | b']' | b'}' => return i,
            b'?' => conditions += 1,
            b':' if in_condition && conditions == 0 => return i,
            b':' => conditions = conditions.saturating_sub(1),
            b'(' | b'[' | b'{' => {
                let close = unit.close_of(i);
                if close != NONE {
                    i = close;
                }
            }
            _ => {}
        }
        i += 1;
    }
    i
}

/// Присваивания прямо в файле: не в скобках, не в `if (…): … endif;`.
fn variables(
    source: &str,
    unit: &Unit,
    map: &Outline,
    lines: &LineIndex,
    result: &mut ParseResult,
) {
    let mut blocks: usize = 0;
    let mut begins = true;
    let mut i = 0;
    while i < unit.tokens.len() {
        if map.owner[i] != NONE {
            begins = true;
            i += 1;
            continue;
        }
        let code = unit.word(i);
        if code == CONTROL || code == ELSE {
            // Альтернативная запись: `if (…):`, `else:`.
            let mut after = i + 1;
            if unit.punct(after) == b'(' {
                let close = unit.close_of(after);
                after = if close == NONE { after + 1 } else { close + 1 };
            }
            let continues = code == ELSE
                || slice(source, unit.tokens[i].start, unit.tokens[i].end)
                    .eq_ignore_ascii_case("elseif");
            if unit.punct(after) == b':' && !continues {
                blocks += 1;
            }
            begins = false;
            i = after.max(i + 1);
            continue;
        }
        if code == END {
            blocks = blocks.saturating_sub(1);
        }
        if begins && code == 0 && unit.punct(i + 1) == b':' {
            // Метка для `goto`.
            i += 2;
            continue;
        }
        if begins && blocks == 0 {
            let end = assignment(source, unit, i, lines, result);
            if end > i {
                // В значении других операторов нет.
                begins = false;
                i = end;
                continue;
            }
        }
        begins = false;
        if unit.ends_statement(i) || unit.punct(i) == b'}' {
            begins = true;
        }
        let close = unit.close_of(i);
        if close != NONE {
            begins = unit.punct(i) == b'{' && !unit.is_index(i);
            i = close;
        }
        i += 1;
    }
}

/// Оператор с токена `from` вида `$a[1]->b = значение;`. Возвращает конец
/// значения либо `from`, если это не присваивание.
fn assignment(
    source: &str,
    unit: &Unit,
    from: usize,
    lines: &LineIndex,
    result: &mut ParseResult,
) -> usize {
    let mut i = from;
    loop {
        let p = unit.punct(i);
        if p == b'=' {
            break;
        }
        let part = unit.word(i) != 255
            || p == ARROW
            || p == SAFE_DOT
            || p == SCOPE
            || p == b'['
            || p == b'('
            || (p == b'{' && unit.is_index(i))
            || p == b'$';
        if !part || (i > from && unit.word(i) != 255 && unit.word(i - 1) != 255) {
            return from;
        }
        let close = unit.close_of(i);
        i = if close == NONE { i + 1 } else { close + 1 };
    }
    let code = unit.word(from);
    if i == from
        || unit.punct(i + 1) == b'&'
        || (code != 255 && code != VARIABLE && unit.word(from + 1) != 255)
        || code == CONTROL
    {
        return from;
    }
    let end = expression_end(unit, i + 1, false);
    if has_word_operator(source, unit, i + 1, end) {
        // `$a = b() or c();` — это `($a = b()) or c()`, а не присваивание.
        return end;
    }
    let value = unit.some_text(source, i + 1, end);
    result.variables.push(ParsedVariable {
        name: unit.text(source, from, i),
        value: value.map(|v: String| truncate_200(v.as_str())),
        line: lines.line_of(unit.tokens[from].start),
    });
    end
}

fn is_word(source: &str, unit: &Unit, i: usize, word: &str) -> bool {
    unit.word(i) != 255
        && slice(source, unit.tokens[i].start, unit.tokens[i].end).eq_ignore_ascii_case(word)
}

/// Есть ли между `from` и `to` вне скобок `and`, `or` или `xor`.
fn has_word_operator(source: &str, unit: &Unit, from: usize, to: usize) -> bool {
    let mut i = from;
    while i < to {
        let close = unit.close_of(i);
        if close != NONE {
            i = close;
        } else if unit.word(i) == INCLUDE {
            // `include` забирает всё выражение справа.
            return false;
        } else if unit.word(i) == KEYWORD
            && (is_word(source, unit, i, "or")
                || is_word(source, unit, i, "and")
                || is_word(source, unit, i, "xor"))
        {
            return true;
        }
        i += 1;
    }
    false
}

/// Начала цепочек `$a->b(c)->d` для каждого токена.
fn chains(unit: &Unit) -> Vec<usize> {
    let mut chains: Vec<usize> = Vec::with_capacity(unit.tokens.len());
    let mut i = 0;
    while i < unit.tokens.len() {
        let mut start = i;
        let p = unit.punct(i);
        if unit.word(i) != 255 {
            if unit.is_member(i) && i >= 2 {
                start = chains[i - 2];
            }
        } else if p == b')' || p == b']' || p == b'}' {
            let open = unit.open_of(i);
            if open != NONE {
                start = open;
                if open >= 2 && unit.is_member(open) {
                    start = chains[open - 2];
                } else if open > 0 && ends_primary(unit, open - 1) {
                    start = chains[open - 1];
                    if start > 0 && unit.word(start - 1) == NEW {
                        start -= 1;
                    }
                }
            }
        }
        chains.push(start);
        i += 1;
    }
    chains
}

/// Кончается ли на токене выражение, за которым может идти `(`, `[` или `->`.
fn ends_primary(unit: &Unit, i: usize) -> bool {
    let code = unit.word(i);
    if code != 255 {
        return code == 0 || code >= TYPE || code == STATIC || unit.is_member(i);
    }
    let p = unit.punct(i);
    if p == b'}' {
        // `$a->{…}`, `${…}`; после прочих `}` начинается новый оператор.
        let open = unit.open_of(i);
        return open != NONE && open > 0 && (unit.is_member(open) || unit.punct(open - 1) == b'$');
    }
    if p == b')' {
        let open = unit.open_of(i);
        if open == NONE {
            return true;
        }
        let before = if open == 0 { 255 } else { unit.word(open - 1) };
        let named = open > 0 && unit.is_member(open - 1);
        if before == CONTROL && !named {
            // `if ($a) ($b)(1);`: скобки условия не вызываются.
            return false;
        }
        // `(string) ($a)->b()`, `return (bool) ($a)(1)` — приведение типа, а не вызов.
        let cast = open + 2 == i && unit.word(open + 1) == TYPE;
        let called = named || before == 0 || before == STATIC || (TYPE..255).contains(&before);
        return !cast || called;
    }
    p == b']' || unit.kind(i) == Kind::Str
}

fn collect_calls(source: &str, unit: &Unit, items: &[Item], map: &Outline) -> Vec<CallSpan> {
    let chains = chains(unit);
    let mut calls = Vec::new();
    let mut i = 1;
    while i < unit.tokens.len() {
        let close = if unit.punct(i) == b'(' && map.owner[i] != SKIPPED {
            unit.close_of(i)
        } else {
            NONE
        };
        let name = if close == NONE {
            NONE
        } else {
            callee(source, unit, &chains, i)
        };
        if name != NONE {
            let owner = map.owner[i];
            let mut caller = "<module>".to_string();
            if owner != NONE && !items[owner].is_class {
                let name = token(&unit.tokens, items[owner].name);
                caller = owner_name(slice(source, name.start, name.end)).to_string();
            }
            // `Foo\bar()`, `\count()`: функция записана под своим именем без пути.
            let text = slice(source, unit.tokens[name].start, unit.tokens[name].end);
            let text = match text.rfind('\\') {
                Some(last) => slice(text, last + 1, text.len()),
                None => text,
            };
            calls.push(CallSpan {
                start: unit.tokens[chains[i - 1]].start,
                end: unit.tokens[close].end,
                caller,
                callee: text.to_string(),
            });
        }
        i += 1;
    }
    calls
}

/// Имя вызываемого для скобки `open` — номер токена либо NONE.
fn callee(source: &str, unit: &Unit, chains: &[usize], open: usize) -> usize {
    let i = open - 1;
    let first = chains[i];
    if first > 0 && unit.word(first - 1) == NEW {
        // `new Foo(…)`; в `new Foo(…)->bar()` вызов — `bar`.
        return NONE;
    }
    let p = unit.punct(i);
    if p == b'}' {
        // `$o->{$name}()`.
        let start = unit.open_of(i);
        let member = start != NONE && start + 1 < i && unit.is_member(start);
        return if member {
            inner_callee(unit, chains, i - 1, start + 1)
        } else {
            NONE
        };
    }
    if p == b')' {
        let start = unit.open_of(i);
        if start == NONE || start + 1 >= i {
            return if start == NONE {
                NONE
            } else {
                inner_callee(unit, chains, i, first)
            };
        }
        if start > 0 && ends_primary(unit, start - 1) {
            // `$a->b(…)(…)`.
            return inner_callee(unit, chains, i, first);
        }
        if start > 0 && unit.word(start - 1) == CONTROL {
            // `if ($a) ($b)(1);`.
            return NONE;
        }
        // `($name)(…)`, но не `(int)(…)`.
        return inner_callee(unit, chains, i - 1, start + 1);
    }
    let code = unit.word(i);
    if code == 255 {
        return NONE;
    }
    if unit.is_member(i) || matches!(code, 0 | VARIABLE | STATIC | PATH) {
        // `exit(1)` и `die(1)` — конструкция языка, `$a->exit(1)` — вызов.
        let leaves = is_word(source, unit, i, "exit")
            || is_word(source, unit, i, "die")
            || is_word(source, unit, i, "\\exit")
            || is_word(source, unit, i, "\\die");
        if in_attribute(unit, i) || (leaves && !unit.is_member(i)) {
            return NONE;
        }
        return i;
    }
    NONE
}

/// Имя для выражения с токена `first` по `last`, которое само вызывается:
/// `$name`, `$a->name`, `$a->name(…)`.
fn inner_callee(unit: &Unit, chains: &[usize], last: usize, first: usize) -> usize {
    let (mut last, mut first) = (last, first);
    while unit.punct(last) == b')' && unit.open_of(last) == first && first + 1 < last {
        // `(($a->b))(…)`: лишние скобки.
        last -= 1;
        first += 1;
    }
    if chains[last] != first || (first > 0 && unit.word(first - 1) == NEW) {
        return NONE;
    }
    let code = unit.word(last);
    if code != 255 {
        if unit.is_member(last) {
            // `{A::B}()` и `{A::$b}()`: константа и поле, а не имя вызова.
            return if unit.punct(last - 1) == SCOPE {
                NONE
            } else {
                last
            };
        }
        return if code == VARIABLE || code == 0 {
            last
        } else {
            NONE
        };
    }
    if unit.punct(last) != b')' {
        return NONE;
    }
    let open = unit.open_of(last);
    if open != NONE && open > 0 && unit.is_member(open - 1) && unit.word(open - 1) != 255 {
        open - 1
    } else {
        NONE
    }
}

/// `#[Name(…)]`, `#[A, B(…)]`: имя атрибута.
fn in_attribute(unit: &Unit, name: usize) -> bool {
    let mut i = name;
    let mut steps = 0;
    while i > 0 && steps < 64 {
        i -= 1;
        steps += 1;
        match unit.punct(i) {
            b'[' => return i > 0 && unit.punct(i - 1) == b'#',
            b',' => {}
            b')' => {
                let open = unit.open_of(i);
                if open == NONE {
                    return false;
                }
                i = open;
            }
            _ => {
                if unit.word(i) == 255 {
                    return false;
                }
            }
        }
    }
    false
}

impl Unit {
    fn kind(&self, i: usize) -> Kind {
        if i < self.tokens.len() {
            self.tokens[i].kind
        } else {
            Kind::Other
        }
    }
}
