//! Сборка записей в порядке текста: функции, классы, подключения, вызовы.

use super::declarator::Record;
use super::lexer::{
    ASM, ATTRIBUTE, CALL_MODIFIER, DECLTYPE, Directive, DirectiveLine, ENUM, LEAD, LITERAL,
    MODIFIER, NEW, NOEXCEPT, OPERATOR_CAST, OPERATOR_NAME, PRIMITIVE, SIZED, SIZEOF, STATEMENT,
    STATIC_ASSERT, STRUCT, TEMPLATE, TYPEDEF, USING, VIRTUAL, block_comment_end,
};
use super::{DOC, FunctionAt, NO_RECORD, NOT_CALL, UPPER, Unit};
use crate::outline::MAX_NESTING;
use crate::text::{
    CallSpan, NONE, at, finish_calls, is_name_byte, is_name_start, line_end, owner_name, slice,
};
use crate::tokens::{AND_AND, ARROW, ELLIPSIS, Kind, SCOPE, token};
use ci_base::lines::LineIndex;
use ci_base::types::{
    ParseResult, ParsedClass, ParsedFunction, ParsedImport, node_hash, operator_name,
};

/// Предел просмотра имён после `typedef struct {…}` в токенах.
const MAX_DECLARATORS: usize = 1000;

/// Участок с одним автором вызовов: тело функции (имя) либо класса (`<module>`).
#[derive(Debug, Clone)]
struct Region {
    end: usize,
    caller: String,
    class: Option<String>,
}

struct Emitter {
    result: ParseResult,
    calls: Vec<CallSpan>,
    regions: Vec<Region>,
    /// Начало выражения, которое кончается на токене.
    chains: Vec<usize>,
    /// Открытые скобки: (номер, список аргументов вызова).
    open: Vec<(usize, bool)>,
    /// Запись, которой дал имя `typedef` или `using`: её токен и это имя.
    owner: (usize, String),
    /// Сколько ещё байт можно потратить на повторы текста одной записи: у
    /// `typedef struct {…} A, B, C;` каждое имя хранит всё объявление.
    spare: usize,
}

pub fn emit(source: &str, unit: &Unit) -> ParseResult {
    let lines = LineIndex::new(source);
    let mut out = Emitter {
        result: ParseResult {
            lines_total: source.lines().count(),
            ..ParseResult::default()
        },
        calls: Vec::new(),
        regions: vec![Region {
            end: usize::MAX,
            caller: "<module>".to_string(),
            class: None,
        }],
        chains: chains(unit),
        open: Vec::new(),
        owner: (NONE, String::new()),
        spare: source.len().saturating_mul(4),
    };
    let mut next_function = 0;
    let mut next_directive = 0;
    let mut i = 0;
    while i <= unit.len() {
        while let Some(region) = out.regions.last() {
            if region.end > i {
                break;
            }
            let _ = out.regions.pop();
        }
        while next_directive < unit.directives.len() && unit.directives[next_directive].before <= i
        {
            out.directive(source, &unit.directives[next_directive], &lines);
            next_directive += 1;
        }
        if i == unit.len() {
            break;
        }
        while next_function < unit.functions.len() && unit.functions[next_function].start < i {
            next_function += 1;
        }
        let mut target = NONE;
        if next_function < unit.functions.len() && unit.functions[next_function].start == i {
            target = out.function(source, unit, unit.functions[next_function], &lines);
            next_function += 1;
        } else if unit.word(i) == STRUCT || unit.word(i) == ENUM {
            target = out.record(source, unit, i, &lines);
        } else if unit.word(i) == TYPEDEF || unit.word(i) == USING {
            out.type_names(source, unit, i, &lines);
        }
        if target != NONE && target > i {
            // Из директив внутри пропущенного заголовка нужны только подключения.
            while next_directive < unit.directives.len()
                && unit.directives[next_directive].before < target
            {
                let line = &unit.directives[next_directive];
                if line.kind == Directive::Include {
                    out.directive(source, line, &lines);
                }
                next_directive += 1;
            }
            i = target;
            continue;
        }
        out.token(source, unit, i);
        i += 1;
    }
    let mut result = out.result;
    finish_calls(&mut result, out.calls, &lines);
    result
}

