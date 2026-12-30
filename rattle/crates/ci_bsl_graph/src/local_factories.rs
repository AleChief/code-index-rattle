//! Фабрики внутри модуля и передача модуля параметром в закрытую процедуру.
//!
//! У ребра графа один адрес, поэтому все места вызова должны сходиться на одном модуле.

use crate::factories::{FactoryCall, Functions, is_factory};
use crate::names::name_key;
use crate::receivers::{Context, module_variables};
use crate::tokens::{
    Token, back, is_by_value, is_end_function, is_execute, is_export, is_function, is_new,
    is_return, is_routine, lex, sym, word,
};
use ci_base::index::FileEntry;
use std::collections::{BTreeSet, HashMap, HashSet};

/// Аргументы вызова `Процедура(Модуль)`, где переменной присвоена фабрика: ключ
/// процедуры и номер вызова фабрики.
pub fn possible_transfers(tokens: &[Token], factories: &[FactoryCall]) -> Vec<(String, usize)> {
    let mut variables: HashMap<String, Vec<usize>> = HashMap::new();
    let mut i = 0;
    for call in factories {
        if !call.variable.is_empty() && !call.literal.is_empty() && !call.literal.contains('.') {
            match variables.get_mut(call.variable.as_str()) {
                Some(calls) => calls.push(i),
                None => {
                    variables.insert(call.variable.clone(), vec![i]);
                }
            }
        }
        i += 1;
    }
    let mut out = Vec::new();
    if variables.is_empty() {
        return out;
    }
    let mut open: Vec<usize> = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        if sym(tokens, at, '(') {
            open.push(at);
        } else if sym(tokens, at, ')') {
            open.pop();
        } else if let Some(calls) = variables.get(word(tokens, at)) {
            let before = back(at, 1);
            let argument = (sym(tokens, before, '(') || sym(tokens, before, ','))
                && (sym(tokens, at + 1, ')') || sym(tokens, at + 1, ','));
            if let (Some(paren), true) = (open.last(), argument) {
                let target = local_call(tokens, *paren);
                if !target.is_empty() {
                    for call in calls {
                        out.push((target.to_string(), *call));
                    }
                }
            }
        }
        at += 1;
    }
    out
}

/// Имя процедуры этого модуля, вызванной скобкой `paren`; пусто — вызов другой.
fn local_call(tokens: &[Token], paren: usize) -> &str {
    let name = back(paren, 1);
    let before = back(paren, 2);
    if sym(tokens, before, '.') || is_new(word(tokens, before)) || is_routine(word(tokens, before))
    {
        return "";
    }
    word(tokens, name)
}

/// Имя процедуры в исходном написании по ключу; повторённый ключ — `None`.
pub fn local_names(file: &FileEntry) -> HashMap<String, Option<String>> {
    let mut names: HashMap<String, Option<String>> = HashMap::new();
    for function in &file.parsed.functions {
        let key = name_key(function.name.as_str());
        let value = if names.contains_key(key.as_str()) {
            None
        } else {
            Some(function.name.clone())
        };
        names.insert(key, value);
    }
    names
}

/// Функция, которая либо сразу зовёт известную фабрику, либо проверяет имя по
/// метаданным и типу перед `Вычислить(Имя)`. Сверяется весь ход, а не имя функции.
pub fn is_wrapper(tokens: &[Token], context: &Context) -> bool {
    if !is_function(word(tokens, 0)) || !sym(tokens, 2, '(') {
        return false;
    }
    let arg = if is_by_value(word(tokens, 3)) { 4 } else { 3 };
    let parameter = word(tokens, arg);
    if parameter.is_empty() || !sym(tokens, arg + 1, ')') {
        return false;
    }
    let body = &tokens[arg + 2..];
    if !is_return(word(body, 0)) {
        return is_checked_eval(body, parameter, context);
    }
    let qualifier = word(body, 1);
    let known = match context.qualifiers.get(qualifier) {
        Some(functions) => functions.contains_key(word(body, 3)),
        None => false,
    };
    let end = if sym(body, 7, ';') { 8 } else { 7 };
    known
        && qualifier != parameter
        && !context.is_shared(qualifier)
        && sym(body, 2, '.')
        && sym(body, 4, '(')
        && word(body, 5) == parameter
        && sym(body, 6, ')')
        && body.len() == end + 1
        && is_end_function(word(body, end))
}

