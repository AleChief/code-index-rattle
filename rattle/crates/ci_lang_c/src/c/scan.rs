//! Проход по операторам: определения функций и пометки объявлений.

use super::declarator::Tail;
use super::lexer::{
    ACCESS, ASM, ATTRIBUTE, AUTO, CALL_MODIFIER, CASE, CONCEPT, CONDITION, DECLTYPE, DEFAULT,
    DELETE, Directive, ENUM, EXPLICIT, EXTERN, FRIEND, LEAD, LOOP, MODIFIER, NAMESPACE, NEW,
    NOEXCEPT, OPERATOR_CAST, OPERATOR_NAME, PRIMITIVE, REQUIRES, SIZED, STATEMENT, STRUCT,
    TEMPLATE, TRY, TYPEDEF, TYPENAME, USING, VIRTUAL,
};
use super::{DOC, FunctionAt, LINE_START, NO_RECORD, NOT_CALL, QUALIFIER, UPPER, Unit};
use crate::text::NONE;
use crate::tokens::{AND_AND, ARROW, Kind, SCOPE};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Верхний уровень файла и пространства имён.
    Top,
    /// Тело класса, структуры или объединения.
    Class,
    /// Тело функции и вложенные блоки.
    Block,
    /// Список значений в фигурных скобках.
    Values,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Range {
    from: usize,
    to: usize,
    place: Place,
    /// Функция, чьё это тело, и участок, в котором она стоит.
    owner: usize,
    outer: Place,
}

struct Scanner {
    work: Vec<Range>,
    /// Участок, который разбирается сейчас.
    now: Range,
    /// Объявление начато словом `friend`.
    friendly: bool,
    /// Перед объявлением стоит `template <…>`.
    templated: bool,
    /// Среди спецификаторов объявления есть `typedef`.
    aliased: bool,
}

/// `[[deprecated("x")]]`: у атрибута скобки, а не вызов.
fn mark_attributes(unit: &mut Unit) {
    let mut i = 0;
    while i + 1 < unit.len() {
        let close = unit.pair(i);
        let inner = unit.pair(i + 1);
        let found = unit.punct(i) == b'['
            && unit.punct(i + 1) == b'['
            && close != NONE
            && inner != NONE
            && close == inner.saturating_add(1);
        if !found {
            i += 1;
            continue;
        }
        i += 2;
        while i < inner {
            let end = unit.close_of(i, inner);
            if unit.punct(i) == b'(' && end != NONE {
                unit.mark(i - 1, NOT_CALL);
                i = end;
            }
            i += 1;
        }
    }
}

/// `[](double(*f)(int)) {…}`, `[]<class T>(T a) {…}`: в скобках лямбды —
/// параметры, а не вызовы.
fn mark_lambdas(unit: &mut Unit) {
    // Концы объемлющих списков: вложенный уже размечен вместе с ними.
    let mut lists: Vec<usize> = Vec::new();
    let mut i = 0;
    while i + 1 < unit.len() {
        let start = unit.pair(i);
        if unit.punct(i) != b']'
            || start > i
            || (start > 0 && (unit.ends_primary(start - 1) || unit.word(start - 1) == DELETE))
        {
            i += 1;
            continue;
        }
        let mut open = i + 1;
        let angle = unit.angle(open);
        if unit.punct(open) == b'<' && angle != NONE && angle > open {
            while open < angle {
                if unit.word(open) == STRUCT {
                    unit.mark(open, NO_RECORD);
                }
                open += 1;
            }
            open = angle + 1;
        }
        let close = unit.pair(open);
        while lists.last().is_some_and(|end: &usize| *end < i) {
            let _ = lists.pop();
        }
        if unit.punct(open) == b'(' && close != NONE && close > open && lists.len() < 16 {
            unit.mark_parameters(open, close);
            lists.push(close);
        }
        i += 1;
    }
}

/// `(STACK_OF(a)) b`: приведение к типу.
fn mark_casts(unit: &mut Unit) {
    let mut i = 0;
    while i + 3 < unit.len() {
        let open = i + 2;
        let named = unit.punct(i) == b'('
            && matches!(unit.word(i + 1), 0 | PRIMITIVE)
            && unit.punct(open) == b'(';
        let close = if named { unit.pair(open) } else { NONE };
        if close != NONE
            && close > open
            && unit.punct(close + 1) == b')'
            // `decltype(g(a)) x`, `if constexpr (g(a)) x = 1;` — не приведения.
            && !(i > 0
                && (unit.ends_primary(i - 1)
                    || !matches!(unit.word(i - 1), 255 | STATEMENT | LEAD | CASE)))
            && unit.is_cast_operand(close + 2)
            && unit.is_parameters(open, close, 1)
        {
            unit.mark(i + 1, NOT_CALL);
            unit.mark_parameters(open, close);
        }
        i += 1;
    }
}

pub fn scan(unit: &mut Unit) {
    let all = unit.len();
    if unit.cpp {
        mark_attributes(unit);
        mark_lambdas(unit);
    }
    mark_casts(unit);
    let file = Range {
        from: 0,
        to: all,
        place: Place::Top,
        owner: NONE,
        outer: Place::Top,
    };
    let mut scanner = Scanner {
        work: vec![file],
        now: file,
        friendly: false,
        templated: false,
        aliased: false,
    };
    while let Some(range) = scanner.work.pop() {
        scanner.now = range;
        if range.place == Place::Values {
            scanner.inner(unit, range.from, range.to);
            continue;
        }
        let mut i = range.from;
        while i < range.to {
            let place = scanner.now.place;
            let next = scanner.item(unit, i, range.to, place);
            i = if next > i { next } else { i + 1 };
        }
    }
    unit.functions.sort_by(|a, b| a.start.cmp(&b.start));
}

/// Слово, с которого внутри незаконченного выражения начинается новый оператор.
fn starts_statement(code: u8) -> bool {
    match code {
        0
        | PRIMITIVE
        | SIZED
        | STRUCT
        | ENUM
        | MODIFIER
        | CONDITION
        | LOOP
        | LEAD
        | STATEMENT
        | CASE
        | DEFAULT
        | TRY
        | TEMPLATE
        | NAMESPACE
        | USING
        | EXTERN
        | ACCESS
        | AUTO
        | super::lexer::TYPEDEF
        | FRIEND
        | super::lexer::EXPLICIT
        | ATTRIBUTE => true,
        _ => false,
    }
}

impl Scanner {
    fn push(&mut self, from: usize, to: usize, place: Place) {
        if from < to {
            let (owner, outer) = if place == Place::Block {
                (self.now.owner, self.now.outer)
            } else {
                (NONE, place)
            };
            self.work.push(Range {
                from,
                to,
                place,
                owner,
                outer,
            });
        }
    }

    /// Тело функции, которая будет записана следующей.
    fn push_body(&mut self, unit: &Unit, from: usize, to: usize) {
        if from < to {
            let owner = unit.functions.len();
            self.work.push(Range {
                from,
                to,
                place: Place::Block,
                owner,
                outer: self.now.place,
            });
        }
    }

    /// Один оператор или объявление с позиции `i`: позиция после него.
    fn item(&mut self, unit: &mut Unit, i: usize, to: usize, place: Place) -> usize {
        if unit.punct(i) == b'{' {
            let close = unit.close_of(i, to);
            if close == NONE {
                return i + 1;
            }
            self.push(i + 1, close, Place::Block);
            return close + 1;
        }
        let code = unit.word(i);
        let macro_end = match place {
            Place::Top | Place::Class => unit.lonely_macro(i, to),
            _ => unit.lonely_word(i, to),
        };
        if macro_end != NONE {
            return macro_end;
        }
        if place == Place::Block && unit.is_lonely_call(i, to) {
            return self.expression(unit, i, unit.pair(i + 1) + 1);
        }
        match code {
            255 => match unit.punct(i) {
                b';' | b'}' | b')' | b']' | b',' | b':' => i + 1,
                b'~' | SCOPE => self.declaration(unit, i, to, place, false),
                b'[' if unit.punct(i + 1) == b'[' => self.declaration(unit, i, to, place, false),
                _ => self.expression(unit, i, to),
            },
            CONDITION | LOOP => {
                let mut open = i + 1;
                while open < to && !matches!(unit.word(open), 255 | CONDITION | LOOP) {
                    open += 1;
                }
                let close = if unit.punct(open) == b'(' {
                    unit.close_of(open, to)
                } else {
                    NONE
                };
                if close == NONE {
                    return i + 1;
                }
                self.condition(unit, i, open + 1, close);
                close + 1
            }
            LEAD | TRY | DEFAULT | ACCESS => i + 1,
            FRIEND => self.declaration(unit, i, to, place, true),
            CASE => self.case_label(unit, i, to),
            STATEMENT | ASM | CONCEPT => self.expression(unit, i, to),
            NAMESPACE => {
                let mut open = i + 1;
                while open < to && (unit.word(open) != 255 || unit.is_scope(open)) {
                    open += 1;
                }
                open + 1
            }
            EXTERN if i + 1 < to && unit.tokens[i + 1].kind == Kind::Str => {
                if unit.punct(i + 2) == b'{' {
                    i + 3
                } else {
                    self.declaration(unit, i + 2, to, place, true)
                }
            }
            MODIFIER if unit.word(i + 1) == NAMESPACE => i + 1,
            TEMPLATE => self.template(unit, i, to, place),
            USING => {
                if unit.word(i + 1) == NAMESPACE {
                    return i + 2;
                }
                self.using(unit, i, to)
            }
            0 if unit.punct(i + 1) == b':' => i + 2,
            _ => self.declaration(unit, i, to, place, false),
        }
    }