/// Для каждого токена — начало цепочки `a.b(c)->d`, которая на нём кончается.
fn chains(unit: &Unit) -> Vec<usize> {
    let mut chains: Vec<usize> = Vec::with_capacity(unit.len());
    let mut i = 0;
    while i < unit.len() {
        let mut start = i;
        let word = unit.word(i);
        if i > 0 && unit.is_concatenated(i) {
            chains.push(chains[i - 1]);
            i += 1;
            continue;
        }
        if word != 255 {
            if i >= 2 && (word == 0 || word == OPERATOR_NAME) {
                let before = unit.punct(i - 1);
                if before == b'.' || before == ARROW {
                    start = chains[i - 2];
                } else if before == SCOPE {
                    let scope = unit.word(i - 2) == 0 || unit.angle(i - 2) != NONE;
                    start = if scope { chains[i - 2] } else { i - 1 };
                } else if unit.word(i - 1) == TEMPLATE
                    && i >= 3
                    && (unit.punct(i - 2) == b'.' || unit.punct(i - 2) == ARROW)
                {
                    start = chains[i - 3];
                }
            }
        } else {
            let p = unit.punct(i);
            let open = if p == b'>' {
                unit.angle(i)
            } else {
                unit.pair(i)
            };
            let closing = p == b')' || p == b']' || p == b'>' || p == b'}';
            if closing && open != NONE && open < i {
                start = open;
                if open > 0 {
                    let callable = unit.ends_primary(open - 1)
                        || (p == b')' && unit.word(open - 1) == super::lexer::SIZEOF);
                    let brace =
                        p == b'}' && !(unit.word(open - 1) == 0 || unit.punct(open - 1) == b'>');
                    // `A{1}(2).b()`.
                    let applied = p != b'}'
                        && unit.punct(open - 1) == b'}'
                        && unit.pair(open - 1) != NONE
                        && chains[open - 1] < unit.pair(open - 1);
                    if (callable && !brace) || applied {
                        start = chains[open - 1];
                    }
                    if p == b'}' && unit.cpp {
                        start = unit.lambda_of(open, &chains).min(start);
                    }
                }
            }
        }
        chains.push(start);
        i += 1;
    }
    chains
}

impl Emitter {
    fn caller(&self) -> String {
        match self.regions.last() {
            Some(region) => region.caller.clone(),
            None => "<module>".to_string(),
        }
    }

    fn class(&self) -> Option<String> {
        match self.regions.last() {
            Some(region) => region.class.clone(),
            None => None,
        }
    }

    fn directive(&mut self, source: &str, line: &DirectiveLine, lines: &LineIndex) {
        match line.kind {
            Directive::Include => {
                let path = include_path(source, line.argument, line.end);
                self.result.imports.push(ParsedImport {
                    module: if path.is_empty() {
                        None
                    } else {
                        Some(path.to_string())
                    },
                    name: None,
                    alias: None,
                    line: lines.line_of(line.start),
                    kind: "include".to_string(),
                });
            }
            Directive::If | Directive::Elif => self.condition_calls(source, line),
            _ => {}
        }
    }

    /// Вызовы макросов в условии `#if`.
    fn condition_calls(&mut self, source: &str, line: &DirectiveLine) {
        let bytes = source.as_bytes();
        let mut i = line.argument;
        while i < line.end {
            let b = at(bytes, i);
            if b == b'/' && at(bytes, i + 1) == b'/' {
                return;
            }
            if b == b'/' && at(bytes, i + 1) == b'*' {
                i = block_comment_end(bytes, i);
                continue;
            }
            if b.is_ascii_digit() || is_name_start(b) {
                let start = i;
                while i < line.end && is_name_byte(at(bytes, i)) {
                    i += 1;
                }
                let name = slice(source, start, i);
                let mut open = i;
                while at(bytes, open) == b' ' {
                    open += 1;
                }
                if !b.is_ascii_digit() && at(bytes, open) == b'(' && name != "defined" {
                    let caller = self.caller();
                    self.calls.push(CallSpan {
                        start,
                        end: line.end,
                        caller,
                        callee: name.to_string(),
                    });
                }
                continue;
            }
            i += 1;
        }
    }

    /// Записать функцию; вернуть позицию, с которой продолжать обход.
    fn function(&mut self, source: &str, unit: &Unit, f: FunctionAt, lines: &LineIndex) -> usize {
        let name = declared_name(source, unit, f);
        if name.is_empty() {
            return f.end;
        }
        if is_reserved(name.as_str()) {
            // `else if (b) {…}` сразу после `#else`: вызовы в нём принадлежат
            // окружающей функции.
            return if f.body == NONE { f.end } else { f.body };
        }
        if self.regions.len() > MAX_NESTING {
            return if f.body == NONE { f.end } else { f.body };
        }
        let start = token(&unit.tokens, f.start).start;
        let end = token(&unit.tokens, f.end.saturating_sub(1)).end;
        let body = slice(source, start, end);
        let class = self.class();
        let mut args = None;
        let mut parameters = f.parameters;
        if parameters != NONE && parameters > 0 && unit.punct(parameters - 1) == b')' {
            // `int (*name(int a))(int)`: свои параметры — внутри скобок.
            let inner = declared_token(unit, f) + 1;
            let group = unit.pair(parameters - 1);
            if group != NONE && group < inner && inner < parameters && unit.punct(inner) == b'(' {
                parameters = inner;
            }
        }
        let close = unit.pair(parameters);
        if parameters != NONE && close != NONE {
            let text = slice(
                source,
                token(&unit.tokens, parameters).start,
                token(&unit.tokens, close).end,
            );
            args = Some(text.to_string());
        }
        let mut return_type = None;
        if f.type_start != NONE && f.type_end > f.type_start {
            let text = slice(
                source,
                token(&unit.tokens, f.type_start).start,
                token(&unit.tokens, f.type_end - 1).end,
            );
            return_type = Some(text.to_string());
        }
        self.result.functions.push(ParsedFunction {
            qualified_name: class.as_ref().map(|c: &String| format!("{}::{}", c, name)),
            name: name.clone(),
            line_start: lines.line_of(start),
            line_end: lines.line_of(end),
            args,
            return_type,
            docstring: docstring(source, unit, f.start),
            body: body.to_string(),
            is_async: false,
            node_hash: node_hash(body),
            override_type: None,
            override_target: None,
        });
        if f.body == NONE {
            return f.end;
        }
        self.regions.push(Region {
            end: f.end,
            caller: String::from(owner_name(name.as_str())),
            class,
        });
        // Значения параметров: `void f(int x = g())`.
        let mut i = f.parameters.saturating_add(1);
        while i < unit.pair(f.parameters) && i < f.body {
            self.token(source, unit, i);
            i += 1;
        }
        let next = f.initializers.min(f.body);
        self.signature(source, unit, i, next);
        next
    }

