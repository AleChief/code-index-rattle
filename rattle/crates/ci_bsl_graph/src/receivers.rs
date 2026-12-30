//! Переменные процедуры, в которых наверняка лежит модуль.
//!
//! ```text
//! МодульФайлов = ОбщегоНазначения.ОбщийМодуль("РаботаСФайлами");
//! МодульФайлов.ПриСозданииНаСервере(ЭтотОбъект);
//! ```
//!
//! Переменная принимается, если каждое её присваивание кладёт один и тот же модуль и
//! изменить её больше никто не может: чтение до присваивания, передача по ссылке,
//! переменная модуля, `Выполнить` и `#Если` в теле отменяют вывод.

use crate::factories::{FunctionSets, Functions, manager_literal};
use crate::names::name_key;
use crate::tokens::{
    Token, back, is_execute, is_export, is_new, is_undefined, lex, statement_end, statement_start,
    sym, word,
};
use std::collections::{HashMap, HashSet};

/// Метка вызова метода у результата выражения.
pub const RESULT_CALL_PREFIX: &str = "().";

/// То, что видно процедуре в её модуле.
pub struct Context {
    /// Фабрики по ключу модуля-квалификатора.
    pub qualifiers: FunctionSets,
    /// Фабрики самого модуля.
    pub bare: Functions,
    /// Ключи переменных модуля (`Перем` вне процедур).
    pub module_vars: HashSet<String>,
    pub globals: HashSet<String>,
}

impl Context {
    pub fn is_shared(&self, name: &str) -> bool {
        self.module_vars.contains(name) || self.globals.contains(name)
    }
}

/// Модуль из правой части, которая начинается с `at` и целиком состоит из вызова
/// фабрики. Литерал с точкой — модуль менеджера, `"<Папка>.<Имя>"`.
fn module_literal(
    tokens: &[Token],
    at: usize,
    context: &Context,
    shadowed: &HashSet<String>,
) -> Option<String> {
    let mut start = at;
    let mut functions = &context.bare;
    if sym(tokens, at + 1, '.') {
        let qualifier = word(tokens, at);
        if shadowed.contains(qualifier) {
            return None;
        }
        functions = context.qualifiers.get(qualifier)?;
        start = at + 2;
    }
    let name = match tokens.get(start + 2) {
        Some(Token::Str(name)) => name.as_str(),
        _ => return None,
    };
    let function = word(tokens, start);
    let managers = *functions.get(function)?;
    let call = sym(tokens, start + 1, '(') && sym(tokens, start + 3, ')');
    if !call || !statement_end(tokens, start + 4) {
        return None;
    }
    if !name.contains('.') {
        return Some(name.to_string());
    }
    if managers {
        manager_literal(function, name)
    } else {
        None
    }
}

#[derive(Clone, Default)]
struct Variable {
    assigned: bool,
    poisoned: bool,
    module: Option<String>,
}

/// Место в объявлении `Перем А, Б Экспорт;`.
#[derive(Clone, Copy, PartialEq)]
enum Declaration {
    None,
    ExpectName,
    AfterName,
}

/// Квалификаторы, которые процедура подменяет своим именем. `None` — в теле есть
/// условная директива или исполняемый текст, вывод невозможен.
fn shadowed_qualifiers(tokens: &[Token], context: &Context) -> Option<HashSet<String>> {
    let mut shadowed = HashSet::new();
    let mut i = 0;
    while i < tokens.len() {
        // Строки `#Область` выброшены при разборе.
        if sym(tokens, i, '#') {
            return None;
        }
        let name = word(tokens, i);
        if !name.is_empty() && !sym(tokens, back(i, 1), '.') {
            if is_execute(name) {
                return None;
            }
            if context.qualifiers.contains_key(name)
                && (!sym(tokens, i + 1, '.') || context.is_shared(name))
            {
                shadowed.insert(name.to_string());
            }
        }
        i += 1;
    }
    Some(shadowed)
}

/// Переменные, набранные проходом по телу.
struct Scan {
    variables: HashMap<String, Variable>,
    declared: HashSet<String>,
    /// Открытые скобки: вызов ли это с передачей аргументов по ссылке.
    parens: Vec<bool>,
    declaration: Declaration,
}

impl Scan {
    /// Лексема относится к объявлению `Перем`.
    fn in_declaration(&mut self, token: &Token) -> bool {
        match (self.declaration, token) {
            (Declaration::None, _) => return false,
            (Declaration::ExpectName, Token::Word(name)) => {
                self.declared.insert(name.clone());
                self.declaration = Declaration::AfterName;
                return true;
            }
            (Declaration::AfterName, Token::Sym(',')) => {
                self.declaration = Declaration::ExpectName;
                return true;
            }
            (Declaration::AfterName, Token::Word(name)) => {
                if is_export(name.as_str()) {
                    return true;
                }
            }
            _ => {}
        }
        // `Перем М` без `;`: лексема — уже код.
        self.declaration = Declaration::None;
        false
    }
}

