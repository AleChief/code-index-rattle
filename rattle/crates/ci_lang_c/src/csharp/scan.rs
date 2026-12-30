//! Объявления C#: классы, методы, поля, локальные функции, `using`.

use super::lexer::{
    ASYNC, AWAIT, CASE, CLASS, CONST, CONTROL, CONVERSION, DELEGATE, ENUM, EVENT, EXTERN, FIXED,
    INFIX, LEAD, LITERAL, MODIFIER, NAMESPACE, NEW, OPERATOR_WORD, PARTIAL, PRIMITIVE, QUERY,
    RECORD, REF, SOFT_MODIFIER, SPECIAL, STATEMENT, STATIC, USING, WHERE,
};
use super::{Field, Import, Item, Role, Unit};
use crate::text::NONE;
use crate::tokens::{FAT_ARROW, Kind, SCOPE};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// Файл или пространство имён.
    Top,
    /// Тело класса.
    Members,
    /// Операторы и всё, что в фигурных скобках внутри выражений.
    Block,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Range {
    from: usize,
    to: usize,
    place: Place,
}

struct Scanner {
    work: Vec<Range>,
    /// Участок без `;`, `=` и фигурных скобок, который `using` уже просмотрел:
    /// без него каждый из повторов `using using …` читал бы файл до конца.
    plain: (usize, usize),
}

pub fn scan(unit: &mut Unit) {
    let mut scanner = Scanner {
        work: vec![Range {
            from: 0,
            to: unit.tokens.len(),
            place: Place::Top,
        }],
        plain: (0, 0),
    };
    while let Some(range) = scanner.work.pop() {
        let mut i = range.from;
        while i < range.to {
            let next = scanner.item(unit, i, range.to, range.place);
            i = if next > i { next } else { i + 1 };
        }
    }
    sort_items(unit);
}

/// Упорядочить объявления по началу и поправить ссылки полей.
fn sort_items(unit: &mut Unit) {
    let mut order: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < unit.items.len() {
        order.push((unit.items[i].start, i));
        i += 1;
    }
    order.sort();
    let mut place = vec![0; order.len()];
    let mut items = Vec::with_capacity(order.len());
    for key in order {
        place[key.1] = items.len();
        items.push(unit.items[key.1]);
    }
    unit.items = items;
    for field in unit.fields.iter_mut() {
        field.item = place[field.item];
    }
    unit.fields.sort_by(|a, b| a.name.cmp(&b.name));
    unit.imports.sort_by(|a, b| a.start.cmp(&b.start));
}

fn is_modifier(code: u8) -> bool {
    code == MODIFIER
        || code == STATIC
        || code == EXTERN
        || code == ASYNC
        || code == PARTIAL
        || code == SOFT_MODIFIER
        || code == NEW
        || code == CONST
        || code == FIXED
}

/// За `[…]` стоит описание: `[A(1)] void f() {}`, а не `{ [f(1), g(2)], [h(3)] }`.
fn is_attributed(unit: &Unit, from: usize, to: usize) -> bool {
    let mut i = from;
    while i < to && unit.punct(i) == b'[' {
        let close = unit.close_of(i, to);
        if close == NONE {
            return false;
        }
        i = close + 1;
    }
    i < to && (unit.word(i) != 255 || unit.punct(i) == b'(')
}

impl Scanner {
    fn push(&mut self, from: usize, to: usize, place: Place) {
        if from < to {
            self.work.push(Range { from, to, place });
        }
    }

