//! Типы, описатели и списки параметров C и C++.

use super::lexer::{
    ACCESS, ASM, ATTRIBUTE, AUTO, CALL_MODIFIER, CONDITION, DECLTYPE, DEFAULT, DELETE, ENUM,
    EXPLICIT, EXTERN, LITERAL, LOOP, MODIFIER, NEW, NOEXCEPT, OPERATOR_CAST, OPERATOR_NAME,
    PRIMITIVE, REQUIRES, SIZED, SIZEOF, STATEMENT, STRUCT, TEMPLATE, TRY, TYPEDEF, TYPENAME,
    VIRTUAL,
};
use super::{FunctionAt, LINE_START, NOT_CALL, QUALIFIER, UPPER, Unit};
use crate::text::NONE;
use crate::tokens::{AND_AND, ARROW, ELLIPSIS, Kind, OPERATOR};

/// Предел длины заголовка в токенах: держит время разбора линейным на мусоре.
const MAX_HEADER: usize = 1000;

/// Чем кончается заголовок функции.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tail {
    /// Тело: открывающая скобка, конец описателя и `:` списка инициализаторов
    /// (NONE, если его нет).
    Body(usize, usize, usize),
    /// `= default;` / `= delete;`: конец определения и конец описателя.
    Clause(usize, usize),
    /// `= 0;`: то же.
    Zero(usize, usize),
    /// Не определение: где остановились.
    None(usize),
}

/// Запись `struct X : B {…}`; границы — номера токенов.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Record {
    pub name: usize,
    pub name_end: usize,
    pub body: usize,
    pub end: usize,
}

/// Похож ли кусок списка на параметр.
enum Declared {
    Yes,
    No,
    /// Решают скобки внутри него.
    Inside(usize, usize),
}

fn yes_if(found: bool) -> Declared {
    if found { Declared::Yes } else { Declared::No }
}

impl Unit {
    /// Пропустить спецификаторы, атрибуты и `[[…]]`.
    pub fn skip_modifiers(&self, from: usize, to: usize) -> usize {
        let mut i = from;
        while i < to {
            let code = self.word(i);
            if code == MODIFIER || code == EXTERN || code == TYPEDEF || code == CALL_MODIFIER {
                i += 1;
            } else if code == ATTRIBUTE || code == EXPLICIT {
                i = self.after_group(i, to);
            } else if self.punct(i) == b'[' && self.punct(i + 1) == b'[' {
                let close = self.close_of(i, to);
                if close == NONE {
                    return i;
                }
                i = close + 1;
            } else {
                return i;
            }
        }
        i
    }

    /// Имя с областями видимости и аргументами шаблонов. Возвращает позицию
    /// после него; останавливается перед `::`, за которым не имя.
    pub fn qualified_end(&self, from: usize, to: usize) -> usize {
        let mut i = from;
        if self.is_scope(i) && self.word(i + 1) == 0 {
            i += 1;
        }
        while i < to && self.word(i) == 0 {
            i += 1;
            let close = self.angle(i);
            if close != NONE && close > i && close < to {
                i = close + 1;
            }
            if !self.is_scope(i) {
                return i;
            }
            let next = if self.word(i + 1) == TEMPLATE {
                i + 2
            } else {
                i + 1
            };
            if self.word(next) != 0 {
                return i;
            }
            i = next;
        }
        i
    }

    /// Запись, начатая ключевым словом в позиции `at`.
    pub fn record(&self, at: usize, to: usize) -> Record {
        let is_enum = self.word(at) == ENUM;
        let mut i = at + 1;
        if is_enum && self.word(i) == STRUCT {
            i += 1;
        }
        i = self.skip_modifiers(i, to);
        let (name, mut end) = self.record_name(i, is_enum, to);
        let name_end = end;
        let mut open = end;
        if self.word(open) == VIRTUAL {
            open += 1;
        }
        if self.punct(open) == b':' {
            open = self.bases_end(open + 1, to);
        }
        if self.punct(open) == b'{' {
            let close = self.close_of(open, to);
            if close != NONE {
                end = close + 1;
                if self.word(end) == ATTRIBUTE {
                    end = self.after_group(end, to);
                }
                return Record {
                    name,
                    name_end,
                    body: open,
                    end,
                };
            }
        }
        if name_end == name {
            end = at + 1;
        } else if is_enum
            && self.punct(name_end) == b':'
            && !matches!(self.word(name_end + 1), STRUCT | ENUM)
        {
            // `enum class X : int;`.
            let type_end = self.type_end(name_end + 1, to);
            if type_end != NONE {
                end = type_end;
            }
        } else if self.word(name_end) == ATTRIBUTE {
            // `struct a __attribute__((aligned(8))) *x;`.
            end = self.after_group(name_end, to);
        }
        Record {
            name,
            name_end,
            body: NONE,
            end,
        }
    }

