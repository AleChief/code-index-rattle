//! Границы типов, списков параметров и базовых типов Swift.

use super::Unit;
use super::lexer::{CLASS, CONTEXTUAL, DIRECTIVE, EFFECT, KEYWORD, SELF, WHERE};
use crate::text::{NONE, slice};
use crate::tokens::{ARROW, COALESCE, ELLIPSIS, Kind, OPERATOR};

/// Дальше этого числа токенов закрывающая `>` не ищется.
const MAX_ANGLES: usize = 400;

/// Токен после `>`, парной к `<` с номером `open`; NONE — это сравнение.
pub fn angle_end(unit: &Unit, open: usize) -> usize {
    let mut depth = 0;
    let mut i = open;
    while i < unit.tokens.len() && i < open + MAX_ANGLES {
        match unit.punct(i) {
            b'<' => depth += 1,
            b'>' => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            b'(' | b'[' => {
                let close = unit.close_of(i);
                if close == NONE {
                    return NONE;
                }
                i = close;
            }
            b')' | b']' | b'{' | b'}' | b';' | DIRECTIVE => return NONE,
            OPERATOR if !unit.is_word_operator(i) => return NONE,
            0 => {
                let kind = unit.tokens[i].kind;
                if kind == Kind::Str || kind == Kind::Other {
                    return NONE;
                }
            }
            _ => {}
        }
        i += 1;
    }
    NONE
}

impl Unit {
    /// `==` в `where T == U`.
    fn is_word_operator(&self, i: usize) -> bool {
        self.tokens[i].end - self.tokens[i].start == 2
    }
}

/// `async`, `throws(Ошибка)`.
pub fn effects_end(unit: &Unit, from: usize) -> usize {
    let mut i = from;
    while unit.word(i) == EFFECT {
        i += 1;
        if unit.punct(i) == b'(' {
            i = unit.after(i);
        }
    }
    i
}

/// Конец одного типа с токена `from`: `[A: B]?`, `A.B<C>`, `(A) async -> B`,
/// `some P & Q`.
pub fn type_end(unit: &Unit, from: usize) -> usize {
    let mut i = from;
    loop {
        // Атрибуты и слова перед типом.
        loop {
            if unit.punct(i) == b'@' && unit.adjoins(i + 1) {
                i = attribute_name(unit, i);
                if unit.punct(i) == b'(' && unit.adjoins(i) && !is_function(unit, i) {
                    i = unit.after(i);
                }
                continue;
            }
            let leads = matches!(unit.word(i), KEYWORD | CONTEXTUAL)
                && (unit.word(i + 1) != 255 || matches!(unit.punct(i + 1), b'(' | b'[' | b'@'));
            let tilde = unit.punct(i) == b'~';
            // `each T`, `repeat each T`, `borrowing T`.
            let pair =
                unit.word(i) == 0 && matches!(unit.word(i + 1), 0 | SELF) && !unit.breaks[i + 1];
            if leads || tilde || pair {
                i += 1;
                continue;
            }
            break;
        }
        let first = unit.punct(i);
        if first == b'(' || first == b'[' {
            i = unit.after(i);
        } else if unit.word(i) != 255 {
            i += 1;
        } else {
            return i.max(from);
        }
        i = suffix_end(unit, i);
        let after = effects_end(unit, i);
        if unit.punct(after) == ARROW {
            i = after + 1;
            continue;
        }
        if unit.punct(i) == b'&' {
            i += 1;
            continue;
        }
        return i;
    }
}

/// Конец имени атрибута с `@` на `from`: `@A`, `@a.B`.
fn attribute_name(unit: &Unit, from: usize) -> usize {
    let mut i = from + 2;
    while unit.punct(i) == b'.' && unit.adjoins(i) && unit.word(i + 1) != 255 {
        i += 2;
    }
    i
}

/// `(A, B) -> C`: скобки на `open` — параметры функции.
fn is_function(unit: &Unit, open: usize) -> bool {
    unit.punct(unit.after(open)) == ARROW
}