    fn item(&mut self, unit: &mut Unit, i: usize, to: usize, place: Place) -> usize {
        match unit.punct(i) {
            b';' | b'}' | b',' | b')' | b']' => return i + 1,
            b'{' => {
                let close = unit.close_of(i, to);
                if close == NONE {
                    return i + 1;
                }
                self.push(i + 1, close, Place::Block);
                return close + 1;
            }
            b'[' if place == Place::Top && unit.is_name(i + 1) && unit.punct(i + 2) == b':' => {
                // `[assembly: Name(…)]` стоит сам по себе.
                let close = unit.close_of(i, to);
                if close != NONE && unit.word(close + 1) != 0 {
                    let _ = self.attributes(unit, i, close + 1);
                    return close + 1;
                }
            }
            _ => {}
        }
        let code = unit.word(i);
        if place != Place::Members {
            match code {
                CONTROL | FIXED => return self.control(unit, i, to),
                LEAD => return i + 1,
                CASE => return self.case_label(unit, i, to),
                STATEMENT | LITERAL | INFIX => return self.expression(unit, i, to),
                USING => return self.using(unit, i, to, place),
                AWAIT if unit.word(i + 1) == USING || unit.word(i + 1) == CONTROL => return i + 1,
                AWAIT => return self.expression(unit, i, to),
                QUERY if unit.word(i + 1) == STATEMENT => return i + 1,
                // `{ A: 1 } when f() => …`: ветка `switch`, а не функция `f` типа `when`.
                QUERY if i > 0 && unit.punct(i - 1) == b'}' => {
                    return self.expression(unit, i, to);
                }
                SPECIAL if unit.punct(i + 1) == b':' || unit.punct(i + 1) == b'{' => return i + 1,
                EXTERN
                    if unit.word(i + 1) == 0
                        && unit.word(i + 2) == 0
                        && unit.punct(i + 3) == b';' =>
                {
                    return i + 4;
                }
                NAMESPACE => return self.namespace(unit, i, to),
                NEW => return self.expression(unit, i, to),
                0 if unit.punct(i + 1) == b':' => return i + 2,
                _ => {}
            }
            if code == super::lexer::GLOBAL && unit.word(i + 1) == USING {
                return self.using(unit, i, to, place);
            }
        }
        self.declaration(unit, i, to, place)
    }

    fn namespace(&mut self, unit: &Unit, i: usize, to: usize) -> usize {
        let mut k = i + 1;
        while k < to && unit.punct(k) != b'{' && unit.punct(k) != b';' && unit.punct(k) != b'}' {
            k += 1;
        }
        // Тело обходится как продолжение файла: лишняя `}` просто пропускается.
        k + 1
    }

    /// `if (…)`, `foreach (…)`: содержимое скобок — выражение, дальше оператор.
    fn control(&mut self, unit: &Unit, i: usize, to: usize) -> usize {
        if unit.punct(i + 1) != b'(' {
            return i + 1;
        }
        let close = unit.close_of(i + 1, to);
        if close == NONE {
            return i + 2;
        }
        self.inner(unit, i + 2, close);
        close + 1
    }