    /// Имя записи с позиции `from`: в C оно всегда из одного слова.
    fn record_name_end(&self, from: usize, to: usize) -> usize {
        if !self.cpp && self.word(from) == 0 && from < to {
            return from + 1;
        }
        self.qualified_end(from, to)
    }

    /// Имя записи: у `class EXPORT Foo : public Bar {…}`, `struct ALIGNED(8) foo {…}` и
    /// `class EXPORT [[nodiscard]] Foo {…}` это последнее слово перед телом. Возвращает
    /// (начало, конец).
    fn record_name(&self, from: usize, is_enum: bool, to: usize) -> (usize, usize) {
        let first = self.record_name_end(from, to);
        let mut name = from;
        let mut end = first;
        let mut steps = 0;
        while end > name && steps < 8 {
            let next = self.skip_modifiers(self.after_group(end - 1, to), to);
            let last = self.record_name_end(next, to);
            if last == next {
                break;
            }
            name = next;
            end = last;
            steps += 1;
        }
        if name > from && self.is_record_body(end, self.marked(from, UPPER), is_enum, to) {
            (name, end)
        } else {
            (from, first)
        }
    }

    /// Открывает ли то, что стоит за вторым словом заголовка, тело записи, а не
    /// значение переменной `struct A b{1, 2};`. `upper` — первое слово из прописных букв.
    fn is_record_body(&self, end: usize, upper: bool, is_enum: bool, to: usize) -> bool {
        let mut open = end;
        if self.word(open) == VIRTUAL {
            open += 1;
        }
        let based = self.punct(open) == b':';
        if based {
            open = self.bases_end(open + 1, to);
        }
        let close = self.close_of(open, to);
        if self.punct(open) != b'{' || close == NONE {
            return false;
        }
        based
            || is_enum
            || !self.cpp
            || open > end
            || (close == open + 1 && upper)
            || self.has_statement(open, close)
            || self.has_definition(open, close)
            || self.word(open + 1) == ACCESS
    }

    /// Список базовых классов либо тип перечисления: до `{`.
    pub fn bases_end(&self, from: usize, limit: usize) -> usize {
        let to = limit.min(from.saturating_add(MAX_HEADER));
        let mut i = from;
        while i < to {
            let p = self.punct(i);
            if p == b'{' || p == b';' || p == b'}' || p == b')' || p == b'=' || p == b'?' {
                return i;
            }
            if p == b'(' {
                let close = self.close_of(i, to);
                if close == NONE {
                    return i;
                }
                i = close;
            }
            // `: I<bool, is_same<A, B>{}>`.
            let angle = self.angle(i);
            if p == b'<' && angle != NONE && angle > i && angle < to {
                i = angle;
            }
            i += 1;
        }
        i
    }

    /// Тип с позиции `from`: позиция после него либо NONE.
    pub fn type_end(&self, from: usize, to: usize) -> usize {
        let code = self.word(from);
        if from >= to {
            return NONE;
        }
        if code == PRIMITIVE || code == SIZED {
            let mut i = from;
            let mut end = from;
            let mut sized = false;
            while i < to {
                let c = self.word(i);
                if c == SIZED {
                    sized = true;
                } else if c != PRIMITIVE
                    || end != from && self.word(i - 1) != SIZED && self.word(i - 1) != MODIFIER
                {
                    if c != MODIFIER || !sized {
                        break;
                    }
                    i += 1;
                    continue;
                }
                i += 1;
                end = i;
                if c == PRIMITIVE && self.word(i) != SIZED {
                    break;
                }
            }
            // `unsigned constexpr f()`: спецификаторы входят в тип, если он ими
            // и кончается.
            while end < to && self.word(end - 1) != PRIMITIVE && self.marked(end, QUALIFIER) {
                end += 1;
            }
            return end;
        }
        if code == STRUCT || code == ENUM {
            return self.record(from, to).end;
        }
        if code == AUTO {
            return from + 1;
        }
        if code == DECLTYPE {
            // `decltype(a)::iterator`.
            let end = self.after_group(from, to);
            let nested = self.is_scope(end) && self.qualified_end(end, to) > end + 1;
            return if nested {
                self.qualified_end(end, to)
            } else {
                end
            };
        }
        if code == TYPENAME {
            let end = self.qualified_end(from + 1, to);
            return if end > from + 1 { end } else { NONE };
        }
        if code == 0 || self.is_scope(from) {
            let mut end = self.qualified_end(from, to);
            // `EXPORT auto f()`: макрос принят за ограничение `auto`.
            // То же с настоящим ограничением `std::ranges::range auto f()`.
            if self.cpp && end > from && self.word(end) == AUTO {
                return end + 1;
            }
            let deduced = self.word(end) == DECLTYPE && self.word(end + 2) == AUTO;
            if self.cpp && end > from && deduced {
                return self.after_group(end, to);
            }
            // `EXPORT unsigned long f()`: оригинал берёт в тип всё вместе.
            if end == from + 1 && self.word(end) == SIZED {
                while self.word(end) == SIZED {
                    end += 1;
                }
            }
            return if end > from { end } else { NONE };
        }
        NONE
    }

