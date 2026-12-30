//! Отличает тип табличной части в строке от псевдонима таблицы запроса.
//!
//! `ДокументТабличнаяЧасть.Заказ` — тип, но то же слово может быть объявлено
//! псевдонимом (`КАК ДокументТабличнаяЧасть`) в другом литерале модуля. Тогда
//! литерал считается ссылкой, только если он аргумент `Тип(…)` или
//! `ОписаниеТипов(…)` во всех вариантах препроцессора, где он есть.

use crate::names::{is_word, lower_slice};
use crate::preprocessor::{Branches, Condition, DELETED, is_gap};
use crate::scan::{STRING_MARKER, word_end};
use std::collections::HashMap;

/// Предел перебора вариантов препроцессора; за ним принадлежность не доказана.
const MAX_VARIANT_STATES: usize = (1 << 17) - 1;

struct TypeCall {
    start: usize,
    end: usize,
    /// Сколько первых аргументов принимают имя типа.
    typed_args: usize,
}

pub struct TypeArguments {
    code: Vec<char>,
    conditions: Vec<Option<Condition>>,
    branches: Branches,
    /// Места маркеров литералов.
    literals: Vec<usize>,
    /// Концы операторов: `;` и `КонецПроцедуры`.
    boundaries: Vec<usize>,
    calls: Vec<TypeCall>,
}

/// Имя литерала из текста: в варианте кода либо отсутствует, либо ссылка, либо псевдоним.
enum Role {
    Absent,
    Reference,
    Alias,
}

/// Символ препроцессора, от которого зависит вариант.
#[derive(Clone, PartialEq)]
enum Symbol {
    Named(String),
    /// Неразобранное условие с этим номером.
    Unparsed(usize),
}

struct Variant {
    chosen: Vec<(Symbol, bool)>,
    /// Уже вычисленные ветки.
    active: HashMap<usize, bool>,
}

impl Variant {
    /// `Err` — значение символа ещё не выбрано.
    fn value(&self, symbol: Symbol) -> Result<bool, Symbol> {
        for (known, value) in &self.chosen {
            if *known == symbol {
                return Ok(*value);
            }
        }
        Err(symbol)
    }