    /// Вызовы после списка параметров: `-> decltype(f(x))`, `noexcept(noexcept(f(x)))`.
    fn signature(&mut self, source: &str, unit: &Unit, from: usize, to: usize) {
        let mut i = from;
        while i < to {
            let close = unit.close_of(i + 1, to);
            if matches!(unit.word(i), DECLTYPE | NOEXCEPT)
                && unit.punct(i + 1) == b'('
                && close != NONE
            {
                i += 2;
                while i < close {
                    self.token(source, unit, i);
                    i += 1;
                }
            }
            i += 1;
        }
    }

    /// Имена, которые `typedef struct {…} Имя;` и `using Имя = struct {…};` дают записи
    /// с телом: каждое — отдельный тип с текстом всего объявления. Имя, равное тегу, не
    /// повторяется; указатели и массивы (`*Имя`, `Имя[1]`) записываются, только когда
    /// другого имени у типа нет. `at` — номер слова `typedef` или `using`.
    fn type_names(&mut self, source: &str, unit: &Unit, at: usize, lines: &LineIndex) {
        let alias = unit.word(at) == USING;
        let mut i = at + 1;
        if alias {
            i = unit.skip_modifiers(at + 2, unit.len());
            if unit.word(at + 1) != 0 || unit.punct(i) != b'=' {
                return;
            }
            i += 1;
        }
        while unit.word(i) == MODIFIER {
            i += 1;
        }
        if !matches!(unit.word(i), STRUCT | ENUM) || unit.marked(i, NO_RECORD) {
            return;
        }
        let r = unit.record(i, unit.len());
        if r.body == NONE || self.regions.len() > MAX_NESTING {
            return;
        }
        let (mut names, end) = unit.type_declarators(r.end);
        if alias {
            names = vec![at + 1];
        }
        let tag = slice(
            source,
            token(&unit.tokens, r.name).start,
            token(&unit.tokens, r.name_end.saturating_sub(1)).end,
        );
        let tagged = r.name_end > r.name;
        if names.is_empty() && !tagged {
            names = unit.first_declared(r.end, end);
        }
        let mut first = at;
        if at > 0 && slice_of(source, unit, at - 1) == "__extension__" {
            first -= 1;
        }
        let start = token(&unit.tokens, first).start;
        let body = slice(source, start, token(&unit.tokens, end - 1).end);
        let line_end = lines.line_of(token(&unit.tokens, end - 1).end);
        let bases = base_classes(source, unit, i, r);
        let docstring = docstring(source, unit, first);
        for name in names {
            let text = slice_of(source, unit, name);
            if tagged && text == tag {
                continue;
            }
            if self.owner.0 == i {
                if self.spare < body.len() {
                    return;
                }
                self.spare -= body.len();
            } else {
                self.owner = (i, String::from(owner_name(text)));
            }
            self.result.classes.push(ParsedClass {
                name: text.to_string(),
                line_start: lines.line_of(start),
                line_end,
                bases: bases.clone(),
                docstring: docstring.clone(),
                body: body.to_string(),
                node_hash: node_hash(body),
            });
        }
    }