    /// Имя в описателе: `a::b`, `~a`, `operator+`, `operator bool`.
    pub fn declared_end(&self, from: usize, to: usize) -> usize {
        let mut i = from;
        if self.word(i) == 0 || self.is_scope(i) {
            i = self.qualified_end(i, to);
            if !self.is_scope(i) {
                return i;
            }
            i += 1;
        }
        if self.punct(i) == b'~' && self.word(i + 1) == 0 {
            return i + 2;
        }
        let code = self.word(i);
        if code == OPERATOR_NAME {
            let close = self.angle(i + 1);
            return if close != NONE && close > i && close < to {
                close + 1
            } else if self.word(i + 1) == 0 {
                i + 2
            } else {
                i + 1
            };
        }
        if code == OPERATOR_CAST {
            i += 1;
            while i < to
                && !matches!(self.punct(i), b'(' | b';' | b'{' | b'}')
                && self.word(i) != OPERATOR_CAST
            {
                // `operator Action<void(int)>()`: скобки внутри типа.
                let close = self.angle(i);
                i = if close != NONE && close > i && close < to {
                    close + 1
                } else {
                    i + 1
                };
            }
            return i;
        }
        i
    }

    /// Операция преобразования `operator T()`.
    pub fn is_conversion(&self, f: FunctionAt) -> bool {
        if f.type_start != NONE || f.parameters == NONE {
            return false;
        }
        let mut i = f.declarator;
        while i < f.parameters && self.word(i) != OPERATOR_CAST {
            i += 1;
        }
        i < f.parameters
    }

    /// Похоже ли содержимое скобок на список параметров, а не аргументов.
    pub fn is_parameters(&self, open: usize, close: usize, depth: usize) -> bool {
        if open + 1 >= close {
            return true;
        }
        if depth > 8 {
            return false;
        }
        let mut i = open + 1;
        loop {
            i = self.parameter(i, close, depth);
            if i == NONE {
                return false;
            }
            if i >= close {
                return true;
            }
            i += 1;
        }
    }

    /// Список параметров, среди которых бывает и `A(b)->C(d)`: функция без имени
    /// с типом после стрелки. `arrows` — сколько стрелок может идти подряд.
    pub fn is_returning(&self, open: usize, close: usize, arrows: usize) -> bool {
        let mut i = open + 1;
        while i < close {
            let end = self.next_comma(i, close);
            if self.parameter(i, end, 1) != end && !self.is_arrow_chain(i, end, arrows) {
                return false;
            }
            i = end + 1;
        }
        open + 1 < close
    }

    /// `A(b)->C(d)`, а с `arrows` больше единицы и `A(b)->C(d)->E`.
    fn is_arrow_chain(&self, from: usize, end: usize, arrows: usize) -> bool {
        let mut i = from;
        let mut steps = 0;
        loop {
            let mut arrow = i;
            while arrow < end && self.punct(arrow) != ARROW {
                let last = self.close_of(arrow, end);
                arrow = if last == NONE { arrow + 1 } else { last + 1 };
            }
            let named = steps == 0 || self.word(i) == 0;
            if !named || self.parameter(i, arrow, 1) != arrow {
                return false;
            }
            if arrow >= end {
                return steps > 0;
            }
            if self.punct(arrow - 1) != b')' || steps >= arrows {
                return false;
            }
            steps += 1;
            i = arrow + 1;
        }
    }