    fn case_label(&mut self, unit: &Unit, from: usize, to: usize) -> usize {
        let mut i = from + 1;
        while i < to {
            match unit.punct(i) {
                b':' => return i + 1,
                b';' => return i,
                b'(' | b'[' | b'{' => {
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

    /// `using X;`, `using A = B;`, `using (…)`, `using var x = …;`.
    fn using(&mut self, unit: &mut Unit, start: usize, to: usize, place: Place) -> usize {
        let mut i = if unit.word(start) == USING {
            start + 1
        } else {
            start + 2
        };
        if unit.punct(i) == b'(' {
            return self.control(unit, i - 1, to);
        }
        if place == Place::Block {
            return i;
        }
        while unit.word(i) == STATIC || unit.word(i) == MODIFIER {
            i += 1;
        }
        let mut alias = NONE;
        if unit.is_name(i) && unit.punct(i + 1) == b'=' {
            alias = i;
            i += 2;
        }
        let mut end = i;
        if self.plain.0 <= i && i <= self.plain.1 {
            end = self.plain.1.min(to);
        }
        while end < to && !matches!(unit.punct(end), b';' | b'{' | b'}' | b'=') {
            end += 1;
        }
        self.plain = (i, end);
        if end < to && unit.punct(end) != b';' {
            // `using var x = …;` на верхнем уровне программы.
            return i;
        }
        if alias == NONE && unit.is_name(i) && unit.is_name(i + 1) {
            return i;
        }
        unit.imports.push(Import {
            start,
            alias,
            module_start: i,
            module_end: end,
        });
        end + 1
    }

    /// Атрибуты `[Name(args)]`: имена атрибутов — не вызовы.
    fn attributes(&mut self, unit: &mut Unit, from: usize, to: usize) -> usize {
        let mut i = from;
        while unit.punct(i) == b'[' && i < to {
            let close = unit.close_of(i, to);
            if close == NONE {
                return i;
            }
            let mut k = i + 1;
            while k < close {
                if unit.punct(k) == b'(' {
                    unit.not_call[k - 1] = true;
                    let end = unit.close_of(k, close);
                    if end == NONE {
                        break;
                    }
                    k = end;
                }
                k += 1;
            }
            i = close + 1;
        }
        i
    }

    fn modifiers(&self, unit: &Unit, from: usize, to: usize) -> usize {
        let mut i = from;
        while i < to && is_modifier(unit.word(i)) {
            let code = unit.word(i);
            // `partial`, `required`, `async` бывают и именами типов.
            if code >= super::lexer::CONTEXTUAL
                && unit.word(i + 1) == 255
                && unit.punct(i + 1) != b'('
            {
                return i;
            }
            i += 1;
        }
        i
    }

    /// Конец типа с позиции `from` либо NONE.
    fn type_end(&self, unit: &Unit, from: usize, to: usize) -> usize {
        let mut i = from;
        while unit.word(i) == REF || (unit.word(i) == MODIFIER && i > from) {
            i += 1;
        }
        if unit.punct(i) == b'(' {
            let close = unit.close_of(i, to);
            if close == NONE {
                return NONE;
            }
            i = close + 1;
        } else if unit.word(i) == PRIMITIVE {
            i += 1;
        } else if unit.is_name(i) {
            loop {
                i += 1;
                let angle = unit.angle_close(i, to);
                if angle != NONE {
                    i = angle + 1;
                }
                let p = unit.punct(i);
                if (p == b'.' || p == SCOPE) && unit.is_name(i + 1) {
                    i += 1;
                    continue;
                }
                break;
            }
        } else {
            return NONE;
        }
        while i < to {
            let p = unit.punct(i);
            if p == b'?' || p == b'*' {
                i += 1;
            } else if p == b'[' {
                let close = unit.close_of(i, to);
                let mut k = i + 1;
                while k < close && unit.punct(k) == b',' {
                    k += 1;
                }
                if close == NONE || k != close {
                    return i;
                }
                i = close + 1;
            } else {
                return i;
            }
        }
        i
    }

    /// Объявление с позиции `start`; если это не оно — выражение.
    fn declaration(&mut self, unit: &mut Unit, start: usize, to: usize, place: Place) -> usize {
        let after = if place == Place::Block && !is_attributed(unit, start, to) {
            start
        } else {
            self.attributes(unit, start, to)
        };
        let mut at = self.modifiers(unit, after, to);
        if unit.word(at) == REF && (unit.word(at + 1) == CLASS || unit.word(at + 2) == CLASS) {
            at = self.modifiers(unit, at + 1, to);
        }
        if at >= to {
            return to;
        }
        let code = unit.word(at);
        let next = unit.word(at + 1);
        let record = code == RECORD
            && (next == CLASS || unit.is_name(at + 1))
            && (next == CLASS
                || matches!(unit.punct(at + 2), b'(' | b'{' | b':' | b';' | b'<')
                || unit.word(at + 2) == WHERE);
        if (code == CLASS || code == ENUM || record) && place != Place::Block {
            return self.class(unit, start, at, to);
        }
        if code == DELEGATE && place != Place::Block {
            return self.delegate(unit, at, to);
        }
        if code == CONVERSION || code == OPERATOR_WORD {
            return self.operator(unit, at, to);
        }
        if code == EVENT {
            return self.property(unit, at + 1, to);
        }
        if unit.punct(at) == b'~' && unit.is_name(at + 1) && unit.punct(at + 2) == b'(' {
            return self.function(unit, start, at + 1, at + 2, NONE, at, after, to);
        }
        if place == Place::Members && unit.is_name(at) && unit.punct(at + 1) == b'(' {
            return self.function(unit, start, at, at + 1, NONE, at, after, to);
        }
        let type_end = self.type_end(unit, at, to);
        if type_end == NONE {
            return self.expression(unit, start.max(after), to);
        }
        if unit.word(type_end) == OPERATOR_WORD {
            return self.operator(unit, type_end, to);
        }
        // Имя, возможно с явным интерфейсом: `I<int>.Name`, `pb::I.Name`.
        let mut name = type_end;
        while unit.is_name(name) || unit.word(name) == LITERAL {
            let mut dot = name + 1;
            let angle = unit.angle_close(dot, to);
            if angle != NONE {
                dot = angle + 1;
            }
            if unit.punct(dot) != b'.' && unit.punct(dot) != SCOPE {
                break;
            }
            name = dot + 1;
        }
        if unit.word(name) == OPERATOR_WORD {
            return self.operator(unit, name, to);
        }
        if !unit.is_name(name) {
            if place == Place::Members && unit.word(name) == LITERAL {
                return self.property(unit, name + 1, to);
            }
            return self.expression(unit, after, to);
        }
        let mut open = name + 1;
        let angle = unit.angle_close(open, to);
        if angle != NONE {
            open = angle + 1;
        }
        if unit.punct(open) == b'(' {
            let close = unit.close_of(open, to);
            if place == Place::Block && close != NONE {
                // `{ a ? f(1) : b }` — выбор, а не функция `f` типа `a?`.
                let next = unit.punct(close + 1);
                let header = matches!(next, b'{' | b';' | FAT_ARROW);
                if !header && unit.word(close + 1) != WHERE {
                    return self.expression(unit, after, to);
                }
            }
            return self.function(unit, start, name, open, at, type_end, after, to);
        }
        if place == Place::Members {
            let p = unit.punct(name + 1);
            if p == b'=' || p == b';' || p == b',' || p == b'[' {
                return self.field(unit, start, name, to);
            }
            return self.property(unit, name + 1, to);
        }
        self.expression(unit, name + 1, to)
    }

    fn class(&mut self, unit: &mut Unit, start: usize, at: usize, to: usize) -> usize {
        let mut name = at + 1;
        if unit.word(name) == CLASS {
            name += 1;
        }
        if !unit.is_name(name) {
            return name;
        }
        let mut i = name + 1;
        let mut bases = NONE;
        let mut bases_end = NONE;
        let mut head = (NONE, NONE);
        while i < to {
            match unit.punct(i) {
                b'(' | b'[' => {
                    let close = unit.close_of(i, to);
                    if close == NONE {
                        return i + 1;
                    }
                    if bases != NONE && head.0 == NONE {
                        head = (i + 1, close);
                    }
                    i = close;
                }
                b'<' => {
                    let close = unit.angle_close(i, to);
                    if close != NONE {
                        i = close;
                    }
                }
                b':' if bases == NONE && bases_end == NONE => bases = i,
                b'{' | b';' => break,
                b'}' => return i,
                _ => {}
            }
            if unit.word(i) == WHERE
                && unit.is_name(i + 1)
                && unit.punct(i + 2) == b':'
                && bases_end == NONE
            {
                bases_end = i;
            }
            i += 1;
        }
        if bases_end == NONE {
            bases_end = i;
        }
        let mut item = Item {
            role: Role::Class,
            start,
            end: (i + 1).min(to),
            name,
            head: head.0,
            head_end: head.1,
            body: NONE,
            body_end: NONE,
            type_start: bases,
            type_end: bases_end,
            parameters: NONE,
            is_async: false,
        };
        if unit.punct(i) == b'{' {
            let close = unit.close_of(i, to);
            if close == NONE {
                return i + 1;
            }
            item.end = close + 1;
            if unit.punct(close + 1) == b';' && close + 1 < to {
                item.end = (close + 2).min(to);
            }
            item.body = i + 1;
            item.body_end = close;
            if unit.word(at) != ENUM {
                self.push(i + 1, close, Place::Members);
            } else {
                self.enum_members(unit, i + 1, close);
            }
        }
        unit.items.push(item);
        item.end
    }

    /// В перечислении имена атрибутов — тоже не вызовы.
    fn enum_members(&mut self, unit: &mut Unit, from: usize, to: usize) {
        let mut i = self.attributes(unit, from, to);
        while i < to {
            if unit.punct(i) == b',' {
                i = self.attributes(unit, i + 1, to);
                continue;
            }
            let close = unit.close_of(i, to);
            i = if close == NONE { i + 1 } else { close + 1 };
        }
    }

    /// `delegate T Name(params);` — объявление типа, а не функция.
    fn delegate(&mut self, unit: &mut Unit, at: usize, to: usize) -> usize {
        let mut i = at + 1;
        while i < to && unit.punct(i) != b';' && unit.punct(i) != b'{' && unit.punct(i) != b'}' {
            if unit.punct(i) == b'(' {
                unit.not_call[i - 1] = true;
            }
            i += 1;
        }
        i
    }

    /// Операция: `operator +(…) {…}`; отдельной функцией не считается.
    fn operator(&mut self, unit: &mut Unit, at: usize, to: usize) -> usize {
        let mut i = at + 1;
        while i < to && unit.punct(i) != b'(' && unit.punct(i) != b';' && unit.punct(i) != b'{' {
            i += 1;
        }
        if unit.punct(i) != b'(' {
            return i;
        }
        unit.not_call[i - 1] = true;
        let close = unit.close_of(i, to);
        if close == NONE {
            return i + 1;
        }
        self.after_header(unit, close + 1, to).1
    }

    /// Тело после заголовка: (границы тела, позиция после него).
    fn after_header(&mut self, unit: &Unit, from: usize, to: usize) -> ((usize, usize), usize) {
        let p = unit.punct(from);
        if p == b'{' {
            let close = unit.close_of(from, to);
            if close != NONE {
                self.push(from + 1, close, Place::Block);
                return ((from, close + 1), close + 1);
            }
            return ((NONE, NONE), from + 1);
        }
        if p == FAT_ARROW {
            let end = self.value_end(unit, from + 1, to);
            return ((from, end), end + 1);
        }
        ((NONE, NONE), from + 1)
    }

    /// Метод, конструктор либо локальная функция с именем `name` и
    /// параметрами в скобке `open`.
    fn function(
        &mut self,
        unit: &mut Unit,
        start: usize,
        name: usize,
        open: usize,
        type_start: usize,
        type_end: usize,
        modifiers: usize,
        to: usize,
    ) -> usize {
        let close = unit.close_of(open, to);
        if close == NONE {
            return open + 1;
        }
        let mut i = close + 1;
        let mut head = (NONE, NONE);
        // `: base(…)` и `where T : …`.
        while i < to {
            let p = unit.punct(i);
            if p == b'{' || p == b';' || p == b'}' || p == FAT_ARROW {
                break;
            }
            if i == close + 1 && p != b':' && unit.word(i) != WHERE {
                break;
            }
            if p == b'(' {
                let end = unit.close_of(i, to);
                if end != NONE {
                    if unit.punct(close + 1) == b':' {
                        head = (i + 1, end);
                    }
                    i = end;
                }
            }
            i += 1;
        }
        let p = unit.punct(i);
        if i >= to || (p != b'{' && p != b';' && p != FAT_ARROW) {
            unit.not_call[open - 1] = true;
            return i.max(close + 1);
        }
        let ((body, body_end), end) = self.after_header(unit, i, to);
        let mut is_async = false;
        let mut k = modifiers;
        while k < name && is_modifier(unit.word(k)) {
            is_async = is_async || unit.word(k) == ASYNC;
            k += 1;
        }
        let item = Item {
            role: Role::Function,
            start,
            end: end.min(to),
            name,
            head: head.0,
            head_end: head.1,
            body,
            body_end,
            type_start,
            type_end,
            parameters: open,
            is_async,
        };
        unit.items.push(item);
        item.end
    }

    /// Поле: `int a = 1, b;`.
    fn field(&mut self, unit: &mut Unit, start: usize, first: usize, to: usize) -> usize {
        let index = unit.items.len();
        let mut name = first;
        let mut end;
        loop {
            let mut value_start = NONE;
            let mut i = name + 1;
            if unit.punct(i) == b'[' {
                let close = unit.close_of(i, to);
                if close != NONE {
                    value_start = i;
                    i = close + 1;
                }
            }
            end = i;
            if unit.punct(i) == b'=' {
                value_start = i + 1;
                end = self.next_comma(unit, i + 1, to);
                self.inner(unit, value_start, end);
            }
            unit.fields.push(Field {
                item: index,
                name,
                value_start,
                value_end: end,
            });
            if unit.punct(end) != b',' || !unit.is_name(end + 1) || end >= to {
                break;
            }
            name = end + 1;
        }
        while end < to && unit.punct(end) != b';' && unit.punct(end) != b'}' {
            end += 1;
        }
        unit.items.push(Item {
            role: Role::Field,
            start,
            end: (end + 1).min(to),
            name: first,
            head: NONE,
            head_end: NONE,
            body: start,
            body_end: (end + 1).min(to),
            type_start: NONE,
            type_end: NONE,
            parameters: NONE,
            is_async: false,
        });
        end + 1
    }

    /// Свойство, индексатор, событие: дальше `{…}`, `=> …;`, `= …;`.
    fn property(&mut self, unit: &mut Unit, from: usize, to: usize) -> usize {
        let mut i = from;
        while i < to {
            match unit.punct(i) {
                b';' => return i + 1,
                b'}' => return i,
                b'=' | FAT_ARROW => return self.value_end(unit, i + 1, to) + 1,
                b'[' | b'(' => {
                    let close = unit.close_of(i, to);
                    if close == NONE {
                        return i + 1;
                    }
                    i = close;
                }
                b'{' => {
                    let close = unit.close_of(i, to);
                    if close == NONE {
                        return i + 1;
                    }
                    self.push(i + 1, close, Place::Block);
                    if unit.punct(close + 1) == b'=' {
                        return self.value_end(unit, close + 2, to) + 1;
                    }
                    return close + 1;
                }
                _ => {}
            }
            i += 1;
        }
        i
    }

    /// Конец значения: `;` на нулевой глубине; блоки внутри ставятся в очередь.
    fn value_end(&mut self, unit: &Unit, from: usize, to: usize) -> usize {
        let mut i = from;
        while i < to {
            match unit.punct(i) {
                b';' | b'}' => return i,
                b'(' | b'[' => {
                    let close = unit.close_of(i, to);
                    if close != NONE {
                        self.inner(unit, i + 1, close);
                        i = close;
                    }
                }
                b'{' => i = self.brace(unit, i, to),
                _ => {}
            }
            i += 1;
        }
        i
    }

    fn next_comma(&mut self, unit: &Unit, from: usize, to: usize) -> usize {
        let mut i = from;
        while i < to {
            match unit.punct(i) {
                b';' | b',' | b'}' => return i,
                b'(' | b'[' | b'{' => {
                    let close = unit.close_of(i, to);
                    if close != NONE {
                        i = close;
                    }
                }
                b'<' => {
                    let close = unit.angle_close(i, to);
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

    /// Выражение до `;` либо до блока, после которого оно кончилось.
    fn expression(&mut self, unit: &Unit, from: usize, to: usize) -> usize {
        let mut i = from;
        while i < to {
            match unit.punct(i) {
                b';' | b'}' => return i + 1,
                b'(' | b'[' => {
                    let close = unit.close_of(i, to);
                    if close != NONE {
                        self.inner(unit, i + 1, close);
                        i = close;
                    }
                }
                b'{' => {
                    // Блок кончает оператор только после `)` либо первого слова.
                    let closes = i > 0 && (unit.punct(i - 1) == b')' || i == from + 1);
                    i = self.brace(unit, i, to);
                    let code = unit.word(i + 1);
                    let goes_on = code == INFIX || code == QUERY || code == CONTROL;
                    if closes && code != 255 && !goes_on && unit.kind_of(i + 1) == Kind::Word {
                        return i + 1;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        i
    }

    fn inner(&mut self, unit: &Unit, from: usize, to: usize) {
        let mut i = from;
        while i < to {
            if unit.punct(i) == b'{' {
                i = self.brace(unit, i, to);
            }
            i += 1;
        }
    }

    fn brace(&mut self, unit: &Unit, open: usize, to: usize) -> usize {
        let close = unit.close_of(open, to);
        if close == NONE {
            return open;
        }
        self.push(open + 1, close, Place::Block);
        close
    }
}