    /// Глубина рекурсии ограничена при разборе условия.
    fn eval(&self, condition: &Condition) -> Result<bool, Symbol> {
        match condition {
            Condition::True => Ok(true),
            Condition::Symbol(name) => self.value(Symbol::Named(name.clone())),
            Condition::Not(inner) => Ok(!self.eval(inner)?),
            Condition::All(parts) => {
                for part in parts {
                    if !self.eval(part)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            Condition::Any(parts) => {
                for part in parts {
                    if self.eval(part)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
        }
    }
}

impl TypeArguments {
    /// `conditions` — условия строк `#Если`, `#ИначеЕсли`, `#Иначе` по порядку.
    pub fn new(code: Vec<char>, conditions: Vec<Option<Condition>>) -> TypeArguments {
        let mut literals = Vec::new();
        let mut boundaries = Vec::new();
        let mut calls = Vec::new();
        let mut i = 0;
        while i < code.len() {
            if !is_word(code[i]) {
                if code[i] == STRING_MARKER {
                    literals.push(i);
                } else if code[i] == ';' {
                    boundaries.push(i);
                }
                i += 1;
                continue;
            }
            let start = i;
            i = word_end(&code, i);
            let length = i - start;
            // Прочие слова не приводим к нижнему регистру: их большинство.
            if length != 3 && length != 4 && !(length >= 11 && length <= 15) {
                continue;
            }
            let typed_args = match lower_slice(&code, start, i).as_str() {
                "тип" | "type" => 1,
                "описаниетипов" | "typedescription" => 3,
                "конецпроцедуры" | "endprocedure" | "конецфункции" | "endfunction" =>
                {
                    boundaries.push(start);
                    continue;
                }
                _ => continue,
            };
            calls.push(TypeCall {
                start,
                end: i,
                typed_args,
            });
        }
        let branches = Branches::new(&code);
        TypeArguments {
            code,
            conditions,
            branches,
            literals,
            boundaries,
            calls,
        }
    }

    /// Ссылка ли литерал `ordinal`: он остаётся после препроцессора и допустим в
    /// каждом варианте, где есть. `declarations` — литералы, объявляющие псевдоним:
    /// номер литерала со словом `КАК` и номер литерала с именем.
    pub fn is_reference(&self, ordinal: usize, declarations: &[(usize, usize)]) -> bool {
        let literal = match self.literals.get(ordinal) {
            Some(&at) => at,
            None => return false,
        };
        let mut chosen: Vec<(Symbol, bool)> = Vec::new();
        let mut present = false;
        let mut state = 0;
        while state < MAX_VARIANT_STATES {
            state += 1;
            let mut variant = Variant {
                chosen,
                active: HashMap::new(),
            };
            let role = self.role(literal, declarations, &mut variant);
            chosen = variant.chosen;
            match role {
                Ok(Role::Alias) => return false,
                Ok(Role::Reference) => present = true,
                Ok(Role::Absent) => {}
                Err(symbol) => {
                    // Перебираются только решения, нужные этому варианту.
                    chosen.push((symbol, false));
                    continue;
                }
            }
            loop {
                match chosen.pop() {
                    Some((_, true)) => {}
                    Some((symbol, false)) => {
                        chosen.push((symbol, true));
                        break;
                    }
                    None => return present,
                }
            }
        }
        false
    }

    fn role(
        &self,
        literal: usize,
        declarations: &[(usize, usize)],
        variant: &mut Variant,
    ) -> Result<Role, Symbol> {
        if !self.active(literal, variant)? {
            return Ok(Role::Absent);
        }
        for (keyword, name) in declarations {
            if self.active(self.literals[*keyword], variant)?
                && self.active(self.literals[*name], variant)?
            {
                let owned = self.owned_by_call(literal, variant)?;
                return Ok(if owned { Role::Reference } else { Role::Alias });
            }
        }
        Ok(Role::Reference)
    }

    /// Ближайшие вызовы слева до конца предыдущего оператора этого варианта.
    fn owned_by_call(&self, literal: usize, variant: &mut Variant) -> Result<bool, Symbol> {
        let mut separator = self.boundaries.partition_point(|at: &usize| *at < literal);
        let mut call = self
            .calls
            .partition_point(|call: &TypeCall| call.start < literal);
        while call > 0 {
            call -= 1;
            while separator > 0 && self.boundaries[separator - 1] >= self.calls[call].start {
                separator -= 1;
                if self.active(self.boundaries[separator], variant)? {
                    return Ok(false);
                }
            }
            if self.call_owns(&self.calls[call], literal, variant)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn call_owns(
        &self,
        call: &TypeCall,
        literal: usize,
        variant: &mut Variant,
    ) -> Result<bool, Symbol> {
        if !self.active(call.start, variant)? {
            return Ok(false);
        }
        let mut before = call.start;
        while before > 0 {
            before -= 1;
            if !is_gap(self.code[before]) && self.active(before, variant)? {
                if self.code[before] == '.' {
                    return Ok(false);
                }
                break;
            }
        }
        let mut opened = false;
        let mut depth: usize = 0;
        let mut arg = 1;
        // В аргументе есть что-то кроме литерала.
        let mut other = false;
        let mut owns = false;
        let mut i = call.end;
        while i < self.code.len() {
            let c = self.code[i];
            if is_gap(c) || !self.active(i, variant)? {
                i += 1;
                continue;
            }
            if !opened {
                if c != '(' {
                    return Ok(false);
                }
                opened = true;
            } else if depth == 0 && (c == ',' || c == ')' || c == ';') {
                if c == ';' {
                    return Ok(false);
                }
                if i > literal && !owns {
                    if other || arg > call.typed_args {
                        return Ok(false);
                    }
                    owns = true;
                }
                if c == ')' {
                    return Ok(owns);
                }
                if i < literal && arg == call.typed_args {
                    return Ok(false);
                }
                arg += 1;
                other = false;
            } else {
                if i != literal {
                    other = true;
                }
                if c == '(' {
                    depth += 1;
                } else if c == ')' {
                    depth -= 1;
                }
            }
            i += 1;
        }
        Ok(false)
    }

    /// Есть ли символ `position` в этом варианте.
    fn active(&self, position: usize, variant: &mut Variant) -> Result<bool, Symbol> {
        let branch = self.branches.place(position);
        if branch == DELETED {
            return Ok(false);
        }
        let mut current = branch;
        let mut pending = Vec::new();
        let mut active = true;
        while current != 0 {
            if let Some(&known) = variant.active.get(&current) {
                active = known;
                break;
            }
            pending.push(current);
            current = self.branches.parent(current);
        }
        while let Some(branch) = pending.pop() {
            // Условия внутри выключенной ветки на вариант не влияют.
            if active {
                active = self.selected(branch, variant)?;
            }
            variant.active.insert(branch, active);
        }
        Ok(active)
    }

    fn selected(&self, branch: usize, variant: &Variant) -> Result<bool, Symbol> {
        let candidates = self.branches.candidates(branch);
        let mut i = 0;
        while i < candidates.len() {
            let number = candidates[i];
            let value = match self.conditions.get(number) {
                Some(Some(condition)) => variant.eval(condition)?,
                _ => variant.value(Symbol::Unparsed(number))?,
            };
            if value {
                return Ok(i + 1 == candidates.len());
            }
            i += 1;
        }
        Ok(false)
    }
}