    /// `M(g(&A::b))`: единственный параметр `&b` типа `g`.
    pub fn has_reference(&self, open: usize, close: usize) -> bool {
        let mut i = self.qualified_end(open + 1, close);
        let last = self.close_of(i, close);
        if i == open + 1 || self.punct(i) != b'(' || last == NONE || last + 1 != close {
            return false;
        }
        i += 1;
        let first = i;
        while matches!(self.punct(i), b'*' | b'&' | AND_AND) {
            i += 1;
        }
        i > first && self.word(i) == 0 && self.qualified_end(i, close) + 1 == close
    }

    /// `F((a))`, `F((a)(b))`, `F(*(a))`: в скобках `open` — описатель функции
    /// без имени, а внутренние скобки — его параметры.
    fn is_abstract(&self, open: usize, close: usize, depth: usize) -> bool {
        if depth > 8 {
            return false;
        }
        let mut i = open + 1;
        while matches!(self.punct(i), b'*' | b'&' | AND_AND) {
            i += 1;
        }
        let first = i;
        while i < close {
            let end = self.close_of(i, close);
            if end == NONE {
                return false;
            }
            let known = match self.punct(i) {
                b'(' => {
                    self.is_parameters(i, end, depth + 1)
                        || (i == first && self.is_abstract(i, end, depth + 1))
                }
                b'[' => i > first,
                _ => false,
            };
            if !known {
                return false;
            }
            i = end + 1;
        }
        i > first
    }

    /// Стоит ли на `i` указатель описателя: `*`, `&`, `Класс::*`.
    pub fn is_pointer_start(&self, i: usize) -> bool {
        if matches!(self.punct(i), b'*' | b'&' | AND_AND | b'^') {
            return true;
        }
        // `BOOL (__stdcall *a)(int)`.
        if self.word(i) == CALL_MODIFIER && self.punct(i + 1) == b'*' {
            return true;
        }
        self.cpp && self.word(i) == 0 && self.is_scope(i + 1) && {
            let mut k = i + 1;
            while self.is_scope(k) && self.word(k + 1) == 0 {
                k += 2;
                let close = self.angle(k);
                if close != NONE && close > k {
                    k = close + 1;
                }
            }
            self.is_scope(k) && self.punct(k + 1) == b'*'
        }
    }

    /// Один параметр: позиция запятой либо `close`; NONE — это не параметр.
    pub fn parameter(&self, from: usize, close: usize, depth: usize) -> usize {
        let mut i = from;
        let mut words = 0;
        // Был ли уже `(…)`: `T(a) * b` — выражение.
        let mut grouped = false;
        // `f(g(nullptr))` оригинал читает как объявление с типом `nullptr`, но
        // первым параметром такого типа не бывает.
        let named = self.cpp && (depth > 0 || self.punct(from.wrapping_sub(1)) != b'(');
        while i < close {
            let code = self.word(i);
            if code != 255 {
                match code {
                    0 | PRIMITIVE | SIZED | AUTO | STRUCT | ENUM => {
                        words += 1;
                        i += 1;
                        let angle = self.angle(i);
                        if angle != NONE && angle > i && angle < close {
                            i = angle + 1;
                        }
                    }
                    MODIFIER | TYPENAME | CALL_MODIFIER | TEMPLATE => i += 1,
                    LITERAL | SIZEOF | NEW | DELETE | DEFAULT | STATEMENT | CONDITION
                    | OPERATOR_CAST
                        if named =>
                    {
                        words += 1;
                        i += 1;
                    }
                    ATTRIBUTE | DECLTYPE | NOEXCEPT => {
                        words += 1;
                        i = self.after_group(i, close);
                    }
                    // `TEST(module, namespace) {`: слово языка вместо имени теста.
                    _ if named && i == from && (i + 1 == close || self.punct(i + 1) == b',') => {
                        words += 1;
                        i += 1;
                    }
                    _ => return NONE,
                }
                continue;
            }
            match self.punct(i) {
                crate::tokens::SCOPE => i += 1,
                b'*' | b'&' | AND_AND => {
                    if words == 0 || grouped {
                        return NONE;
                    }
                    i += 1;
                }
                ELLIPSIS if !grouped => {
                    words += 1;
                    i += 1;
                }
                b'[' => {
                    let end = self.close_of(i, close);
                    if end == NONE || (words == 0 && self.punct(i + 1) != b'[') {
                        return NONE;
                    }
                    i = end + 1;
                }
                b'(' => {
                    let end = self.close_of(i, close);
                    if end == NONE || words == 0 {
                        return NONE;
                    }
                    let first = self.punct(i + 1);
                    let pointer = first == b'*'
                        || first == b'&'
                        || first == b'^'
                        || self.word(i + 1) == CALL_MODIFIER;
                    let function_pointer = pointer && self.punct(end + 1) == b'(';
                    if !function_pointer
                        && !self.is_parameters(i, end, depth + 1)
                        && !self.is_abstract(i, end, depth + 1)
                    {
                        return NONE;
                    }
                    grouped = true;
                    i = end + 1;
                }
                b'=' => {
                    if words == 0 || grouped {
                        return NONE;
                    }
                    return self.next_comma(i + 1, close);
                }
                b',' => return if words > 0 { i } else { NONE },
                _ => return NONE,
            }
        }
        if words > 0 { close } else { NONE }
    }