/// Лексемы с места `at` совпадают с образцом. `А|Б` — любое из слов, `$п` и `$т` —
/// имена параметра и временной переменной.
fn matches(tokens: &[Token], at: usize, pattern: &[&str], parameter: &str, temp: &str) -> bool {
    let mut i = 0;
    while i < pattern.len() {
        let part = pattern[i];
        let found = match tokens.get(at + i) {
            Some(Token::Word(name)) => match part {
                "$п" => name == parameter,
                "$т" => name == temp,
                _ => is_one_of(name.as_str(), part),
            },
            Some(Token::Sym(symbol)) => part.len() == 1 && part.starts_with(*symbol),
            _ => false,
        };
        if !found {
            return false;
        }
        i += 1;
    }
    true
}

fn is_one_of(name: &str, variants: &str) -> bool {
    for variant in variants.split('|') {
        if variant == name {
            return true;
        }
    }
    false
}

const EVAL_CHECK: &[&str] = &[
    "если|if",
    "метаданные|metadata",
    ".",
    "общиемодули|commonmodules",
    ".",
    "найти|find",
    "(",
    "$п",
    ")",
    "<",
    ">",
    "неопределено|undefined",
    "тогда|then",
    "установитьбезопасныйрежим|setsafemode",
    "(",
    "истина|true",
    ")",
    ";",
];
const EVAL_BODY: &[&str] = &[
    "$т",
    "=",
    "вычислить|eval",
    "(",
    "$п",
    ")",
    ";",
    "иначе|else",
    "$т",
    "=",
    "неопределено|undefined",
    ";",
    "конецесли|endif",
    ";",
    "если|if",
    "типзнч|typeof",
    "(",
    "$т",
    ")",
    "<",
    ">",
    "тип|type",
    "(",
];
const EVAL_TYPE_CHECK: &[&str] = &[")", "тогда|then", "вызватьисключение|raise"];
const EVAL_RETURN: &[&str] = &[
    "конецесли|endif",
    ";",
    "возврат|return",
    "$т",
    ";",
    "конецфункции|endfunction",
];

/// `ОбщийМодуль` автономной обработки БСП.
fn is_checked_eval(tokens: &[Token], parameter: &str, context: &Context) -> bool {
    if !matches(tokens, 0, EVAL_CHECK, parameter, "") {
        return false;
    }
    let temp = word(tokens, 18);
    if temp.is_empty() || temp == parameter || context.is_shared(temp) {
        return false;
    }
    if !matches(tokens, 18, EVAL_BODY, parameter, temp) {
        return false;
    }
    match tokens.get(41) {
        Some(Token::Str(name)) if is_factory(name_key(name.as_str()).as_str()) => {}
        _ => return false,
    }
    if !matches(tokens, 42, EVAL_TYPE_CHECK, parameter, temp) {
        return false;
    }
    let mut end = 42;
    while end < tokens.len() && !sym(tokens, end, ';') {
        end += 1;
    }
    tokens.len() == end + 7 && matches(tokens, end + 1, EVAL_RETURN, parameter, temp)
}

/// Фабрики модуля вместе с его закрытыми обёртками над известными фабриками.
pub fn with_wrappers(file: &FileEntry, context: &Context) -> Functions {
    let mut found: Functions = HashMap::new();
    for function in &file.parsed.functions {
        let key = name_key(function.name.as_str());
        if !is_factory(key.as_str()) || context.bare.contains_key(key.as_str()) {
            continue;
        }
        let single = !found.contains_key(key.as_str());
        let valid = single && is_wrapper(&lex(function.body.as_str()), context);
        found.insert(key, valid);
    }
    let mut bare = context.bare.clone();
    for (key, valid) in found {
        if valid {
            bare.insert(key, false);
        }
    }
    bare
}

/// Место аргумента `position` в каждом вызове процедуры `target`. `None` — вызовов
/// нет или где-то аргумент пропущен либо вычисляется.
pub fn argument_places(tokens: &[Token], target: &str, position: usize) -> Option<Vec<usize>> {
    let mut out = Vec::new();
    let mut open = 0;
    while open < tokens.len() {
        if sym(tokens, open, '(') && local_call(tokens, open) == target {
            out.push(argument_place(tokens, open, position)?);
        }
        open += 1;
    }
    if out.is_empty() { None } else { Some(out) }
}

fn argument_place(tokens: &[Token], open: usize, position: usize) -> Option<usize> {
    let mut depth = 0;
    let mut current = 0;
    let mut start = open + 1;
    let mut i = start;
    while i < tokens.len() {
        if sym(tokens, i, '(') || sym(tokens, i, '[') {
            depth += 1;
        } else if sym(tokens, i, ')') || sym(tokens, i, ']') || sym(tokens, i, ',') {
            if depth > 0 {
                if !sym(tokens, i, ',') {
                    depth -= 1;
                }
            } else if !sym(tokens, i, ']') {
                if current == position {
                    let single = i == start + 1 && !word(tokens, start).is_empty();
                    return if single { Some(start) } else { None };
                }
                if sym(tokens, i, ')') {
                    return None;
                }
                current += 1;
                start = i + 1;
            }
        }
        i += 1;
    }
    None
}