    /// Записать структуру, класс или перечисление и войти в тело. Безымянная запись своей
    /// строки не даёт, а её методы и вложенные записи принадлежат внешнему классу либо
    /// имени из `typedef`.
    fn record(&mut self, source: &str, unit: &Unit, i: usize, lines: &LineIndex) -> usize {
        if unit.marked(i, NO_RECORD)
            || (unit.word(i) == STRUCT && i > 0 && unit.word(i - 1) == ENUM)
        {
            return NONE;
        }
        // В аргументах вызова `struct x` — ошибка разбора, записи нет.
        if let Some((open, true)) = self.open.last() {
            if *open + 1 == i || unit.punct(i - 1) == b',' {
                return NONE;
            }
        }
        let r = unit.record(i, unit.len());
        let inside = if r.body == NONE { r.end } else { r.body + 1 };
        if self.regions.len() > MAX_NESTING {
            return inside;
        }
        if r.name_end == r.name {
            if r.body != NONE {
                let class = if self.owner.0 == i {
                    Some(self.owner.1.clone())
                } else {
                    self.class()
                };
                self.regions.push(Region {
                    end: r.end,
                    caller: "<module>".to_string(),
                    class,
                });
            }
            return inside;
        }
        let name = slice(
            source,
            token(&unit.tokens, r.name).start,
            token(&unit.tokens, r.name_end - 1).end,
        );
        let start = token(&unit.tokens, i).start;
        let end = token(&unit.tokens, r.end - 1).end;
        let body = slice(source, start, end);
        self.result.classes.push(ParsedClass {
            name: name.to_string(),
            line_start: lines.line_of(start),
            line_end: lines.line_of(end),
            bases: base_classes(source, unit, i, r),
            docstring: if unit.marked(i, DOC)
                || (i > 0 && matches!(unit.word(i - 1), MODIFIER | NEW))
            {
                docstring(source, unit, i)
            } else {
                None
            },
            body: body.to_string(),
            node_hash: node_hash(body),
        });
        if r.body != NONE {
            self.regions.push(Region {
                end: r.end,
                caller: "<module>".to_string(),
                class: Some(String::from(owner_name(name))),
            });
        }
        inside
    }

    /// Обычный токен: скобки и вызовы.
    fn token(&mut self, source: &str, unit: &Unit, i: usize) {
        while let Some((open, _)) = self.open.last() {
            let close = unit.pair(*open);
            if close == NONE || close < i || *open > i {
                let _ = self.open.pop();
            } else {
                break;
            }
        }
        if unit.punct(i) == b'{' {
            // Тело лямбды в аргументах — уже не аргументы.
            self.open.push((i, false));
        }
        if unit.punct(i) != b'(' {
            return;
        }
        let pair = unit.pair(i);
        let close = if pair == NONE && self.is_torn(unit, i) {
            i
        } else {
            pair
        };
        if close == NONE || close < i {
            return;
        }
        let name = callee(unit, &self.chains, i);
        if pair != NONE {
            self.open.push((i, name != NONE));
        }
        if name == NONE {
            return;
        }
        let mut text = slice(source, unit.tokens[name].start, unit.tokens[name].end).to_string();
        if is_reserved(text.as_str()) || is_cast_operator(text.as_str()) {
            return;
        }
        if unit.word(name) == OPERATOR_NAME {
            text = operator_name(text.as_str());
        }
        let caller = self.caller();
        self.calls.push(CallSpan {
            start: unit.tokens[self.chains[i - 1]].start,
            end: unit.tokens[close].end,
            caller,
            callee: text,
        });
    }
}

impl Emitter {
    /// `x = f(a,`, где закрывает скобку другая ветка `#if`: в теле функции это всё равно
    /// вызов. Перед именем стоит знак или `return`, а не тип.
    fn is_torn(&self, unit: &Unit, open: usize) -> bool {
        if open == 0 || unit.word(open - 1) != 0 || self.caller() == "<module>" {
            return false;
        }
        let first = unit.path_start(open - 1);
        first > 0
            && !matches!(unit.punct(first - 1), b'*' | b'&' | b'>')
            && matches!(unit.word(first - 1), 255 | LEAD | STATEMENT)
    }
}

/// Текст одного токена.
fn slice_of<'a>(source: &'a str, unit: &Unit, i: usize) -> &'a str {
    let found = token(&unit.tokens, i);
    slice(source, found.start, found.end)
}

/// Слово языка, которое не бывает именем функции: управляющая конструкция или
/// встроенный тип.
fn is_reserved(name: &str) -> bool {
    matches!(
        name,
        "if" | "else"
            | "for"
            | "while"
            | "do"
            | "switch"
            | "case"
            | "return"
            | "void"
            | "bool"
            | "char"
            | "short"
            | "int"
            | "long"
            | "float"
            | "double"
            | "signed"
            | "unsigned"
    )
}

/// `static_cast<T>(x)` — приведение типа, а не вызов шаблона.
fn is_cast_operator(name: &str) -> bool {
    matches!(
        name,
        "static_cast" | "dynamic_cast" | "const_cast" | "reinterpret_cast"
    )
}