    /// Макрос со скобками между параметрами и телом: `f() LOCKS(mu) {`. Имя
    /// последнего такого макроса либо NONE.
    pub fn trailing_macro(&self, from: usize, to: usize) -> usize {
        let mut found = NONE;
        let mut i = from;
        while i < to {
            if self.punct(i) == ARROW {
                return found;
            }
            if self.word(i) == REQUIRES {
                i = self.constraint_end(i + 1, to).max(i + 1);
                continue;
            }
            let skipped = matches!(self.word(i), NOEXCEPT | ATTRIBUTE | ASM | DECLTYPE);
            if skipped {
                i = self.after_group(i, to).max(i + 1);
                continue;
            }
            if self.word(i) == 0 {
                // `ElfW(Sym) *Image::symbol(int index) {`: имя — последнее в пути.
                let end = self.qualified_end(i, to).max(i + 1);
                if self.punct(end) == b'(' && self.word(end - 1) == 0 {
                    found = end - 1;
                    i = self.after_group(end - 1, to).max(end);
                } else {
                    i = end;
                }
                continue;
            }
            i += 1;
        }
        found
    }

    /// Имя, которое оригинал находит в списке параметров: первого описателя,
    /// а если параметр без имени — его типа. Нужно для операций (`operator+`).
    pub fn parameter_name(&self, open: usize, close: usize) -> usize {
        let mut i = open + 1;
        while i < close {
            let end = self.next_comma(i, close);
            let from = self.skip_modifiers(i, end);
            let type_end = self.type_end(from, end);
            if type_end != NONE {
                let mut k = type_end;
                while k < end && self.punct(k) != b'=' {
                    // `R (T::*p)(int)`: `T::` именем не считается.
                    if self.word(k) == 0 && !self.is_scope(k + 1) {
                        return k;
                    }
                    k += 1;
                }
                let mut k = from;
                while k < type_end {
                    if self.word(k) == 0 && !self.is_scope(k + 1) {
                        return k;
                    }
                    k += 1;
                }
            }
            i = end + 1;
        }
        NONE
    }

    /// Ближайшая запятая вне скобок либо `to`.
    pub fn next_comma(&self, from: usize, to: usize) -> usize {
        let mut i = from;
        while i < to {
            let p = self.punct(i);
            if p == b',' {
                return i;
            }
            if p == b'(' || p == b'[' || p == b'{' {
                let close = self.close_of(i, to);
                if close != NONE {
                    i = close;
                }
            } else if p == b'<' {
                let close = self.angle(i);
                if close != NONE && close > i && close < to {
                    i = close;
                }
            }
            i += 1;
        }
        to
    }