/// `А` в `Метод(А, Б)`: аргумент целиком.
fn is_argument(tokens: &[Token], at: usize) -> bool {
    let before = back(at, 1);
    (sym(tokens, before, '(') || sym(tokens, before, ','))
        && (sym(tokens, at + 1, ')') || sym(tokens, at + 1, ','))
}

/// Ключ переменной → модуль: имя общего модуля или `"<Папка>.<Имя>"` менеджера.
/// Вызовы результата фабрики из `callees` добавляются с ключом `().<приёмник>`.
///
/// `readonly_args` — места аргументов, которые вызываемая процедура не меняет.
pub fn module_variables(
    tokens: &[Token],
    context: &Context,
    readonly_args: &HashSet<usize>,
    callees: &[String],
) -> HashMap<String, String> {
    let mut receivers = HashMap::new();
    let shadowed = match shadowed_qualifiers(tokens, context) {
        Some(shadowed) => shadowed,
        None => return receivers,
    };
    let mut scan = Scan {
        variables: HashMap::new(),
        declared: HashSet::new(),
        parens: Vec::new(),
        declaration: Declaration::None,
    };
    let mut i = 0;
    while i < tokens.len() {
        if !scan.in_declaration(&tokens[i]) {
            visit(tokens, i, context, &shadowed, readonly_args, &mut scan);
        }
        i += 1;
    }
    for (name, variable) in scan.variables {
        if variable.poisoned
            || (context.is_shared(name.as_str()) && !scan.declared.contains(name.as_str()))
        {
            continue;
        }
        if let Some(module) = variable.module {
            receivers.insert(name, module);
        }
    }
    for callee in callees {
        let call = match callee.strip_prefix(RESULT_CALL_PREFIX) {
            Some(call) => call,
            None => continue,
        };
        if let Some((receiver, _)) = call.rsplit_once('.') {
            if let Some(module) = module_literal(&lex(receiver), 0, context, &shadowed) {
                receivers.insert(format!("{RESULT_CALL_PREFIX}{receiver}"), module);
            }
        }
    }
    receivers
}

/// Учитывает одну лексему вне объявлений.
fn visit(
    tokens: &[Token],
    at: usize,
    context: &Context,
    shadowed: &HashSet<String>,
    readonly_args: &HashSet<usize>,
    scan: &mut Scan,
) {
    if sym(tokens, at, '(') {
        // Аргументы `Новый Тип(…)` переменную не изменяют.
        let by_ref = !word(tokens, back(at, 1)).is_empty() && !is_new(word(tokens, back(at, 2)));
        scan.parens.push(by_ref);
        return;
    }
    if sym(tokens, at, ')') {
        scan.parens.pop();
        return;
    }
    let name = word(tokens, at);
    if name.is_empty() {
        return;
    }
    if (name == "перем" || name == "var") && statement_start(tokens, at) {
        scan.declaration = Declaration::ExpectName;
        return;
    }
    // Член объекта — не переменная.
    if sym(tokens, back(at, 1), '.') {
        return;
    }
    let loop_variable = match word(tokens, back(at, 1)) {
        "для" | "for" | "каждого" | "each" => true,
        _ => false,
    };
    let mut variable = match scan.variables.get(name) {
        Some(known) => known.clone(),
        None => Variable::default(),
    };
    if loop_variable || (sym(tokens, at + 1, '=') && statement_start(tokens, at)) {
        let mut literal = None;
        if !loop_variable {
            // Начальное `Неопределено` модуля не задаёт, но и не портит.
            if !variable.assigned
                && is_undefined(word(tokens, at + 2))
                && statement_end(tokens, at + 3)
            {
                scan.variables.insert(name.to_string(), variable);
                return;
            }
            literal = module_literal(tokens, at + 2, context, shadowed);
        }
        let same = match (&literal, &variable.module) {
            (Some(_), None) => true,
            (Some(new), Some(old)) => name_key(new.as_str()) == name_key(old.as_str()),
            (None, _) => false,
        };
        variable.poisoned = variable.poisoned || !same;
        if variable.module.is_none() {
            variable.module = literal;
        }
        variable.assigned = true;
    } else {
        let by_ref = is_argument(tokens, at) && scan.parens.last() == Some(&true);
        if !variable.assigned || (by_ref && !readonly_args.contains(&at)) {
            variable.poisoned = true;
        }
    }
    scan.variables.insert(name.to_string(), variable);
}