/// Токен имени перед скобкой `open` и число скобок вокруг него: `(name)(x)`,
/// `((name))(x)`. Если имени там быть не может — NONE.
fn unwrapped(unit: &Unit, chains: &[usize], open: usize) -> (usize, usize) {
    let mut i = open - 1;
    // `(name)(x)` и `((name))(x)`.
    let mut steps = 0;
    while unit.punct(i) == b')' && steps < 16 {
        let start = unit.pair(i);
        if start == NONE || start > i || i < 2 {
            return (NONE, 0);
        }
        let primary = start > 0 && unit.ends_primary(start - 1) && !unit.is_cast(start - 1);
        if primary || (start > 0 && unit.is_condition(start - 1)) {
            return (NONE, 0);
        }
        if start > 0
            && unit.word(start - 1) != 255
            && unit.word(start - 1) >= super::lexer::SIZEOF
            && unit.word(start - 1) <= ATTRIBUTE
        {
            return (NONE, 0);
        }
        // `a.~decltype(a)()`.
        if start > 1 && unit.word(start - 1) == DECLTYPE && unit.punct(start - 2) == b'~' {
            return (NONE, 0);
        }
        // `(a->b)(x)` — вызов поля `b`.
        let field = matches!(unit.punct(i - 2), b'.' | ARROW) && chains[i - 1] == start + 1;
        // `(a.*b)(x)`.
        let pointed = i > 4
            && unit.punct(i - 2) == b'*'
            && unit.punct(i - 3) == b'.'
            && chains[i - 4] == start + 1;
        // `(*(a.b))(x)` — вызов по указателю, имени у него нет.
        let nested = unit.punct(i - 1) == b')' && unit.pair(i - 1) == start + 1;
        // `(std::numeric_limits<int>::max)()`, `(std::max)(a, b)`. С одним аргументом
        // это приведение типа, `(ns::T)(a)`.
        let last = unit.pair(open);
        let several = last != NONE && last > open && unit.next_comma(open + 1, last) < last;
        let mut word = i - 1;
        if several && unit.punct(word) == b'>' && unit.angle(word) != NONE {
            // `(f<T>)(a, b)`.
            word = unit.angle(word).saturating_sub(1);
        }
        let scoped = (last == open + 1 || several)
            && word > start
            && (word < i - 1 || unit.is_scope(i - 2))
            && unit.word(word) == 0
            && unit.path_start(word) == start + 1;
        if start + 2 != i && !nested && !field && !pointed && !scoped {
            return (NONE, 0);
        }
        i -= 1;
        steps += 1;
    }
    (i, steps)
}