    /// Пометить имена перед скобками внутри списка параметров: это описатели.
    /// Значения по умолчанию остаются выражениями.
    pub fn mark_parameters(&mut self, open: usize, close: usize) {
        let mut angle = 0;
        let mut i = open + 1;
        while i < close {
            if self.punct(i) == b'=' {
                i = self.next_comma(i + 1, close);
                continue;
            }
            // Значения атрибутов оригинал считает вызовами: `[[a]]` — нет,
            // `__attribute__((format(printf, 1, 2)))` — да.
            if matches!(self.word(i), ATTRIBUTE | DECLTYPE) {
                i = self.after_group(i, close).max(i + 1);
                continue;
            }
            // `T v(a, b[c.d()])`: размер массива — выражение.
            if self.cpp && self.punct(i) == b'[' && self.close_of(i, close) != NONE {
                i = self.close_of(i, close) + 1;
                continue;
            }
            let close = self.angle(i);
            if close != NONE && close > i {
                angle = angle.max(close);
            }
            // В аргументах шаблона бывают и вызовы: `f(A<g(1)> a)`.
            if self.word(i) != 255
                && self.punct(i + 1) == b'('
                && (i > angle || self.is_type_group(i + 1))
            {
                self.mark(i, NOT_CALL);
            }
            // `T v(A<B>(c))`: `A<B>` — тип параметра, а не вызов шаблона.
            if self.punct(i) == b'>' && close != NONE && close < i && i >= angle {
                self.mark(i, NOT_CALL);
            }
            // `F((a)(b))`: `(a)` — параметры, а не имя функции.
            if i > open + 1 && i > angle && self.punct(i) == b')' && self.punct(i + 1) == b'(' {
                self.mark(i - 1, NOT_CALL);
            }
            i += 1;
        }
    }

    /// Есть ли среди параметров массив по ссылке, `T (&a)[3]`: сам по себе он
    /// похож на индекс от вызова.
    pub fn has_array(&self, open: usize, close: usize) -> bool {
        let mut i = open + 1;
        while i < close {
            let end = self.next_comma(i, close);
            let type_end = self.type_end(self.skip_modifiers(i, end), end);
            if type_end != NONE
                && self.punct(type_end) == b'('
                && matches!(self.punct(type_end + 1), b'*' | b'&' | AND_AND)
                && self.punct(self.pair(type_end).saturating_add(1)) == b'['
            {
                return true;
            }
            i = end + 1;
        }
        false
    }

    /// Есть ли в скобках то, что бывает только параметром: `int x`, `const T&`,
    /// `T*`. Остальное, `a`, `T& a`, `f(x)`, — ещё и выражение, и оригинал
    /// выбирает его: `Foo (*a)(T)` для него вызов `Foo`, а `Foo (*a)(T b)` — нет.
    pub fn has_declaration(&self, open: usize, close: usize) -> bool {
        self.has_parameter(open, close, false)
    }

    /// То же для скобок вызова: `T(a)(b)` при `strict` — выражение.
    pub fn has_parameter(&self, open: usize, close: usize, strict: bool) -> bool {
        // Списки, до которых очередь ещё не дошла: вложены они бывают как угодно
        // глубоко, рекурсии здесь быть не должно.
        let mut lists: Vec<(usize, usize)> = Vec::new();
        let mut last = close;
        let mut i = open + 1;
        loop {
            while i < last {
                let end = self.next_comma(i, last);
                match self.declared(i, end, strict) {
                    Declared::Yes => return true,
                    Declared::No => {}
                    Declared::Inside(open, close) => lists.push((open, close)),
                }
                i = end + 1;
            }
            match lists.pop() {
                Some(list) => {
                    i = list.0 + 1;
                    last = list.1;
                }
                None => return false,
            }
        }
    }

    /// Есть ли среди параметров указатель на функцию `T (*a)(b)`, который
    /// читается и как вызов `T(*a)`.
    pub fn has_callback(&self, open: usize, close: usize) -> bool {
        let mut i = open + 1;
        while i < close {
            let next = self.close_of(i + 1, close).saturating_add(1);
            if matches!(self.word(i), 0 | PRIMITIVE)
                && self.punct(i + 1) == b'('
                && self.is_pointer_start(i + 2)
                && matches!(self.punct(next), b'(')
            {
                return true;
            }
            i = self.next_comma(i, close) + 1;
        }
        false
    }