    /// `if (auto a{b()})`: скобка `open` — начальное значение переменной, а не
    /// часть выражения `a && B{}(c)`.
    fn is_condition_value(&self, unit: &Unit, from: usize, open: usize, to: usize) -> bool {
        let close = unit.close_of(open, to);
        let ended = close != NONE && (close + 1 >= to || unit.punct(close + 1) == b';');
        let first = unit.skip_modifiers(from, to);
        let end = unit.type_end(first, to);
        if !ended || end == NONE || end >= open {
            return false;
        }
        // `a && B{}` — выражение, `auto&& b{}` — нет.
        let joined = unit.punct(end) == AND_AND && unit.word(first) != AUTO;
        !joined && self.pointers(unit, end, to) + 1 == open
    }

    /// Скобки после `if`, `while`, `for`: объявление бывает только в первой части,
    /// а в `if` и `while` — ещё и только с начальным значением.
    fn condition(&mut self, unit: &mut Unit, word: usize, from: usize, to: usize) {
        let mut end = from;
        let mut value = false;
        while end < to && unit.punct(end) != b';' {
            match unit.punct(end) {
                b'=' => value = true,
                b'{' => value = value || self.is_condition_value(unit, from, end, to),
                _ => {}
            }
            if unit.punct(end) != b'=' {
                let close = unit.close_of(end, to);
                if close != NONE {
                    end = close;
                }
            }
            end += 1;
        }
        let end = end.min(to);
        let first = unit.is_loop(word) || end < to;
        if first || value {
            self.push(from, end, Place::Block);
        } else {
            self.inner(unit, from, end);
        }
        self.inner(unit, end, to);
    }

    /// `friend class X;` — не запись о классе.
    fn friend(&mut self, unit: &mut Unit, at: usize) {
        if unit.word(at + 1) == STRUCT || unit.word(at + 1) == ENUM {
            unit.mark(at + 1, NO_RECORD);
        }
    }