/// Имя вызываемой функции для скобки `open`: номер токена либо NONE.
fn callee(unit: &Unit, chains: &[usize], open: usize) -> usize {
    if open == 0 {
        return NONE;
    }
    let (last, steps) = unwrapped(unit, chains, open);
    if last == NONE {
        return NONE;
    }
    // `f<T>(x)`: имя стоит перед списком аргументов шаблона.
    let mut i = last;
    if unit.punct(last) == b'>' {
        let angle = unit.angle(last);
        if angle == NONE
            || angle == 0
            || angle > last
            || !matches!(unit.word(angle - 1), 0 | OPERATOR_NAME)
        {
            return NONE;
        }
        i = angle - 1;
    }
    // Начало пути `ns::A<T>::f`: по тому, что стоит перед ним, видно, вызов ли это.
    let first = unit.path_start(i);
    // `(foo_t)(unsigned char)x` — два приведения подряд.
    let casted = matches!(
        unit.word(open + 1),
        PRIMITIVE | SIZED | MODIFIER | STRUCT | ENUM
    );
    // `(foo_t)(long)(x)` — вызов `foo_t(long)`.
    let alone = unit.pair(open) == open + 2
        && unit.punct(open + 3) == b'('
        && (!unit.cpp || matches!(unit.word(open + 1), SIZED | MODIFIER));
    if steps > 0 && casted && !alone && unit.punct(open + 2) != b'(' && unit.punct(open + 2) != b'{'
    {
        return NONE;
    }
    // `(foo_t)(bar_t)x` — тоже: вызов таким продолжиться не может.
    let mut close = unit.pair(open);
    // `(a)(b)(c)x`.
    let mut casts = 0;
    while steps > 0 && close != NONE && unit.punct(close + 1) == b'(' && casts < 16 {
        close = unit.pair(close + 1);
        casts += 1;
    }
    if steps > 0 && close != NONE {
        let word = unit.word(close + 1);
        let next = matches!(unit.kind_of(close + 1), Kind::Number | Kind::Str)
            || matches!(unit.punct(close + 1), b'!' | b'~')
            || matches!(word, 0 | LITERAL | SIZEOF);
        // `(foo_t)(bar_t){1, 2}` — приведённый составной литерал.
        let literal = unit.punct(close + 1) == b'{' && i > 0 && unit.punct(i - 1) == b'(';
        if next || literal {
            return NONE;
        }
    }
    let code = unit.word(i);
    // C++: `int(x)`, `short()`.
    let sized = code == SIZED && !(i > 0 && matches!(unit.word(i - 1), SIZED | PRIMITIVE));
    let single = code == PRIMITIVE && !(i > 0 && unit.word(i - 1) == SIZED);
    let typed = (single || sized) && unit.cpp && steps == 0;
    // C++: `return operator()(x);`, `a->operator[](1)`, `if (a) static_assert(…);`.
    let applied = code == OPERATOR_NAME;
    let asserted =
        code == STATIC_ASSERT && i > 0 && (unit.punct(i - 1) == b')' || unit.word(i - 1) == LEAD);
    let known = code == 0 || typed || applied || asserted;
    if !known || unit.marked(i, NOT_CALL) || unit.marked(last, NOT_CALL) {
        return NONE;
    }
    // `A::~A()`.
    if i > 1 && unit.punct(i - 1) == b'~' && unit.is_scope(i - 2) {
        return NONE;
    }
    if first > 0 {
        let before = unit.punct(first - 1);
        // `asm __volatile__(…)`.
        if unit.word(first - 1) == ASM {
            return NONE;
        }
        if matches!(unit.word(first - 1), NEW | TEMPLATE | STRUCT | ENUM) {
            return NONE;
        }
        if before == b'~' && first > 1 && matches!(unit.punct(first - 2), b'.' | ARROW) {
            return NONE;
        }
        if before == b')' {
            let start = unit.pair(first - 1);
            if start != NONE && start > 0 && unit.word(start - 1) == NEW {
                return NONE;
            }
        }
        let mut first = first;
        while first > 0 && unit.word(first - 1) == MODIFIER {
            first -= 1;
        }
        let before = unit.punct(first.wrapping_sub(1));
        let after = unit.pair(open).saturating_add(1);
        let next = unit.punct(after);
        let marked = matches!(unit.word(after), MODIFIER | NOEXCEPT);
        // `A<B() &&>`, но не `a < b() && c > d`.
        let joined = matches!(next, b'&' | AND_AND)
            && (!matches!(unit.word(after + 1), 255 | MODIFIER | NOEXCEPT)
                || matches!(unit.kind_of(after + 1), Kind::Number | Kind::Str)
                || matches!(
                    unit.punct(after + 1),
                    b'!' | b'~' | b'-' | b'+' | b'*' | b'('
                ));
        if (before == b'<' || before == b',')
            && !joined
            && (marked
                || matches!(
                    next,
                    b'>' | b',' | b'(' | b'[' | b'*' | b'&' | ELLIPSIS | AND_AND
                ))
            && unit.is_type_group(open)
            && inside_angle(unit, first)
        {
            return NONE;
        }
    }
    // `(STACK_OF(X) *) x`.
    let mut star = unit.pair(open).saturating_add(1);
    while unit.punct(star) == b'*' || unit.word(star) == MODIFIER {
        star += 1;
    }
    if unit.punct(star) == b')' && unit.punct(star - 1) != b')' {
        return NONE;
    }
    // `(foo_t (*)(int)) x`, `(foo_t (*)[3]) x` — приведение к указателю.
    // `(foo_t(__stdcall *)(int)) x`, `(foo_t (**)(int)) x` — тоже.
    let called = matches!(unit.word(open + 1), 0 | CALL_MODIFIER) && unit.punct(open + 2) == b'*';
    let star = if called { open + 2 } else { open + 1 };
    if matches!(unit.punct(star), b'*' | b'&' | AND_AND) {
        let mut end = star + 1;
        while matches!(unit.punct(end), b'*' | b'&' | AND_AND) || unit.word(end) == MODIFIER {
            end += 1;
        }
        if unit.punct(end) == b')' {
            return NONE;
        }
    }
    i
}

impl Unit {
    /// Имена после записи с телом: `} Имя, *Указатель, Массив[2];`. Возвращает токены
    /// простых имён и конец объявления вместе с `;`.
    fn type_declarators(&self, from: usize) -> (Vec<usize>, usize) {
        let mut names: Vec<usize> = Vec::new();
        let mut i = from;
        let to = self.len().min(from.saturating_add(MAX_DECLARATORS));
        // Первый токен имени и число токенов в нём, кроме пометок.
        let mut first = NONE;
        let mut count = 0;
        loop {
            let p = self.punct(i);
            let ends = i >= to || p == b';' || p == b'}' || p == b')';
            if ends || p == b',' {
                if count == 1 && self.word(first) == 0 {
                    names.push(first);
                }
                if ends {
                    let end = if p == b';' { i + 1 } else { i };
                    return (names, end);
                }
                first = NONE;
                count = 0;
                i += 1;
                continue;
            }
            let word = self.word(i);
            if matches!(word, MODIFIER | CALL_MODIFIER) {
                i += 1;
                continue;
            }
            if word == ATTRIBUTE {
                i = self.after_group(i, to);
                continue;
            }
            if count == 1 && word == 0 && self.word(first) == 0 {
                // `} PACKED Имя;`, `} ALIGNED(8) Имя;`, `} Имя PACKED;`.
                if self.marked(i, UPPER) && !self.marked(first, UPPER) {
                    i = self.after_group(i, to);
                    continue;
                }
                if self.marked(first, UPPER) && !self.marked(i, UPPER) {
                    first = i;
                    i += 1;
                    continue;
                }
            }
            if count == 0 {
                first = i;
                if word == 0 && self.marked(i, UPPER) && self.punct(i + 1) == b'(' {
                    i = self.after_group(i, to);
                    count = if self.word(i) == 0 { 1 } else { 2 };
                    continue;
                }
            }
            count += 1;
            let close = self.close_of(i, to);
            i = if close == NONE { i + 1 } else { close + 1 };
        }
    }