    fn declared(&self, start: usize, end: usize, strict: bool) -> Declared {
        let from = self.skip_modifiers(start, end);
        let first = self.word(from);
        // `MACRO(A, struct, B)`: слово `struct` само по себе — просто имя.
        let record = matches!(first, STRUCT | ENUM) && !(self.cpp && from + 1 == end);
        if from > start
            || self.punct(from) == ELLIPSIS
            || record
            || matches!(first, AUTO | TYPENAME)
        {
            return Declared::Yes;
        }
        let mut i = self.type_end(from, end);
        if i == NONE {
            return Declared::No;
        }
        let applied = matches!(self.punct(i), b'(' | b'{') && i < end;
        if (first == SIZED && i > from + 1) || (first == PRIMITIVE && self.cpp && !applied) {
            return Declared::Yes;
        }
        if i < end && matches!(self.word(i), 0 | MODIFIER) {
            return yes_if(self.punct(i - 1) != b'>');
        }
        if applied {
            // `T (*)(int)`, `T (&)[3]`.
            let pointer = self.is_pointer_start(i + 1);
            if pointer && (self.punct(i + 2) == b')' || self.word(i + 2) == MODIFIER) {
                return Declared::Yes;
            }
            // `T (*a)(int b)`, но не `T (*a)(b)`.
            let next = self.close_of(i, end).saturating_add(1);
            let last = self.close_of(next, end);
            if next == end && self.punct(i) == b'(' {
                // `A(int x)`: функция без имени, которая возвращает `A`.
                return Declared::Inside(i, next - 1);
            }
            if self.punct(next) != b'(' || last == NONE {
                return Declared::No;
            }
            if strict || pointer {
                return Declared::Inside(next, last);
            }
            return yes_if(self.word(i + 1) == 0);
        }
        let pointer = i;
        while i < end
            && (matches!(self.punct(i), b'*' | b'&' | AND_AND) || self.word(i) == MODIFIER)
        {
            i += 1;
        }
        let empty = !self.cpp && self.punct(i) == b'[' && self.close_of(i, end) == i + 1;
        if self.word(i.wrapping_sub(1)) == MODIFIER {
            // `T *restrict a` — параметр, а `T* const` оригинал читает иначе.
            return yes_if(i > pointer && i < end);
        }
        yes_if(empty || (i == end && i > pointer))
    }

    /// Разбор того, что идёт за списком параметров.
    pub fn function_tail(&self, from: usize, to: usize) -> Tail {
        let limit = to.min(from.saturating_add(MAX_HEADER));
        let mut i = from;
        let mut declarator_end = NONE;
        let mut arrow = false;
        while i < limit {
            let code = self.word(i);
            let at = if declarator_end == NONE {
                i
            } else {
                declarator_end
            };
            match code {
                // Тип после параметров бывает только за стрелкой: `API M(a)` и на следующей
                // строке `int f(int x) {`.
                PRIMITIVE | SIZED if !arrow && (!self.cpp || self.has_line_start(from, i)) => {
                    return Tail::None(i);
                }
                MODIFIER | VIRTUAL | CALL_MODIFIER | PRIMITIVE | SIZED | AUTO => i += 1,
                TRY => {
                    declarator_end = at;
                    i += 1;
                }
                REQUIRES => i = self.constraint_end(i + 1, to),
                NOEXCEPT | ATTRIBUTE | ASM | DECLTYPE | TYPENAME | CONDITION | LOOP => {
                    if code == CONDITION || code == LOOP {
                        return Tail::None(i);
                    }
                    i = self.after_group(i, to);
                }
                0 => {
                    i = self.qualified_end(i, to);
                    if self.punct(i) == b'(' {
                        let close = self.close_of(i, to);
                        if close == NONE {
                            return Tail::None(i);
                        }
                        i = close + 1;
                    }
                }
                255 => match self.punct(i) {
                    b'{' => {
                        return if self.pair(i) == NONE {
                            Tail::None(i)
                        } else {
                            Tail::Body(i, at, NONE)
                        };
                    }
                    b'&' | AND_AND | b'*' | ARROW => {
                        arrow = arrow || self.punct(i) == ARROW;
                        i += 1;
                    }
                    crate::tokens::SCOPE => i += 1,
                    b'(' | b'[' => {
                        let close = self.close_of(i, to);
                        if close == NONE {
                            return Tail::None(i);
                        }
                        i = close + 1;
                    }
                    b':' if self.cpp => {
                        let body = self.initializers_end(i + 1, to);
                        return if body == NONE {
                            Tail::None(i)
                        } else {
                            Tail::Body(body, at, i)
                        };
                    }
                    b'=' => {
                        let next = self.word(i + 1);
                        if (next == DEFAULT || next == DELETE) && self.punct(i + 2) == b';' {
                            return Tail::Clause(i + 3, at);
                        }
                        let zero = self.kind_of(i + 1) == Kind::Number
                            && self.tokens[i + 1].code == 1
                            && self.punct(i + 2) == b';';
                        if zero && self.cpp {
                            return Tail::Zero(i + 3, at);
                        }
                        return Tail::None(i);
                    }
                    _ => return Tail::None(i),
                },
                _ => return Tail::None(i),
            }
        }
        Tail::None(to)
    }