    fn case_label(&mut self, unit: &Unit, from: usize, to: usize) -> usize {
        let mut i = from + 1;
        let mut ternary = 0;
        while i < to {
            match unit.punct(i) {
                b'?' => ternary += 1,
                b':' => {
                    if ternary == 0 {
                        return i + 1;
                    }
                    ternary -= 1;
                }
                b';' | b'{' | b'}' => return i,
                b'(' => {
                    let close = unit.close_of(i, to);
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

    fn template(&mut self, unit: &mut Unit, i: usize, to: usize, place: Place) -> usize {
        let mut next = i + 1;
        if unit.punct(next) == b'<' {
            let mut close = unit.angle(next);
            if close == NONE || close >= to {
                close = next;
            }
            let mut k = next;
            while k < close {
                if unit.word(k) == STRUCT {
                    unit.mark(k, NO_RECORD);
                }
                // `template <class T, void f(T)>`: параметр — функция.
                let typed = matches!(unit.word(k), 0 | PRIMITIVE | SIZED)
                    || matches!(unit.punct(k), b'*' | b'&' | b'<' | b',')
                    || (unit.punct(k) == b'>' && unit.angle(k) != NONE);
                let last = unit.close_of(k + 2, close);
                if typed && unit.word(k + 1) == 0 && unit.punct(k + 2) == b'(' && last != NONE {
                    unit.mark(k + 1, NOT_CALL);
                    unit.mark_parameters(k + 2, last);
                    k = last;
                }
                k += 1;
            }
            next = close + 1;
        }
        if unit.word(next) == TEMPLATE {
            return next;
        }
        if unit.word(next) == REQUIRES {
            next = unit.constraint_end(next + 1, to);
        }
        if unit.word(next) == USING || unit.word(next) == TEMPLATE {
            return next;
        }
        // `template <class T>`, а дальше строки `NON_NULL(1, 2)` и `EXPORT class X {…}`.
        let mut after = unit.lonely_macro(next, to);
        while after != NONE {
            next = after;
            after = unit.lonely_macro(next, to);
        }
        if unit.word(next) == TEMPLATE {
            // `template <class T> EXPORT template <class U> …`.
            return next;
        }
        self.declaration(unit, next, to, place, true)
    }

    /// `using X = …;`: справа тип, имена перед скобками — не вызовы.
    fn using(&mut self, unit: &mut Unit, from: usize, to: usize) -> usize {
        let mut i = from + 1;
        let mut angle = 0;
        if unit.word(i) == ENUM {
            // `using enum X;`.
            unit.mark(i, NO_RECORD);
        }
        while i < to && unit.punct(i) != b';' && unit.punct(i) != b'}' {
            if unit.word(i) == DECLTYPE {
                i = unit.after_group(i, to).max(i + 1);
                continue;
            }
            if unit.punct(i) == b'{' {
                i = self.brace(unit, i, to) + 1;
                continue;
            }
            if unit.punct(i - 1) == b'=' || unit.word(i - 1) == MODIFIER {
                // `using X = struct {…};`
                let record = matches!(unit.word(i), STRUCT | ENUM);
                if record && unit.record(i, to).body != NONE {
                    self.record_body(unit, i, to);
                    i = unit.record(i, to).end.max(i + 1);
                    continue;
                }
            }
            let close = unit.angle(i);
            if close != NONE && close > i {
                angle = angle.max(close);
            }
            let name = matches!(unit.word(i), 0 | PRIMITIVE | SIZED);
            if name && unit.punct(i + 1) == b'(' {
                let before = unit.punct(i - 1);
                let value =
                    i < angle && (before == b'.' || before == ARROW || !unit.is_type_group(i + 1));
                // `int (*)(int (*c)(char))`.
                let last = unit.close_of(i + 1, to);
                let pointer =
                    unit.punct(i + 2) == b'*' && last != NONE && unit.punct(last + 1) == b'(';
                if (before != b'(' || pointer) && !value {
                    unit.mark(i, NOT_CALL);
                }
            }
            i += 1;
        }
        i
    }

    /// Объявление, определение функции либо, если это не они, выражение.
    /// `prefixed` — перед началом стоит `template <…>` или `extern "C"`.
    fn declaration(
        &mut self,
        unit: &mut Unit,
        given: usize,
        to: usize,
        place: Place,
        prefixed: bool,
    ) -> usize {
        let mut from = given;
        let mut at = unit.skip_modifiers(from, to);
        let friend = unit.word(at) == FRIEND;
        if friend {
            // `constexpr friend T f()`.
            self.friend(unit, at);
            from = at + 1;
            at = unit.skip_modifiers(from, to);
        }
        let mut start = from;
        if at >= to {
            return to;
        }
        let code = unit.word(at);
        let named = code == 0 || unit.is_scope(at);
        if place == Place::Block && !prefixed && named && unit.is_branch(given) {
            // `if (a) ar & NVP(b);`: телом ветки объявление не бывает.
            return self.expression(unit, at, to);
        }
        if unit.punct(at) == b'~' || code == OPERATOR_NAME || code == OPERATOR_CAST {
            return self.untyped(unit, start, at, to, place);
        }
        let mut type_end = unit.type_end(at, to);
        if type_end == NONE {
            return self.expression(unit, at, to);
        }
        if unit.word(type_end - 1) == SIZED {
            // `long (*name)(int)`, а не вызов `long(1)`.
            unit.mark(type_end - 1, NOT_CALL);
        }
        if code == STRUCT || code == ENUM {
            self.record_body(unit, at, to);
            // Комментарий перед `struct` — его сосед, если запись стоит сама по
            // себе либо не первой: `struct A {…};`, `typedef /* c */ struct A {…} B;`.
            let alone = place != Place::Class && unit.punct(type_end) == b';';
            if alone || at > from || prefixed {
                unit.mark(at, DOC);
            }
        } else if code == 0 || code == 255 {
            if unit.is_scope(type_end) {
                return self.untyped(unit, start, at, to, place);
            }
            if unit.punct(type_end) == b'(' {
                let special = prefixed || place == Place::Class || at > from;
                if unit.is_function_pointer(type_end, special) {
                    // `Foo (*name)(int a);`, `typedef foo (*name)(…);`
                    unit.mark(type_end - 1, NOT_CALL);
                } else if at > from
                    && place != Place::Class
                    && unit.punct(at - 1) != b']'
                    && type_end == at + 1
                    && unit.is_plain_end(unit.close_of(type_end, to).saturating_add(1))
                {
                    // `typedef MACRO(*name);`, `static MACRO(name) = 0;`.
                    unit.mark(type_end - 1, NOT_CALL);
                } else if at > from && unit.is_array_pointer(type_end) {
                    unit.mark(type_end - 1, NOT_CALL);
                } else if !unit.cpp {
                    let next = self.macro_type(unit, start, at, type_end, to, place);
                    if next.0 {
                        return next.1;
                    }
                    type_end = next.1;
                } else if unit.punct(unit.close_of(type_end, to).saturating_add(1)) == b'('
                    && (at > from || unit.is_wrapped_name(type_end))
                    && (at > from || unit.is_defined_after(type_end, to))
                {
                    // `typedef foo (name)(…);`, `T (max)() {…}`.
                    unit.mark(type_end - 1, NOT_CALL);
                } else if unit.is_array_function(type_end) {
                    unit.mark(type_end - 1, NOT_CALL);
                } else {
                    return self.untyped(unit, start, at, to, place);
                }
            }
        }
        let mut type_start = at;
        // Лишние слова между типом и именем: макросы вида EXPORT.
        let mut declarator = type_end;
        loop {
            declarator = unit.skip_modifiers(declarator, to);
            let word = unit.word(declarator);
            if unit.cpp && (word == STRUCT || word == ENUM) {
                unit.mark(declarator, NO_RECORD);
                declarator += 1;
                continue;
            }
            if word == STRUCT || word == ENUM {
                unit.mark(declarator, NO_RECORD);
                start = declarator + 1;
                type_start = start;
                type_end = unit.type_end(start, to);
                if type_end == NONE {
                    return start;
                }
                declarator = type_end;
                continue;
            }
            if word == PRIMITIVE || word == SIZED || word == AUTO || word == TYPENAME {
                declarator += 1;
                continue;
            }
            if unit.cpp && word == super::lexer::DECLTYPE {
                // `EXPORT constexpr decltype(f(1)) name(…)`.
                let end = unit.type_end(declarator, to);
                if end != NONE && end > declarator {
                    declarator = end;
                    continue;
                }
            }
            break;
        }
        let head = FunctionAt {
            start,
            end: start,
            body: NONE,
            name: NONE,
            declarator,
            declarator_end: declarator,
            type_start,
            type_end,
            parameters: NONE,
            initializers: NONE,
        };
        self.friendly = friend;
        self.templated = prefixed;
        self.aliased = false;
        while start < type_start {
            self.aliased = self.aliased || unit.word(start) == TYPEDEF;
            start += 1;
        }
        self.declarators(unit, head, to, place)
    }

    /// Тело записи: обходится отдельно, как список членов.
    fn record_body(&mut self, unit: &mut Unit, at: usize, to: usize) {
        let record = unit.record(at, to);
        if record.body == NONE {
            return;
        }
        let close = unit.pair(record.body);
        // `class A {…} __attribute__((aligned(4)));`: внутрь оригинал не смотрит.
        let mut i = close + 1;
        while i < record.end {
            unit.mark(i, NOT_CALL);
            i += 1;
        }
        let place = if unit.word(at) == ENUM {
            Place::Values
        } else {
            Place::Class
        };
        self.push(record.body + 1, close, place);
    }

    /// C: `S(X) *a, *b = c;` в блоке. Первым в блоке это объявление всегда, а
    /// дальше — только если выражением не прочесть (`certain` либо `*const`,
    /// `= {`) или звёздочек несколько. `next` — первая звёздочка.
    fn is_pointer_declaration(
        &mut self,
        unit: &Unit,
        start: usize,
        next: usize,
        to: usize,
        certain: bool,
    ) -> bool {
        let line = unit
            .directives
            .partition_point(|line: &super::lexer::DirectiveLine| line.before < start);
        let opened = line < unit.directives.len()
            && unit.directives[line].before == start
            && matches!(
                unit.directives[line].kind,
                Directive::If | Directive::Ifdef | Directive::Elif | Directive::Else
            );
        let first = opened || start == 0 || matches!(unit.punct(start - 1), b'{' | b'(');
        let mut sure = certain || first;
        let mut i = next;
        while i < to {
            let mut stars = if i == next { 0 } else { 1 };
            while i < to && (unit.punct(i) == b'*' || unit.word(i) == MODIFIER) {
                stars += if unit.word(i) == MODIFIER { 2 } else { 1 };
                i += 1;
            }
            sure = sure || stars > 1;
            if unit.word(i) != 0 {
                return false;
            }
            i += 1;
            while matches!(unit.punct(i), b'[' | b'(') && unit.close_of(i, to) != NONE {
                let close = unit.close_of(i, to);
                if unit.punct(i) == b'(' {
                    if !unit.is_parameters(i, close, 0) {
                        return false;
                    }
                    sure = sure || unit.has_parameter(i, close, true);
                }
                i = close + 1;
            }
            if unit.punct(i) == b'=' {
                sure = sure || unit.punct(i + 1) == b'{';
                while i < to && !matches!(unit.punct(i), b',' | b';') {
                    let close = unit.close_of(i, to);
                    i = if close == NONE { i + 1 } else { close + 1 };
                }
            }
            if unit.punct(i) != b',' {
                return sure && (i >= to || unit.punct(i) == b';');
            }
            i += 1;
        }
        false
    }

    /// C: `NAME(x)` в начале оператора. Оригинал видит здесь то тип-макрос, то
    /// вызов. Возвращает (разобрано целиком, позиция дальше).
    fn macro_type(
        &mut self,
        unit: &mut Unit,
        start: usize,
        name: usize,
        open: usize,
        to: usize,
        place: Place,
    ) -> (bool, usize) {
        let close = unit.close_of(open, to);
        if close == NONE || open != name + 1 {
            return (true, self.expression(unit, name, to));
        }
        let next = close + 1;
        if unit.punct(next) == b'{' && next < to {
            return (true, self.macro_block(unit, start, name, open, to));
        }
        let single = open + 1 < close && unit.next_comma(open + 1, close) == close;
        let code = unit.word(next);
        let declared = code == 0
            || code == PRIMITIVE
            || code == SIZED
            || code == MODIFIER
            || code == STRUCT
            || code == ENUM;
        let pointer = unit.punct(next) == b'*';
        if next < to && (declared || pointer) && single && unit.is_parameters(open, close, 0) {
            // `S(X) *a = b;` — объявление, `S(x) * a;` — умножение.
            let certain = start < name || unit.word(open + 1) == STRUCT;
            if !pointer
                || place != Place::Block
                || self.is_pointer_declaration(unit, start, next, to, certain)
            {
                unit.mark(name, NOT_CALL);
                return (false, next);
            }
        }
        (true, self.expression(unit, name, to))
    }

    /// C: `NAME(x) {…}`. С одним именем в скобках оригинал считает `NAME` типом,
    /// а имя в скобках — именем функции.
    fn macro_block(
        &mut self,
        unit: &mut Unit,
        start: usize,
        name: usize,
        open: usize,
        to: usize,
    ) -> usize {
        let close = unit.pair(open);
        let body_close = unit.close_of(close + 1, to);
        let mut inner = open + 1;
        while unit.punct(inner) == b'*' {
            inner += 1;
        }
        // `TEST_IMPL(sizeof) {`: именем бывает и ключевое слово.
        let code = unit.word(inner);
        let named = code == 0 || (code != 255 && inner + 1 == close);
        // `wrap(open(int a)) {`: функция `open` с типом `wrap`.
        let last = unit.close_of(inner + 1, close);
        let applied = code == 0
            && unit.punct(inner + 1) == b'('
            && last != NONE
            && last + 1 == close
            && unit.is_parameters(inner + 1, last, 0);
        let after = unit.punct(inner + 1);
        let simple = applied
            || named
                && (inner + 1 == close
                    || (after == b'[' && unit.pair(inner + 1).saturating_add(1) == close));
        if !simple || body_close == NONE {
            return close + 1;
        }
        self.push_body(unit, close + 2, body_close);
        if applied {
            unit.mark_parameters(inner + 1, last);
        }
        unit.functions.push(FunctionAt {
            start,
            end: body_close + 1,
            body: close + 1,
            name: if code == 0 { NONE } else { inner },
            declarator: open,
            declarator_end: close + 1,
            type_start: name,
            type_end: name + 1,
            parameters: if applied { inner + 1 } else { NONE },
            initializers: NONE,
        });
        body_close + 1
    }

    /// C++: имя сразу со скобкой — конструктор, деструктор, операция
    /// преобразования, макрос с телом либо вызов.
    fn untyped(
        &mut self,
        unit: &mut Unit,
        start: usize,
        at: usize,
        to: usize,
        place: Place,
    ) -> usize {
        let open = unit.declared_end(at, to);
        if unit.punct(open) != b'(' {
            return self.expression(unit, at.max(start), to);
        }
        let close = unit.close_of(open, to);
        if close == NONE {
            return self.expression(unit, at, to);
        }
        let list = unit.close_of(close + 2, to);
        if place != Place::Block
            && unit.word(close + 1) == 0
            && unit.punct(close + 2) == b'('
            && list != NONE
            && unit.punct(list + 1) == b';'
            && (unit.has_declaration(close + 2, list)
                || (close + 4 == list && unit.word(close + 3) == PRIMITIVE))
        {
            // `API(char *) f(int a);` — объявление `f`.
            unit.mark(close + 1, NOT_CALL);
        }
        let first = if unit.is_scope(at) { at + 1 } else { at };
        let special = unit.word(first) != 0
            || unit.word(open - 1) != 0
            || unit.punct(open.saturating_sub(2)) == b'~';
        if unit.is_literal(open, close, to) {
            // `M(T) { a(b) };` — составное значение, а не функция `M`.
            unit.mark(open - 1, NOT_CALL);
            let body = close + 1;
            let last = unit.close_of(body, to);
            self.push(body + 1, last, Place::Values);
            return last + 1;
        }
        let parameters = unit.is_parameters(open, close, 1)
            || unit.is_returning(open, close, 1)
            || unit.has_declaration(open, close)
            || unit.has_array(open, close)
            || (unit.punct(close + 1) == b'{' && unit.has_reference(open, close));
        // `TEST("name", T, int) {`: строка и число параметрами не бывают.
        let literal = matches!(unit.kind_of(open + 1), Kind::Str | Kind::Number);
        let parameters = parameters && !(literal && start == at && !special);
        // `get<1>(a.b()) = 0;` — присваивание.
        let assigned = !parameters
            && place != Place::Class
            && unit.punct(open - 1) == b'>'
            && unit.punct(close + 1) == b'=';
        // В теле функции `FOR_EACH(a, b) {…}` — вызов макроса с блоком, `x.at(i) = 0;` —
        // присваивание: функций там не определяют.
        let looped = place == Place::Block
            && start == at
            && (unit.punct(close + 1) == b'=' || (open == at + 1 && !special));
        if !assigned && !looped && (parameters || special || place == Place::Class) {
            // `public: A() : B(1) {` внутри блока — выражение, а не конструктор.
            let mut after = close + 1;
            while unit.word(after) == NOEXCEPT {
                after += 1;
            }
            let after = unit.punct(after);
            // В блоке это понятно оригиналу только с начала оператора.
            let first = start == 0 || matches!(unit.punct(start - 1), b'{' | b'}' | b';' | b'>');
            let empty = place == Place::Block
                && !first
                && (open + 1 == close && after == b':' || after == b'=');
            let head = FunctionAt {
                start,
                end: start,
                body: NONE,
                name: NONE,
                declarator: at,
                declarator_end: open,
                type_start: NONE,
                type_end: NONE,
                parameters: open,
                initializers: NONE,
            };
            if !empty {
                if let Some(end) = self.definition(unit, head, at, open, close, to, place) {
                    return end;
                }
            }
        }
        let guide = unit.type_end(close + 2, to);
        if unit.punct(close + 1) == ARROW && guide != NONE && unit.punct(guide) == b';' {
            // `template <…> X(A) -> X<A>;`.
            unit.mark(open - 1, NOT_CALL);
            unit.mark_parameters(open, close);
            return close + 1;
        }
        let operator = unit.word(open - 1) == OPERATOR_NAME || unit.word(at) == OPERATOR_NAME;
        if place == Place::Block && start == at && operator {
            // `Base::operator=(other);`, `operator()<T>(a);`.
            return self.expression(unit, at, to);
        }
        let template = unit.word(first) == 0 && unit.punct(open - 1) == b'>';
        // `SIZE_CHECK(uint8_t);`, `A(B(int x));`: тип в скобках бывает только у
        // объявления.
        // Одинокое слово вроде `static` оригинал принимает за имя, а `new` — нет.
        // Функция без типа вне класса не объявляется: `CHECK(f(1), T&);` — вызов макроса.
        let called = place != Place::Class && start == at && unit.word(at) == 0;
        let declared = unit.punct(close + 1) == b';'
            && !called
            && if open + 2 == close {
                matches!(
                    unit.word(open + 1),
                    PRIMITIVE | NEW | DELETE | REQUIRES | super::lexer::SIZEOF
                )
            } else {
                unit.has_parameter(open, close, true) && !unit.has_value(open, close)
            };
        // `template <class T> M(A<T>);`, `private: explicit A() = default;`.
        let declared = declared
            || (start > 0
                && unit.punct(start - 1) == b'>'
                && unit.angle(start - 1) != NONE
                && unit.word(unit.angle(start - 1).wrapping_sub(1)) == TEMPLATE)
            || (place == Place::Block && start < at && unit.word(at - 1) == EXPLICIT);
        if place == Place::Class || declared || (special && !template && unit.punct(at) != b'~') {
            unit.mark(open - 1, NOT_CALL);
            if place == Place::Class || declared || unit.has_parameter(open, close, true) {
                unit.mark_parameters(open, close);
            } else {
                // `A::operator=(b.c());`.
                self.inner(unit, open + 1, close);
            }
            return close + 1;
        }
        self.expression(unit, at, to)
    }

    /// Описатели через запятую после типа.
    fn declarators(&mut self, unit: &mut Unit, head: FunctionAt, to: usize, place: Place) -> usize {
        let mut i = head.declarator;
        let mut first = true;
        while i < to {
            let mut begin = i;
            i = self.pointers(unit, i, to);
            let mut named = false;
            if unit.punct(i) == b'(' {
                let close = unit.close_of(i, to);
                if close == NONE {
                    return i + 1;
                }
                let plain = unit.cpp
                    && place == Place::Block
                    && i == head.type_end
                    && head.start + 1 == i
                    && unit.word(head.start) == PRIMITIVE
                    && unit.punct(close + 1) == b';';
                if plain {
                    // `void(a.b());`.
                    return self.expression(unit, head.start, to);
                }
                let array = unit.cpp && unit.punct(close + 1) == b'[' && i == head.type_end;
                if array && (place == Place::Class || head.start < head.type_start) {
                    // `static int (*a)[3]`; без спецификатора оригинал видит
                    // здесь вызов `int(*a)` и индекс.
                    unit.mark(i - 1, NOT_CALL);
                }
                let inner = unit.pair(close - 1);
                if array && unit.punct(close - 1) == b')' && inner > i && inner < close {
                    // `char (&f(int))[3] {…}`.
                    if unit.is_array_function(i) {
                        unit.mark(i - 1, NOT_CALL);
                        unit.mark(inner - 1, NOT_CALL);
                        unit.mark_parameters(inner, close - 1);
                    }
                    let mut last = close;
                    while unit.punct(last + 1) == b'[' && unit.close_of(last + 1, to) != NONE {
                        last = unit.pair(last + 1);
                    }
                    if let Some(end) = self.definition(unit, head, begin, inner, last, to, place) {
                        return end;
                    }
                }
                if i > 0 && unit.punct(close + 1) == b'(' {
                    let special = self.templated
                        || place == Place::Class
                        || head.start < head.type_start
                        || !unit.cpp;
                    let plain = !unit.is_pointer_start(i + 1);
                    if unit.word(i - 1) == PRIMITIVE
                        && (plain || unit.is_function_pointer(i, special))
                    {
                        unit.mark(i - 1, NOT_CALL);
                    }
                    unit.mark(close - 1, NOT_CALL);
                }
                unit.mark_parameters(i, close);
                i = close + 1;
                named = true;
            } else if unit.punct(i) == b'[' && unit.word(head.type_start) == AUTO {
                i = unit.close_of(i, to).min(to - 1) + 1;
                named = true;
            } else {
                loop {
                    let end = unit.declared_end(i, to);
                    if end == i {
                        break;
                    }
                    if named && place == Place::Block && unit.is_macro_value(begin, i, to) {
                        // `T *a M_INIT(NULL);`: значение задаёт макрос.
                        return self.expression(unit, i, to);
                    }
                    begin = i;
                    i = end;
                    named = true;
                    // `int EXPORT name(…)`: имя — последнее из подряд идущих.
                    let code = unit.word(i);
                    if code == PRIMITIVE || code == CALL_MODIFIER || code == MODIFIER {
                        i += 1;
                        if first && code == PRIMITIVE && self.pointer_word(unit, i) {
                            // `EXPORT NOINLINE void* name(…)`.
                            i = self.pointers(unit, i, to);
                        }
                    } else if first && self.pointer_word(unit, i) {
                        // `MACRO Type* name(…)`.
                        i = self.pointers(unit, i, to);
                    } else if code != 0 && code != OPERATOR_NAME && code != OPERATOR_CAST {
                        break;
                    }
                }
            }
            if !named {
                return self.not_declared(unit, head, begin, i, to, first);
            }
            let step = self.suffix(unit, head, begin, i, to, place, first);
            if step.0 {
                return step.1;
            }
            i = step.1;
            first = false;
        }
        to
    }

    /// Указатель, за которым ещё одно имя: `Type* name`.
    fn pointer_word(&self, unit: &Unit, i: usize) -> bool {
        let p = unit.punct(i);
        if p != b'*' && p != b'&' && p != AND_AND {
            return false;
        }
        let mut k = i;
        while unit.punct(k) == p || unit.word(k) == MODIFIER {
            k += 1;
        }
        unit.word(k) == 0 || unit.word(k) == OPERATOR_NAME
    }

    /// `a * f(1)`, `a && f(x) && b` — выражение: в скобках не параметры либо за
    /// ними идёт продолжение.
    fn is_product(
        &self,
        unit: &Unit,
        head: FunctionAt,
        begin: usize,
        open: usize,
        close: usize,
        place: Place,
    ) -> bool {
        if place != Place::Block
            || begin == 0
            || head.type_start != head.start
            || head.type_end != begin - 1
        {
            return false;
        }
        let p = unit.punct(begin - 1);
        if (p != b'*' && p != b'&' && p != AND_AND) || unit.word(head.type_start) != 0 {
            return false;
        }
        // `K &a(b()->c());` — объявление; с двумя стрелками — только в самом
        // начале блока, с тремя — выражение.
        let first = head.start == 0 || unit.punct(head.start - 1) == b'{';
        let arrows = if first { 2 } else { 1 };
        if !unit.is_parameters(open, close, 0) && !unit.is_returning(open, close, arrows) {
            let first = unit.word(open + 1);
            let pointer = open + 2 == close && first == super::lexer::LITERAL;
            return !(unit.cpp && (first == super::lexer::NEW || pointer));
        }
        match unit.punct(close + 1) {
            b'&' | AND_AND => unit.punct(close + 2) != b';' && unit.punct(close + 2) != b'{',
            b';' | b',' | b'{' | b'=' | b':' | b'[' | ARROW | 0 => false,
            _ => true,
        }
    }

    /// `*`, `&`, `&&` и спецификаторы перед именем.
    fn pointers(&self, unit: &Unit, from: usize, to: usize) -> usize {
        let mut i = from;
        while i < to {
            let p = unit.punct(i);
            if p == b'*' || p == b'^' || (unit.cpp && (p == b'&' || p == AND_AND)) {
                i += 1;
                continue;
            }
            let next = unit.skip_modifiers(i, to);
            if next == i {
                return i;
            }
            i = next;
        }
        i
    }

    /// После типа нет имени: `struct X {…};`, выражение либо класс с макросом.
    fn not_declared(
        &mut self,
        unit: &mut Unit,
        head: FunctionAt,
        begin: usize,
        i: usize,
        to: usize,
        first: bool,
    ) -> usize {
        if unit.punct(i) == b';' {
            return i + 1;
        }
        if unit.punct(i) == b':' {
            return self.value_end(unit, i + 1, to).1;
        }
        let code = unit.word(head.type_start);
        if code == STRUCT || code == ENUM {
            return i.max(begin).max(head.type_end);
        }
        // После запятой назад не возвращаемся: `{…}` из прошлых описателей уже в
        // очереди, и на вложенных работа удваивалась бы с каждым уровнем.
        let from = if first { head.type_start } else { i };
        self.expression(unit, from, to)
    }

    /// Всё, что идёт за именем в описателе. Возвращает (конец объявления, позиция).
    fn suffix(
        &mut self,
        unit: &mut Unit,
        head: FunctionAt,
        begin: usize,
        from: usize,
        to: usize,
        place: Place,
        first: bool,
    ) -> (bool, usize) {
        let mut i = from;
        let mut parameters = NONE;
        while i < to {
            let code = unit.word(i);
            match unit.punct(i) {
                b'(' => {
                    let close = unit.close_of(i, to);
                    if close == NONE {
                        return (true, i + 1);
                    }
                    if parameters == NONE
                        && first
                        && unit.kind_of(i + 1) == Kind::Str
                        && (!unit.cpp
                            || (unit.marked(head.type_start, UPPER) && unit.marked(i - 1, UPPER)))
                    {
                        // `M CHECK("a") …`: строка параметром не бывает. А `T x("a");` в C++ —
                        // переменная.
                        return (true, self.expression(unit, i, to));
                    }
                    if parameters == NONE
                        && first
                        && self.is_product(unit, head, begin, i, close, place)
                    {
                        return (true, self.expression(unit, head.type_start, to));
                    }
                    if parameters == NONE && first {
                        if let Some(end) = self.definition(unit, head, begin, i, close, to, place) {
                            return (true, end);
                        }
                    }
                    if i > 0 {
                        unit.mark(i - 1, NOT_CALL);
                    }
                    let listed = match place {
                        // `T v(a, b);` вне класса — переменная, если нет явных параметров.
                        Place::Top | Place::Block => {
                            !unit.cpp
                                || self.aliased
                                || unit.has_callback(i, close)
                                || unit.has_declaration(i, close)
                                || unit.has_array(i, close)
                        }
                        _ => {
                            !unit.cpp
                                || unit.is_parameters(i, close, 0)
                                || unit.is_returning(i, close, 16)
                                || unit.has_declaration(i, close)
                                || unit.has_array(i, close)
                        }
                    };
                    if listed {
                        unit.mark_parameters(i, close);
                    } else {
                        self.inner(unit, i + 1, close);
                    }
                    parameters = i;
                    i = close + 1;
                }
                b'[' => {
                    let close = unit.close_of(i, to);
                    if close == NONE {
                        return (true, i + 1);
                    }
                    i = close + 1;
                }
                b':' if first
                    && parameters == NONE
                    && unit.word(head.type_start) == STRUCT
                    && unit.cpp =>
                {
                    // `class EXPORT Foo : public Bar {…}`.
                    i = unit.bases_end(i + 1, to);
                    if unit.punct(i) != b'{' {
                        return (true, i);
                    }
                }
                b'=' | b':' => {
                    let (comma, end) = self.value_end(unit, i + 1, to);
                    return (!comma, end);
                }
                b'{' => return self.braces(unit, head, begin, i, to, place),
                b',' => return (false, i + 1),
                b';' => return (true, i + 1),
                ARROW => {
                    let end = unit.type_end(i + 1, to);
                    i = if end == NONE {
                        i + 1
                    } else {
                        self.pointers(unit, end, to)
                    };
                }
                b'&' | AND_AND if parameters != NONE => i += 1,
                _ => {
                    let known = code == ATTRIBUTE
                        || code == ASM
                        || code == VIRTUAL
                        || code == NOEXCEPT
                        || code == MODIFIER;
                    if known {
                        i = unit.after_group(i, to);
                    } else if parameters == NONE && first && unit.kind_of(i) == Kind::Punct {
                        // `a * b + c` — всё-таки выражение.
                        return (true, self.expression(unit, i, to));
                    } else {
                        return (true, i);
                    }
                }
            }
        }
        (true, to)
    }

    /// Определение функции: тело после списка параметров.
    fn definition(
        &mut self,
        unit: &mut Unit,
        head: FunctionAt,
        begin: usize,
        open: usize,
        close: usize,
        to: usize,
        place: Place,
    ) -> Option<usize> {
        let mut f = head;
        f.declarator = begin;
        f.declarator_end = close + 1;
        f.parameters = open;
        let mut body = NONE;
        let mut end = NONE;
        let mut colon = NONE;
        let mut guarded = false;
        match unit.function_tail(close + 1, to) {
            Tail::Body(at, tail_end, initializers) => {
                body = at;
                f.declarator_end = tail_end;
                colon = initializers;
            }
            Tail::Zero(at, tail_end) => {
                // С типом это объявление, без типа — определение.
                // `f(a)->b = 0;` в блоке и `f()[1] = 0;` — присваивание.
                let indexed = unit.punct(close + 1) == b'[' && unit.punct(close + 2) != b'[';
                let assigned =
                    indexed || unit.punct(close + 1) == ARROW && !unit.has_declaration(open, close);
                // `virtual operator T() = 0;` — тоже объявление.
                if head.type_start == NONE && !assigned && !unit.is_conversion(f) {
                    end = at;
                }
                f.declarator_end = tail_end;
            }
            Tail::Clause(at, tail_end) => {
                // Вне класса и после `friend` определение — только без типа.
                if (head.type_start == NONE && !unit.is_conversion(f))
                    || (place == Place::Class && !self.friendly)
                {
                    end = at;
                }
                f.declarator_end = tail_end;
            }
            Tail::None(_) => {
                if !unit.cpp {
                    body = unit.old_style_body(open, close, to);
                }
            }
        }
        if body != NONE {
            let body_close = unit.close_of(body, to);
            if body_close == NONE {
                return None;
            }
            end = body_close + 1;
            if unit.cpp && unit.is_pointer_value(open, body, body_close) {
                // `void (*f)(int){nullptr};`
                unit.mark(open - 1, NOT_CALL);
                unit.mark_parameters(open, close);
                self.push(body + 1, body_close, Place::Values);
                return Some(end);
            }
            // `EXPORT_API(int) f(int x) {…}`, `char *FORMAT(3) f(int x) {…}`: первые скобки
            // — у макроса, а не у функции.
            let last = unit.trailing_macro(close + 1, f.declarator_end);
            let plain = begin + 1 == open && unit.word(begin) == 0;
            let macros = f.type_start == NONE && place == Place::Top
                || unit.kind_of(open + 1) == Kind::Number;
            if unit.cpp && plain && macros && colon == NONE && last != NONE {
                f.name = last;
                f.parameters = last + 1;
                let linkage = head.start > 0 && unit.kind_of(head.start - 1) == Kind::Str;
                if f.type_start == NONE && (head.start < begin || linkage) {
                    // `static API(int) f(int x) {…}`: тип — сам макрос.
                    f.type_start = begin;
                    f.type_end = begin + 1;
                }
            }
            self.push_body(unit, body + 1, body_close);
            guarded = unit.cpp && unit.is_guarded(close + 1, body);
            if guarded {
                // `f() try {…} catch (…) {…}`.
                end = unit.handlers_end(body_close, to);
                self.push_body(unit, body_close + 1, end);
            }
        }
        if end == NONE {
            return None;
        }
        // Вызовы бывают в значениях параметров и в инициализаторах полей.
        unit.mark_parameters(open, close);
        if colon != NONE && !guarded {
            self.initializers(unit, colon, body);
            f.initializers = colon;
        }
        f.end = end;
        // `A() try : b(1) {…}`: вызовы в таком теле оригинал не видит.
        f.body = if guarded && colon != NONE { NONE } else { body };
        unit.functions.push(f);
        Some(end)
    }

    /// `: a(f(1)), B<T>{g()} {`: имена полей и предков — не вызовы, а в скобках бывает
    /// что угодно.
    fn initializers(&mut self, unit: &mut Unit, colon: usize, body: usize) {
        let mut i = colon + 1;
        while i < body {
            let close = unit.close_of(i, body);
            if close != NONE && matches!(unit.punct(i), b'(' | b'{') {
                unit.mark(i - 1, NOT_CALL);
                if unit.punct(i) == b'{' {
                    self.push(i + 1, close, Place::Values);
                } else {
                    self.inner(unit, i + 1, close);
                }
                i = close;
            }
            i += 1;
        }
    }

    /// `{` сразу после имени: `Foo x{…}` либо `class EXPORT Foo {…}`, где
    /// оригинал видит функцию `Foo` с типом `class EXPORT`.
    fn braces(
        &mut self,
        unit: &mut Unit,
        head: FunctionAt,
        begin: usize,
        open: usize,
        to: usize,
        place: Place,
    ) -> (bool, usize) {
        let _ = place;
        let close = unit.close_of(open, to);
        if close == NONE {
            return (true, open + 1);
        }
        let code = unit.word(head.type_start);
        if close == open + 1 && (code == STRUCT || code == ENUM) {
            // Пустые скобки оригинал читает как список значений.
            return (true, close + 1);
        }
        let recorded = unit.punct(head.type_end - 1) == b'}';
        // `int a{1};`; без `;` после скобок либо с операторами внутри оригинал
        // видит функцию: `namspace x { int f() {…} }`.
        let valued = unit.cpp
            && matches!(unit.punct(close + 1), b';' | b',' | b')')
            && !unit.has_statement(open, close)
            && !unit.has_definition(open, close);
        // `char* a[]{` с `#include` внутри оригинал читает как тело функции.
        let included = unit.cpp && unit.has_include(open, close);
        if (!recorded && !valued) || included {
            self.push_body(unit, open + 1, close);
            unit.functions.push(FunctionAt {
                start: head.start,
                end: close + 1,
                body: open,
                name: NONE,
                declarator: begin,
                declarator_end: open,
                type_start: head.type_start,
                type_end: head.type_end,
                parameters: NONE,
                initializers: NONE,
            });
            return (true, close + 1);
        }
        self.push(open + 1, close, Place::Values);
        match unit.punct(close + 1) {
            b',' => (false, close + 2),
            b';' => (true, close + 2),
            _ => (true, close + 1),
        }
    }

    /// Значение после `=`: (остановились на запятой, позиция дальше).
    fn value_end(&mut self, unit: &Unit, from: usize, to: usize) -> (bool, usize) {
        let mut i = from;
        while i < to {
            let p = unit.punct(i);
            if p == b',' {
                return (true, i + 1);
            }
            if p == b';' {
                return (false, i + 1);
            }
            if p == b'}' {
                return (false, i);
            }
            if p == b'(' || p == b'[' {
                let close = unit.close_of(i, to);
                if close != NONE {
                    self.inner(unit, i + 1, close);
                    i = close;
                }
            } else if p == b'{' {
                i = self.brace(unit, i, to);
            } else if p == b'<' {
                let close = unit.angle(i);
                if close != NONE && close > i && close < to {
                    i = close;
                }
            }
            i += 1;
        }
        (false, to)
    }

    /// Выражение до `;` либо до места, где явно начинается новый оператор.
    fn expression(&mut self, unit: &Unit, from: usize, to: usize) -> usize {
        let mut i = from;
        while i < to {
            let p = unit.punct(i);
            if p == b';' {
                return i + 1;
            }
            if p == b'}' {
                return i + 1;
            }
            if p == b'(' || p == b'[' {
                let close = unit.close_of(i, to);
                if close != NONE {
                    self.inner(unit, i + 1, close);
                    let call = p == b'(' && i > from && unit.ends_primary(i - 1);
                    i = close;
                    if call {
                        let next = unit.word(i + 1);
                        if next != 255 && starts_statement(next) || unit.punct(i + 1) == b'{' {
                            return i + 1;
                        }
                    }
                }
            } else if p == b'{' {
                i = self.brace(unit, i, to);
                if starts_statement(unit.word(i + 1)) {
                    return i + 1;
                }
            }
            i += 1;
        }
        to
    }

    /// Фигурные скобки внутри выражений между `from` и `to`.
    fn inner(&mut self, unit: &Unit, from: usize, to: usize) {
        let mut i = from;
        while i < to {
            if unit.punct(i) == b'{' {
                i = self.brace(unit, i, to);
            }
            i += 1;
        }
    }

    /// Группа `{…}` внутри выражения: тело лямбды либо список значений.
    /// Возвращает позицию закрывающей скобки.
    fn brace(&mut self, unit: &Unit, open: usize, to: usize) -> usize {
        let close = unit.close_of(open, to);
        if close == NONE {
            return open;
        }
        let block = unit.is_block_brace(open) || unit.is_statement_argument(open, close);
        let place = if block { Place::Block } else { Place::Values };
        self.push(open + 1, close, place);
        close
    }
}

impl Unit {
    /// Макрос без `;` перед объявлением: `TEST_END` или `CTL_PROTO(version)` на
    /// отдельной строке, `EXPORT struct X {…}`. Позиция после него либо NONE.
    fn lonely_macro(&self, i: usize, to: usize) -> usize {
        if self.word(i) != 0 {
            return NONE;
        }
        let next = self.after_group(i, to);
        if next >= to {
            return NONE;
        }
        let code = self.word(next);
        let record = matches!(code, STRUCT | ENUM) && self.record(next, to).body != NONE;
        let space = code == NAMESPACE || (code == MODIFIER && self.word(next + 1) == NAMESPACE);
        if record || space || matches!(code, TEMPLATE | USING | TYPEDEF | FRIEND) {
            return next;
        }
        if !self.marked(i, LINE_START) || !self.marked(next, LINE_START) {
            return NONE;
        }
        if next == i + 1 {
            return self.lonely_name(i, to);
        }
        // `f(a, b)` и дальше `int a;` — объявления параметров по-старому.
        if !self.cpp && self.old_style_body(i + 1, next - 1, to) != NONE {
            return NONE;
        }
        let close = self.close_of(next + 1, to);
        let starts = match code {
            // `CTL_PROTO(a)` и ещё одна такая же строка, но не `API(int)` перед `f(int x) {`.
            // (в C++ это макрос и перед конструктором: `NON_NULL(3)` и строка `A(int x) : a(x) {`).
            0 if self.punct(next + 1) == b'(' => {
                let alone = self.marked(close.saturating_add(1), LINE_START)
                    && self.punct(close.saturating_add(1)) != b'{';
                close != NONE && (self.cpp || alone)
            }
            0 | STRUCT | ENUM | PRIMITIVE | SIZED | AUTO | EXTERN | MODIFIER | FRIEND
            | EXPLICIT | ACCESS => true,
            _ => false,
        };
        if starts { next } else { NONE }
    }

    /// Одно имя на своей строке перед строкой `next`: макрос `TEST_END`, а не тип
    /// результата, который пишут над именем функции.
    fn lonely_name(&self, i: usize, to: usize) -> usize {
        let next = i + 1;
        if matches!(self.word(next), ACCESS | EXPLICIT) {
            return next;
        }
        // `TEST_END`, а дальше `int main(void) {`: тип результата назван во второй строке.
        let typed = matches!(
            self.word(next),
            STRUCT | ENUM | PRIMITIVE | SIZED | AUTO | EXTERN | MODIFIER
        );
        if typed && self.marked(i, UPPER) {
            return next;
        }
        let open = next + 1;
        let close = self.close_of(open, to);
        // Два макроса подряд: оба на своих строках либо второй перед типом, `PURE`
        // и `INLINE char *f() {`. `BOOL`, `WINAPI`, `f() {` — функция с типом `BOOL`.
        let upper = self.marked(i, UPPER) && self.marked(next, UPPER);
        let named = self.word(open) == 0
            && self.marked(open, LINE_START)
            && (self.punct(open + 1) != b'(' || self.marked(open, UPPER));
        let typed = matches!(
            self.word(open),
            STRUCT | ENUM | PRIMITIVE | SIZED | AUTO | EXTERN | MODIFIER | NAMESPACE | TEMPLATE
        );
        if upper && (named || typed) {
            return next;
        }
        if self.word(next) != 0 || self.punct(open) != b'(' || close == NONE {
            return NONE;
        }
        let found = if self.punct(close + 1) == b'{' {
            // `TEST_BEGIN(name) {`: у функции на C параметр без типа не бывает.
            let single = !self.cpp && self.word(open + 1) == 0 && open + 2 == close;
            single || upper
        } else {
            let word = self.word(close + 1);
            let started = matches!(
                word,
                STRUCT | ENUM | PRIMITIVE | SIZED | EXTERN | TYPEDEF | NAMESPACE | TEMPLATE | USING
            ) || (word == 0 && !self.cpp)
                || (word == MODIFIER && !self.marked(close + 1, QUALIFIER));
            self.marked(close + 1, LINE_START)
                && started
                && (self.cpp || self.old_style_body(open, close, to) == NONE)
        };
        if found { next } else { NONE }
    }

    /// То же в теле функции: `FOR_EACH_EVENT` и на следующей строке `f(a < b);`.
    fn lonely_word(&self, i: usize, to: usize) -> usize {
        let next = i + 1;
        let upper = self.marked(i, UPPER) && self.marked(next, UPPER);
        if upper && self.marked(i, LINE_START) && self.marked(next, LINE_START) {
            // `UNLOCK`, а дальше `LOCK`.
            return next;
        }
        // `TEST_BEGIN` или `TEST_BEGIN(a)`, а на следующей строке `static struct b {…} c;`.
        let after = self.after_group(i, to);
        let record = self.skip_modifiers(after, to);
        if self.word(i) == 0
            && self.marked(i, UPPER)
            && self.marked(i, LINE_START)
            && self.marked(after, LINE_START)
            && matches!(self.word(record), STRUCT | ENUM)
            && self.record(record, to).body != NONE
        {
            return after;
        }
        let close = self.close_of(next + 1, to);
        let lonely = self.word(i) == 0
            && self.word(next) == 0
            && self.punct(next + 1) == b'('
            && close != NONE
            && self.marked(i, LINE_START)
            && self.marked(next, LINE_START)
            && (self.marked(i, UPPER) || !self.cpp && !self.is_parameters(next + 1, close, 0));
        if lonely { next } else { NONE }
    }

    /// `name M_INIT(…);` в теле функции: после имени `name` — макрос со значением.
    fn is_macro_value(&self, name: usize, i: usize, to: usize) -> bool {
        let close = self.close_of(i + 1, to);
        self.marked(i, UPPER)
            && !self.marked(name, UPPER)
            && self.punct(i + 1) == b'('
            && close != NONE
            && matches!(self.punct(close + 1), b';' | b',')
    }

    /// В теле функции: `LOCK(m)` на своей строке и без `;`, а дальше строка с именем.
    /// Либо `FOR_EACH(x) f(x);`: два вызова, а не объявление `f`.
    fn is_lonely_call(&self, i: usize, to: usize) -> bool {
        let close = self.close_of(i + 1, to);
        if self.word(i) != 0
            || self.punct(i + 1) != b'('
            || close == NONE
            || close + 1 >= to
            || self.word(close + 1) != 0
        {
            return false;
        }
        if self.marked(i, LINE_START) && self.marked(close + 1, LINE_START) {
            return true;
        }
        let next = self.close_of(close + 2, to);
        self.punct(close + 2) == b'('
            && next != NONE
            && next > close + 3
            && !self.has_declaration(close + 2, next)
            && !self.has_callback(close + 2, next)
    }

    /// Есть ли `try` между списком параметров и телом.
    fn is_guarded(&self, from: usize, body: usize) -> bool {
        let mut i = from;
        while i < body && self.word(i) != TRY {
            i += 1;
        }
        i < body
    }

    /// `void (*f)(int){nullptr}`: перед параметрами `open` — указатель на
    /// функцию, а в фигурных скобках — его значение.
    fn is_pointer_value(&self, open: usize, body: usize, close: usize) -> bool {
        let start = if open > 0 { self.pair(open - 1) } else { NONE };
        self.punct(open.wrapping_sub(1)) == b')'
            && start != NONE
            && start < open
            && self.is_pointer_start(start + 1)
            && self.punct(open - 2) != b')'
            && !self.has_statement(body, close)
    }

    /// `M(T) { a(b), c };`: в круглых скобках одно имя, в фигурных — значения.
    fn is_literal(&self, open: usize, close: usize, to: usize) -> bool {
        let last = self.close_of(close + 1, to);
        if open + 2 != close
            || self.word(open + 1) != 0
            || self.punct(close + 1) != b'{'
            || last == NONE
            || last == close + 2
            || self.punct(last + 1) != b';'
            || self.has_statement(close + 1, last)
            || self.has_definition(close + 1, last)
        {
            return false;
        }
        let mut i = close + 2;
        while i < last {
            // `a(b) c(d)` — два оператора подряд.
            let group = self.close_of(i, last);
            let end = if group == NONE { i } else { group };
            let ended = self.word(end) == 0
                || matches!(self.kind_of(end), Kind::Number | Kind::Str)
                || matches!(self.punct(end), b')' | b']' | b'}');
            if ended && end + 1 < last && self.word(end + 1) == 0 {
                return false;
            }
            i = end + 1;
        }
        true
    }

    /// Стоит ли с токена `from` то, что приводят к типу `f(a)`: имя или литерал.
    fn is_cast_operand(&self, from: usize) -> bool {
        match self.kind_of(from) {
            Kind::Number | Kind::Str => true,
            Kind::Word => matches!(
                self.word(from),
                0 | super::lexer::LITERAL | super::lexer::SIZEOF
            ),
            _ => matches!(self.punct(from), b'!' | b'~'),
        }
    }

    /// Есть ли среди аргументов строка или число: `M("a", int b);` — вызов.
    fn has_value(&self, open: usize, close: usize) -> bool {
        let mut i = open + 1;
        while i < close {
            if matches!(self.kind_of(i), Kind::Str | Kind::Number) {
                return true;
            }
            i = self.next_comma(i, close) + 1;
        }
        false
    }

    /// Начинается ли с `i` тело `if (…)`, `for (…)`, `else`, `do` без скобок.
    fn is_branch(&self, i: usize) -> bool {
        if i == 0 || self.word(i - 1) == LEAD {
            return i > 0;
        }
        let open = self.pair(i - 1);
        if self.punct(i - 1) != b')' || open == NONE || open == 0 || open >= i {
            return false;
        }
        // `if constexpr (…)`.
        let constant = open > 1 && self.word(open - 1) == MODIFIER;
        self.is_condition(open - 1) || (constant && self.is_condition(open - 2))
    }

    /// Кончается ли на `i` описатель переменной: дальше `;`, `,` или значение,
    /// но не `= default` и не `= 0`.
    fn is_plain_end(&self, i: usize) -> bool {
        match self.punct(i) {
            b';' | b',' => true,
            b'=' => !matches!(self.word(i + 1), DEFAULT | DELETE),
            _ => false,
        }
    }

    /// Есть ли между скобками `#include`.
    fn has_include(&self, open: usize, close: usize) -> bool {
        let mut next = self
            .directives
            .partition_point(|line: &super::lexer::DirectiveLine| line.before <= open);
        while next < self.directives.len() && self.directives[next].before <= close {
            if self.directives[next].kind == Directive::Include {
                return true;
            }
            next += 1;
        }
        false
    }

    /// Есть ли между скобками тело функции: `A() : b(1) {}`, `int f() {…}`.
    pub fn has_definition(&self, open: usize, close: usize) -> bool {
        let mut i = open + 1;
        while i < close {
            let end = self.close_of(i, close);
            match self.punct(i) {
                b'[' => return false,
                b'{' if self.punct(i - 1) == b')' => return i > open + 1,
                _ => {}
            }
            i = if end == NONE { i + 1 } else { end + 1 };
        }
        false
    }

    /// Есть ли прямо внутри `{…}` точка с запятой.
    pub fn has_statement(&self, open: usize, close: usize) -> bool {
        let mut i = open + 1;
        while i < close {
            if self.punct(i) == b';' {
                return true;
            }
            let end = self.close_of(i, close);
            i = if end == NONE { i + 1 } else { end + 1 };
        }
        false
    }

    /// `T (*a)[3]`: скобка `open` — перед `*`.
    fn is_array_pointer(&self, open: usize) -> bool {
        let close = self.pair(open);
        close != NONE
            && close > open
            && self.punct(close + 1) == b'['
            && matches!(self.punct(open + 1), b'*' | b'&' | AND_AND)
    }

    /// `T (*a)(…)` — объявление: `open` — скобка перед `*`. Без спецификаторов
    /// и вне класса (`special`) это видно только по параметрам.
    fn is_function_pointer(&self, open: usize, special: bool) -> bool {
        let close = self.pair(open);
        if close == NONE || close < open || self.punct(close + 1) != b'(' {
            return false;
        }
        if !self.is_pointer_start(open + 1) {
            return false;
        }
        let last = self.pair(close + 1);
        special
            || self.word(open + 2) == MODIFIER
            || (last != NONE && last > close && self.has_declaration(close + 1, last))
    }

    /// `T (&f(int))[3]`: то же, но внутри — функция с параметрами.
    fn is_array_function(&self, open: usize) -> bool {
        if !self.is_array_pointer(open) {
            return false;
        }
        let last = self.pair(open) - 1;
        let inner = self.pair(last);
        self.punct(last) == b')'
            && inner != NONE
            && inner > open + 1
            && inner < last
            && (self.is_parameters(inner, last, 0) || self.has_array(inner, last))
    }

    /// Скобки после имени в аргументах шаблона либо в `using X = …`: параметры
    /// функции и указатели, а не вызов. `R(A, B)`, `int(*)[4]`.
    pub fn is_type_group(&self, open: usize) -> bool {
        let close = self.pair(open);
        close != NONE
            && close > open
            && (matches!(self.punct(open + 1), b'*' | b'&' | AND_AND)
                || self.is_parameters(open, close, 1))
    }

    /// `(max)`: в скобках `open` одно имя.
    fn is_wrapped_name(&self, open: usize) -> bool {
        self.word(open + 1) == 0 && self.pair(open) == open + 2
    }

    /// `T (max)(…) {…}`: за скобкой `open` — список параметров и тело.
    fn is_defined_after(&self, open: usize, to: usize) -> bool {
        let list = self.close_of(open, to).saturating_add(1);
        let close = self.close_of(list, to);
        close != NONE
            && self.is_parameters(list, close, 0)
            && !matches!(self.function_tail(close + 1, to), Tail::None(_))
    }

    pub fn kind_of(&self, i: usize) -> Kind {
        if i < self.tokens.len() {
            self.tokens[i].kind
        } else {
            Kind::Other
        }
    }

    /// Кончается ли на токене `i` имя или выражение, которое можно вызвать.
    pub fn ends_primary(&self, i: usize) -> bool {
        let code = self.word(i);
        if code != 255 {
            return code == 0
                || code == PRIMITIVE
                || code == OPERATOR_NAME
                || code == super::lexer::LITERAL;
        }
        let p = self.punct(i);
        if p == b')' {
            let open = self.pair(i);
            return !(open != NONE
                && open > 0
                && open < i
                && (self.word(open - 1) == CONDITION || self.word(open - 1) == LOOP));
        }
        p == b']' || (p == b'>' && self.angle(i) != NONE)
    }

    /// `EXPECT_EXIT({ a(); b(); }, …)`: блок операторов среди аргументов.
    fn is_statement_argument(&self, open: usize, close: usize) -> bool {
        if open == 0 || (self.punct(open - 1) != b'(' && self.punct(open - 1) != b',') {
            return false;
        }
        let limit = close.min(open + 200);
        let mut i = open + 1;
        while i < limit {
            if self.punct(i) == b';' {
                return true;
            }
            let end = self.close_of(i, close);
            i = if end == NONE { i + 1 } else { end + 1 };
        }
        false
    }

    /// `[](auto a) requires C<T> {`: позиция `requires` вместо `{`.
    fn before_constraint(&self, open: usize) -> usize {
        let from = open.saturating_sub(24);
        let mut i = open;
        while i > from {
            i -= 1;
            if self.word(i) == REQUIRES {
                return if self.constraint_end(i + 1, open + 1) == open {
                    i
                } else {
                    open
                };
            }
            if matches!(self.punct(i), b';' | b'{' | b'}') {
                return open;
            }
        }
        open
    }

    /// Блок операторов ли это: `({`, тело лямбды, тело после макроса.
    fn is_block_brace(&self, open: usize) -> bool {
        if open == 0 {
            return true;
        }
        let mut i = open - 1;
        let mut steps = 0;
        // Тип результата лямбды: `-> std::vector<int> {`.
        while i > 0 && steps < 32 {
            let p = self.punct(i);
            if p == b'>' && self.angle(i) != NONE {
                i = self.angle(i);
            } else if p == b')' && self.pair(i) < i {
                // `-> decltype(a) {`, `-> int (*)(int) {`.
                i = self.pair(i);
            } else if p == ARROW {
                let before = i - 1;
                if matches!(self.punct(before), b')' | b']')
                    || matches!(self.word(before), MODIFIER | NOEXCEPT)
                {
                    return true;
                }
                break;
            } else if !matches!(p, SCOPE | b'*' | b'&' | AND_AND)
                && !matches!(
                    self.word(i),
                    0 | PRIMITIVE
                        | SIZED
                        | MODIFIER
                        | STRUCT
                        | ENUM
                        | TYPENAME
                        | TEMPLATE
                        | AUTO
                        | DECLTYPE
                )
            {
                break;
            }
            i = i.saturating_sub(1);
            steps += 1;
        }
        i = self.before_constraint(open).saturating_sub(1);
        while i > 0 && (self.word(i) == MODIFIER || self.word(i) == NOEXCEPT) {
            i -= 1;
        }
        if self.punct(i) == b'>' {
            // `[]<class T> {…}`.
            let start = self.angle(i);
            return start != NONE && start > 0 && start < i && self.punct(start - 1) == b']';
        }
        match self.punct(i) {
            b'(' => self.punct(open - 1) == b'(' && !(i > 0 && self.ends_primary(i - 1)),
            b')' => {
                let start = self.pair(i);
                if start == NONE || start == 0 || start > i {
                    return false;
                }
                let angle = self.angle(start - 1);
                self.punct(start - 1) == b']'
                    || (self.punct(start - 1) == b'>'
                        && angle != NONE
                        && angle > 0
                        && self.punct(angle - 1) == b']')
                    || (self.word(start - 1) == 0 && !(start > 1 && self.word(start - 2) == NEW))
            }
            b']' => {
                let start = self.pair(i);
                start != NONE && start < i && (start == 0 || !self.ends_primary(start - 1))
            }
            _ => false,
        }
    }
}