    /// Имя первого описателя: `*Имя`, `Имя[1]`, `(*Имя)(int)`.
    fn first_declared(&self, from: usize, to: usize) -> Vec<usize> {
        let mut i = from;
        while i < to && self.punct(i) != b',' {
            if self.word(i) == 0 {
                return vec![i];
            }
            i = if self.word(i) == ATTRIBUTE {
                self.after_group(i, to)
            } else {
                i + 1
            };
        }
        Vec::new()
    }

    /// Начало пути `a::B<T>::name`, который кончается именем `i`.
    fn path_start(&self, i: usize) -> usize {
        let mut start = i;
        let mut steps = 0;
        while start > 0 && steps < 32 {
            steps += 1;
            if start > 1 && self.word(start - 1) == TEMPLATE && self.is_scope(start - 2) {
                // `A::template b<T>::f`.
                start -= 1;
            }
            if !self.is_scope(start - 1) {
                return start;
            }
            if start < 2 {
                return start - 1;
            }
            let before = start - 2;
            let open = if self.punct(before) == b'>' {
                self.angle(before)
            } else if self.punct(before) == b')' {
                self.pair(before)
            } else {
                NONE
            };
            start = if self.word(before) == 0 {
                before
            } else if open != NONE && open > 0 && open < before && self.word(open - 1) != 255 {
                open - 1
            } else {
                return start - 1;
            };
        }
        start
    }

    /// `"a" "b"`, `NAME "b"`, `"a" NAME`: продолжение склеенной строки.
    fn is_concatenated(&self, i: usize) -> bool {
        let before = self.kind_of(i - 1) == Kind::Str;
        if self.kind_of(i) == Kind::Str {
            return before || self.word(i - 1) == 0;
        }
        before && self.word(i) == 0
    }

    /// `[&](int a) mutable {…}().b()`: начало лямбды, чьё тело открывает `body`.
    fn lambda_of(&self, body: usize, chains: &[usize]) -> usize {
        let mut last = body;
        let mut steps = 0;
        while last > 0 && steps < 8 {
            last -= 1;
            steps += 1;
            if !matches!(self.word(last), MODIFIER | NOEXCEPT | CALL_MODIFIER) {
                break;
            }
        }
        let start = chains[last];
        let ended = self.punct(last) == b']' || self.punct(last) == b')';
        let close = self.pair(start);
        if ended
            && self.punct(start) == b'['
            && close != NONE
            && close <= last
            && super::is_lambda_start(&self.tokens, &self.pairs, close)
        {
            return start;
        }
        NONE
    }

    /// `(long)`, `(foo_t *)`: приведение, которое кончается скобкой `close`.
    fn is_cast(&self, close: usize) -> bool {
        let open = self.pair(close);
        if self.punct(close) != b')' || open == NONE || open + 1 >= close {
            return false;
        }
        if open > 0 {
            let before = self.word(open - 1);
            let keyword = (super::lexer::SIZEOF..=ATTRIBUTE).contains(&before);
            if keyword || self.ends_primary(open - 1) {
                return false;
            }
        }
        let first = self.word(open + 1);
        let named = first == 0
            && open + 2 < close
            && self.punct(open + 2) == b'*'
            && self.punct(close - 1) == b'*';
        named || matches!(first, PRIMITIVE | SIZED | STRUCT | MODIFIER)
    }
}

/// Стоит ли имя `i` прямо в списке аргументов шаблона: там это тип функции.
fn inside_angle(unit: &Unit, i: usize) -> bool {
    let mut k = i;
    let mut steps = 0;
    while k > 0 && steps < 256 {
        k -= 1;
        steps += 1;
        let p = unit.punct(k);
        if p == b'<' {
            let close = unit.angle(k);
            return close != NONE && close > i;
        }
        if p == b')' || p == b']' || p == b'>' {
            let open = if p == b'>' {
                unit.angle(k)
            } else {
                unit.pair(k)
            };
            if open == NONE || open > k {
                return false;
            }
            k = open;
        } else if p == b'(' || p == b'[' || p == b'{' || p == b';' || p == b'}' {
            return false;
        }
    }
    false
}

/// Имя функции: первое имя в описателе, которое не пространство имён.
fn declared_name(source: &str, unit: &Unit, f: FunctionAt) -> String {
    let i = declared_token(unit, f);
    if i >= unit.len() {
        return String::new();
    }
    let start = unit.tokens[i].start;
    let mut end = unit.tokens[i].end;
    match unit.word(i) {
        OPERATOR_NAME => {
            // `operator ""_km`: слово после кавычек — часть имени.
            if slice(source, start, end).ends_with('"') && unit.word(i + 1) == 0 {
                end = unit.tokens[i + 1].end;
            }
            operator_name(slice(source, start, end))
        }
        // `operator const char*()`: имя — всё до скобок с параметрами.
        OPERATOR_CAST if f.parameters != NONE && f.parameters > i => operator_name(slice(
            source,
            start,
            token(&unit.tokens, f.parameters).start,
        )),
        _ => slice(source, start, end).to_string(),
    }
}