    /// Начинается ли строка с какого-нибудь слова или знака от `from` до `to`.
    fn has_line_start(&self, from: usize, to: usize) -> bool {
        let mut i = from;
        while i <= to {
            if self.marked(i, LINE_START) {
                return true;
            }
            i += 1;
        }
        false
    }

    /// Условие после `requires`: `A<T> && (B || C<T>)`, `requires(T t) {…}`.
    pub fn constraint_end(&self, from: usize, to: usize) -> usize {
        let mut i = from;
        while i < to {
            while self.punct(i) == b'!' {
                i += 1;
            }
            if self.word(i) == REQUIRES {
                i = self.after_group(i, to);
                let close = self.close_of(i, to);
                if self.punct(i) != b'{' || close == NONE {
                    return i;
                }
                i = close + 1;
            } else if self.punct(i) == b'(' {
                let close = self.close_of(i, to);
                if close == NONE {
                    return i;
                }
                i = close + 1;
            } else if self.word(i) == LITERAL {
                i += 1;
            } else {
                let end = self.qualified_end(i, to);
                if end == i {
                    return i;
                }
                i = end;
                if self.punct(i) == b'(' {
                    i = self.after_group(i - 1, to);
                }
            }
            if self.punct(i) != AND_AND && self.punct(i) != OPERATOR {
                return i;
            }
            i += 1;
        }
        i
    }

    /// Группа `{…}` блока `catch (…) {…}` после тела, закрытого в `close`:
    /// позиция после последнего такого блока.
    pub fn handlers_end(&self, close: usize, to: usize) -> usize {
        let mut end = close + 1;
        while self.word(end) == LOOP && end < to {
            let open = self.after_group(end, to);
            let last = self.close_of(open, to);
            if open == end + 1 || self.punct(open) != b'{' || last == NONE {
                return end;
            }
            end = last + 1;
        }
        end
    }

    /// Список инициализаторов конструктора: позиция `{` тела либо NONE.
    fn initializers_end(&self, from: usize, limit: usize) -> usize {
        let to = limit.min(from.saturating_add(4 * MAX_HEADER));
        let mut i = from;
        while i < to {
            let mut name_end = self.qualified_end(i, to);
            if self.word(i) == TEMPLATE || self.word(i) == TYPENAME {
                name_end = self.qualified_end(i + 1, to);
            }
            if name_end == i {
                return if self.punct(i) == b'{' && self.pair(i) != NONE {
                    i
                } else {
                    NONE
                };
            }
            i = name_end;
            let p = self.punct(i);
            if p != b'(' && p != b'{' {
                return NONE;
            }
            let close = self.close_of(i, to);
            if close == NONE {
                return if p == b'{' { i } else { NONE };
            }
            i = close + 1;
            if self.punct(i) == ELLIPSIS {
                i += 1;
            }
            match self.punct(i) {
                b',' => i += 1,
                b'{' => return if self.pair(i) == NONE { NONE } else { i },
                _ => return NONE,
            }
        }
        NONE
    }

    /// Объявления параметров по-старому (K&R): позиция `{` либо NONE.
    pub fn old_style_body(&self, open: usize, close: usize, limit: usize) -> usize {
        let to = limit.min(close.saturating_add(MAX_HEADER));
        let mut names = 0;
        let mut i = open + 1;
        while i < close {
            if self.word(i) != 0 || (i + 1 < close && self.punct(i + 1) != b',') {
                return NONE;
            }
            names += 1;
            i += 2;
        }
        if names == 0 {
            return NONE;
        }
        i = close + 1;
        let mut declarations = 0;
        while i < to && declarations <= names {
            if self.punct(i) == b'{' {
                return if declarations > 0 && self.pair(i) != NONE {
                    i
                } else {
                    NONE
                };
            }
            let code = self.word(i);
            if !(code == 0
                || code == PRIMITIVE
                || code == SIZED
                || code == STRUCT
                || code == ENUM
                || code == MODIFIER)
            {
                return NONE;
            }
            while i < to && self.punct(i) != b';' {
                let p = self.punct(i);
                if p == b'{' || p == b'}' || p == b'=' {
                    return NONE;
                }
                if p == b'(' || p == b'[' {
                    let end = self.close_of(i, to);
                    if end == NONE {
                        return NONE;
                    }
                    i = end;
                }
                i += 1;
            }
            declarations += 1;
            i += 1;
        }
        NONE
    }
}