/// `<…>`, `.Name`, `?`, `!`, `??` после имени либо скобок.
fn suffix_end(unit: &Unit, from: usize) -> usize {
    let mut i = from;
    loop {
        match unit.punct(i) {
            b'<' => {
                let end = angle_end(unit, i);
                if end == NONE {
                    return i;
                }
                i = end;
            }
            b'.' if unit.word(i + 1) != 255 => i += 2,
            // `Модуль::Тип`.
            b':' if unit.punct(i + 1) == b':' && unit.adjoins(i + 1) && unit.word(i + 2) != 255 => {
                i += 3
            }
            b'?' | b'!' | COALESCE if unit.adjoins(i) => i += 1,
            _ => return i,
        }
    }
}

/// Дальше этого числа шагов конец `where …` не ищется.
const MAX_CLAUSE: usize = 400;

/// Конец `where …` и других частей заголовка: `{` либо новый оператор.
pub fn clause_end(unit: &Unit, from: usize) -> usize {
    let mut i = from;
    let mut steps = 0;
    while i < unit.tokens.len() && steps < MAX_CLAUSE {
        steps += 1;
        let p = unit.punct(i);
        if p == b'{'
            || p == b'}'
            || (i > from && unit.is_new_statement(i) && unit.ends_value(i - 1))
        {
            return i;
        }
        i = unit.after(i);
    }
    i
}

/// Параметры `(a b: T = значение, …)`: без атрибутов и значений по умолчанию.
pub fn parameters(unit: &Unit, from: usize, to: usize, out: &mut Vec<(usize, usize)>) {
    let mut i = from;
    while i < to {
        while unit.punct(i) == b'@' {
            i += 2;
            while unit.punct(i) == b'.' {
                i += 2;
            }
            // `@Builder<A, B> _ x: T`.
            if unit.punct(i) == b'<' && angle_end(unit, i) != NONE {
                i = angle_end(unit, i);
            }
            if unit.punct(i) == b'(' {
                i = unit.after(i);
            }
        }
        let start = i;
        while i < to && unit.punct(i) != b':' && unit.punct(i) != b',' {
            i = unit.after(i);
        }
        if unit.punct(i) == b':' && i < to {
            i = type_end(unit, i + 1);
            if unit.punct(i) == ELLIPSIS {
                i += 1;
            }
            out.push((start, i.min(to)));
        }
        while i < to && unit.punct(i) != b',' {
            i = unit.after(i);
        }
        i += 1;
    }
}

/// Базовые типы после `:`; возвращает токен после них.
pub fn bases(unit: &Unit, from: usize, out: &mut Vec<(usize, usize)>) -> usize {
    let mut i = from;
    loop {
        // `@MainActor P`, `nonisolated P`: предок — `P`.
        while unit.punct(i) == b'@'
            || (unit.word(i) == CONTEXTUAL && (unit.is_name(i + 1) || unit.punct(i + 1) == b'@'))
        {
            i += if unit.punct(i) == b'@' { 2 } else { 1 };
        }
        let start = i;
        if unit.punct(i) == b'~' {
            i += 1;
        }
        if unit.word(i) == 255 && unit.punct(i) != b'(' {
            return i;
        }
        if unit.word(i) == WHERE {
            return i;
        }
        i = suffix_end(unit, unit.after(i));
        let after = effects_end(unit, i);
        if unit.punct(after) == ARROW {
            i = type_end(unit, after + 1);
        }
        if unit.word(start) != CLASS {
            out.push((start, i));
        }
        if unit.punct(i) != b',' && unit.punct(i) != b'&' {
            return i;
        }
        i += 1;
    }
}

/// Конец имени функции: слово либо знаки до `(` или `<T>`.
pub fn name_end(unit: &Unit, source: &str, from: usize) -> usize {
    if unit.word(from) != 255 {
        return from + 1;
    }
    let mut i = from;
    while i < unit.tokens.len()
        && unit.tokens[i].kind == Kind::Punct
        && unit.punct(i) != b'('
        && (i == from || unit.adjoins(i))
    {
        i += 1;
    }
    if i > from + 1
        && unit.word(i) != 255
        && slice(source, unit.tokens[i - 1].start, unit.tokens[i - 1].end) == "<"
    {
        i -= 1;
    }
    if i == from { NONE } else { i }
}