fn declared_token(unit: &Unit, f: FunctionAt) -> usize {
    if f.name != NONE {
        return f.name;
    }
    first_name(unit, f)
}

/// Имя в описателе функции: последнее в пути `ns::A<T>::f` либо операция.
fn first_name(unit: &Unit, f: FunctionAt) -> usize {
    let mut i = f.declarator;
    while i < f.declarator_end && i < unit.len() {
        let code = unit.word(i);
        if code == OPERATOR_NAME || code == OPERATOR_CAST {
            return i;
        }
        if i == f.parameters {
            return NONE;
        }
        if code == 0 {
            let angle = unit.angle(i + 1);
            if angle != NONE && angle > i && unit.is_scope(angle + 1) {
                i = angle + 1;
            } else if !unit.is_scope(i + 1) {
                return i;
            }
        } else if code == ATTRIBUTE {
            i = unit.after_group(i, unit.len());
            continue;
        } else if code == PRIMITIVE && f.type_start != NONE && f.parameters == NONE {
            return i;
        }
        i += 1;
    }
    NONE
}

/// Предки класса C++ через запятую, без `public`, `private`, `virtual`:
/// `class A : public B, private ns::C<int>` → `B, ns::C<int>`. У перечисления
/// после двоеточия стоит тип, а не предок.
fn base_classes(source: &str, unit: &Unit, at: usize, r: Record) -> Option<String> {
    if !unit.cpp || unit.word(at) == ENUM || r.body == NONE {
        return None;
    }
    let mut i = r.name_end;
    if unit.word(i) == VIRTUAL {
        // `class A final : B`.
        i += 1;
    }
    if unit.punct(i) != b':' {
        return None;
    }
    i += 1;
    let mut bases = String::new();
    while i < r.body {
        let end = unit.qualified_end(i, r.body);
        if end == i {
            // Уровень доступа, `virtual`, атрибут, запятая или `...`.
            i = unit.skip_modifiers(i, r.body).max(i + 1);
            continue;
        }
        if !bases.is_empty() {
            bases.push_str(", ");
        }
        let start = token(&unit.tokens, i).start;
        bases.push_str(slice(source, start, token(&unit.tokens, end - 1).end));
        i = end;
    }
    if bases.is_empty() { None } else { Some(bases) }
}

fn include_path(source: &str, from: usize, to: usize) -> &str {
    let bytes = source.as_bytes();
    let mut start = from;
    while start < to && (at(bytes, start) == b' ' || at(bytes, start) == b'\t') {
        start += 1;
    }
    let first = at(bytes, start);
    let mut end = start;
    if first == b'"' || first == b'<' {
        let close = if first == b'"' { b'"' } else { b'>' };
        end += 1;
        while end < to && at(bytes, end) != close {
            end += 1;
        }
        end = (end + 1).min(to);
    } else {
        while end < to && is_name_byte(at(bytes, end)) {
            end += 1;
        }
        if at(bytes, end) == b'(' {
            while end < to && at(bytes, end) != b')' {
                end += 1;
            }
            end = (end + 1).min(to);
        }
    }
    slice(source, start, end)
}

/// Комментарии подряд перед токеном: между ними и токеном нет ни других
/// токенов, ни директив.
fn docstring(source: &str, unit: &Unit, first: usize) -> Option<String> {
    let bytes = source.as_bytes();
    let mut texts: Vec<&str> = Vec::new();
    let mut after = 0;
    let d = unit
        .directives
        .partition_point(|line: &DirectiveLine| line.before <= first);
    if d > 0 && unit.directives[d - 1].before == first {
        let line = &unit.directives[d - 1];
        after = line.end;
        // Комментарий в строке `#endif`, `#else`, `#ifdef` — сосед объявления.
        if line.kind == Directive::Endif
            || line.kind == Directive::Else
            || line.kind == Directive::Ifdef
        {
            let mut i = line.argument;
            while i < line.end {
                if at(bytes, i) == b'/' && at(bytes, i + 1) == b'/' {
                    let end = line_end(bytes, i).min(line.end);
                    texts.push(slice(source, i, end));
                    i = end;
                } else if at(bytes, i) == b'/' && at(bytes, i + 1) == b'*' {
                    let end = block_comment_end(bytes, i);
                    texts.push(slice(source, i, end));
                    i = end;
                }
                i += 1;
            }
        }
    }
    let mut c = unit
        .comments
        .partition_point(|comment: &crate::tokens::Comment| comment.before < first);
    while c < unit.comments.len() && unit.comments[c].before == first {
        if unit.comments[c].start >= after {
            texts.push(slice(source, unit.comments[c].start, unit.comments[c].end));
        }
        c += 1;
    }
    if texts.is_empty() {
        return None;
    }
    Some(texts.join("\n"))
}