/// Номер параметра `receiver`, если процедура закрытая и только вызывает его методы.
pub fn parameter_position(tokens: &[Token], receiver: &str) -> Option<usize> {
    if !is_routine(word(tokens, 0)) || !sym(tokens, 2, '(') {
        return None;
    }
    let mut end = 0;
    while end < tokens.len() && !sym(tokens, end, ')') {
        end += 1;
    }
    if end >= tokens.len() || is_export(word(tokens, end + 1)) {
        return None;
    }
    let mut position = None;
    let mut current = 0;
    let mut start = 3;
    let mut i = 3;
    while i <= end {
        if i == end || sym(tokens, i, ',') {
            let name = if is_by_value(word(tokens, start)) {
                start + 1
            } else {
                start
            };
            if position.is_none() && i == name + 1 && word(tokens, name) == receiver {
                position = Some(current);
            }
            current += 1;
            start = i + 1;
        }
        i += 1;
    }
    if position.is_none() {
        return None;
    }
    let mut used = false;
    let mut i = end + 1;
    while i < tokens.len() {
        if sym(tokens, i, '#') || is_execute(word(tokens, i)) {
            return None;
        }
        if word(tokens, i) == receiver && !sym(tokens, i - 1, '.') {
            let method = sym(tokens, i + 1, '.')
                && !word(tokens, i + 2).is_empty()
                && sym(tokens, i + 3, '(');
            if !method {
                return None;
            }
            used = true;
        }
        i += 1;
    }
    if used { position } else { None }
}

/// Модули в параметрах процедуры: по всем местам её вызова в этом модуле.
pub fn infer(
    file: &FileEntry,
    tokens: &[Token],
    context: &Context,
    callees: &[String],
) -> HashMap<String, String> {
    let mut values = HashMap::new();
    let target = word(tokens, 1);
    if target.is_empty() {
        return values;
    }
    let mut receivers: BTreeSet<String> = BTreeSet::new();
    for callee in callees {
        if let Some((receiver, _)) = callee.split_once('.') {
            receivers.insert(name_key(receiver));
        }
    }
    let mut callers: Option<BTreeSet<String>> = None;
    for receiver in receivers {
        let position = match parameter_position(tokens, receiver.as_str()) {
            Some(position) => position,
            None => continue,
        };
        if callers.is_none() {
            callers = Some(callers_of(file, target));
        }
        if let Some(callers) = &callers {
            if let Some(module) = passed_module(file, callers, target, position, context) {
                values.insert(receiver, module);
            }
        }
    }
    values
}

fn callers_of(file: &FileEntry, target: &str) -> BTreeSet<String> {
    let mut callers = BTreeSet::new();
    for call in &file.parsed.calls {
        if !call.callee.contains('.') && name_key(call.callee.as_str()) == target {
            callers.insert(call.caller.clone());
        }
    }
    callers
}

/// Единственное тело процедуры `name`; `None` — нет ни одного или их несколько.
pub fn single_body<'a>(file: &'a FileEntry, name: &str) -> Option<&'a str> {
    let mut body = None;
    for function in &file.parsed.functions {
        if function.name == name {
            if body.is_some() {
                return None;
            }
            body = Some(function.body.as_str());
        }
    }
    body
}

/// Модуль, который передают все вызывающие. `None` — где-то он неизвестен или другой.
fn passed_module(
    file: &FileEntry,
    callers: &BTreeSet<String>,
    target: &str,
    position: usize,
    context: &Context,
) -> Option<String> {
    let mut module: Option<String> = None;
    for caller in callers {
        let tokens = lex(single_body(file, caller.as_str())?);
        let places = argument_places(&tokens, target, position)?;
        let mut readonly = HashSet::new();
        for place in &places {
            readonly.insert(*place);
        }
        let variables = module_variables(&tokens, context, &readonly, &[]);
        for place in places {
            let found = variables.get(word(&tokens, place))?;
            if found.contains('.') {
                return None;
            }
            if let Some(known) = &module {
                if name_key(known.as_str()) != name_key(found.as_str()) {
                    return None;
                }
            }
            module = Some(found.clone());
        }
    }
    module
}
