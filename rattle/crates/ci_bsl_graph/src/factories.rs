//! Функции `ОбщийМодуль` (`CommonModule`) и модули, которые они возвращают по имени.

use crate::meta_forms::collection_folder_pairs;
use crate::modules::{classify_module, common_module_name, is_exported};
use crate::names::name_key;
use crate::tokens::{
    Token, back, is_block_end, is_by_value, is_export, is_function, is_return, lex, sym, word,
};
use ci_base::index::Index;
use ci_bsl_base::SourceFile;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Виды, чей модуль менеджера возвращает серверная фабрика БСП по имени `"Вид.Имя"`
/// (список `СерверныйМодульМенеджера`).
const MANAGER_FOLDERS: &[&str] = &[
    "Constants",
    "InformationRegisters",
    "AccumulationRegisters",
    "AccountingRegisters",
    "CalculationRegisters",
    "Catalogs",
    "Documents",
    "Reports",
    "DataProcessors",
    "BusinessProcesses",
    "DocumentJournals",
    "Tasks",
    "ChartsOfAccounts",
    "ExchangePlans",
    "ChartsOfCharacteristicTypes",
    "ChartsOfCalculationTypes",
];

const RU_FACTORY: &str = "общиймодуль";

pub fn is_factory(key: &str) -> bool {
    key == RU_FACTORY || key == "commonmodule"
}

/// Ключ функции-фабрики → отдаёт ли она модуль менеджера по имени `"Вид.Имя"`.
pub type Functions = HashMap<String, bool>;
/// Ключ модуля или путь → его фабрики.
pub type FunctionSets = HashMap<String, Functions>;

/// Папка вида в написании таблицы, если она есть в списке фабрики.
fn manager_folder(folder: &str) -> Option<&'static str> {
    for name in MANAGER_FOLDERS {
        if name.eq_ignore_ascii_case(folder) {
            return Some(*name);
        }
    }
    None
}

/// `"Справочники.Товары"` → `Catalogs.Товары`. Русская функция принимает только
/// русское имя коллекции, английская — только английское.
pub fn manager_literal(function: &str, literal: &str) -> Option<String> {
    let (kind, object) = literal.split_once('.')?;
    let kind = name_key(kind);
    let russian = function == RU_FACTORY;
    for (collection, folder) in collection_folder_pairs() {
        let is_russian = collection != folder;
        if is_russian == russian && name_key(collection) == kind {
            return manager_folder(folder).map(|name| format!("{name}.{object}"));
        }
    }
    None
}

/// Один ли параметр в сигнатуре `(Имя) Экспорт`. Запятая в строковом значении по
/// умолчанию параметры не делит.
fn has_one_parameter(args: &str) -> bool {
    let inner = match (args.find('('), args.rfind(')')) {
        (Some(open), Some(close)) if open < close => &args[open + 1..close],
        _ => return false,
    };
    let mut in_string = false;
    for c in inner.chars() {
        if c == '"' {
            in_string = !in_string;
        } else if c == ',' && !in_string {
            return false;
        }
    }
    !inner.trim().is_empty()
}

/// В функции есть ветка БСП, которая для имени с одной точкой возвращает менеджер
/// по исходному параметру. Допустима в первом операторе или в первой `ИначеЕсли`
/// после проверки общего модуля; иное устройство не распознаётся.
fn returns_manager_modules(body: &str) -> bool {
    let tokens = lex(body);
    let mut i = 0;
    while i < tokens.len() {
        if sym(&tokens, i, '#') {
            return false;
        }
        i += 1;
    }
    if !is_function(word(&tokens, 0)) || word(&tokens, 1).is_empty() || !sym(&tokens, 2, '(') {
        return false;
    }
    let mut at = 3;
    if is_by_value(word(&tokens, at)) {
        at += 1;
    }
    let parameter = word(&tokens, at);
    if parameter.is_empty() || !sym(&tokens, at + 1, ')') {
        return false;
    }
    at += 2;
    if is_export(word(&tokens, at)) {
        at += 1;
    }
    if !is_if(word(&tokens, at)) {
        return false;
    }
    if dotted_branch(&tokens, at + 1, parameter) {
        return true;
    }
    match first_else_if(&tokens, at, parameter) {
        Some(branch) => dotted_branch(&tokens, branch, parameter),
        None => false,
    }
}

fn is_if(word: &str) -> bool {
    word == "если" || word == "if"
}

/// Место за текстом `check`, если с `at` стоят его лексемы.
fn after(tokens: &[Token], at: usize, check: &str) -> Option<usize> {
    let expected = lex(check);
    let mut i = 0;
    while i < expected.len() {
        if tokens.get(at + i) != expected.get(i) {
            return None;
        }
        i += 1;
    }
    Some(at + expected.len())
}

fn first_else_if(tokens: &[Token], at: usize, parameter: &str) -> Option<usize> {
    let ru = format!("Если Метаданные.ОбщиеМодули.Найти({parameter}) <> Неопределено Тогда");
    let en = format!("If Metadata.CommonModules.Find({parameter}) <> Undefined Then");
    let mut i = match after(tokens, at, ru.as_str()) {
        Some(end) => end,
        None => after(tokens, at, en.as_str())?,
    };
    let mut nested = 0;
    while i < tokens.len() {
        match word(tokens, i) {
            "если" | "if" => nested += 1,
            "конецесли" | "endif" => {
                if nested == 0 {
                    return None;
                }
                nested -= 1;
            }
            "иначеесли" | "elsif" | "elseif" => {
                if nested == 0 {
                    return Some(i + 1);
                }
            }
            "иначе" | "else" => {
                if nested == 0 {
                    return None;
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// `СтрЧислоВхождений(Имя, ".") = 1 Тогда Возврат СерверныйМодульМенеджера(Имя);`
fn dotted_branch(tokens: &[Token], at: usize, parameter: &str) -> bool {
    let ru = format!("СтрЧислоВхождений({parameter}, \".\") = 1 Тогда");
    let en = format!("StrOccurrenceCount({parameter}, \".\") = 1 Then");
    let start = match after(tokens, at, ru.as_str()) {
        Some(end) => end,
        None => match after(tokens, at, en.as_str()) {
            Some(end) => end,
            None => return false,
        },
    };
    let helper = word(tokens, start + 1);
    is_return(word(tokens, start))
        && (helper == "серверныймодульменеджера" || helper == "servermanagermodule")
        && sym(tokens, start + 2, '(')
        && word(tokens, start + 3) == parameter
        && sym(tokens, start + 4, ')')
        && (sym(tokens, start + 5, ';') || is_block_end(word(tokens, start + 5)))
}

/// Что известно обо всех функциях с одним ключом.
#[derive(Clone, Copy)]
struct Traits {
    one_parameter: bool,
    managers: bool,
}

const ALL: Traits = Traits {
    one_parameter: true,
    managers: true,
};

fn join(a: Traits, b: Traits) -> Traits {
    Traits {
        one_parameter: a.one_parameter && b.one_parameter,
        managers: a.managers && b.managers,
    }
}

fn put(sets: &mut FunctionSets, owner: &str, function: &str, managers: bool) {
    if !sets.contains_key(owner) {
        sets.insert(owner.to_string(), HashMap::new());
    }
    if let Some(functions) = sets.get_mut(owner) {
        functions.insert(function.to_string(), managers);
    }
}

/// Что модуль даёт всем остальным, кроме процедур: строка на каждую фабрику общего модуля
/// или на каждую экспортную переменную модуля приложения. `None` — ничего.
///
/// Функция-фабрика — экспортная, и признаки общие для всех функций модуля с этим именем.
pub fn shared(index: &Index, at: usize) -> Option<String> {
    let path = index.files[at].path.as_str();
    let mut lines = String::new();
    if common_module_name(path).is_some() {
        let mut traits: BTreeMap<String, Traits> = BTreeMap::new();
        let mut exported: HashSet<String> = HashSet::new();
        for function in &index.rows(at).functions {
            let key = name_key(function.name.as_str());
            if !is_factory(key.as_str()) {
                continue;
            }
            if is_exported(function) {
                exported.insert(key.clone());
            }
            let own = Traits {
                one_parameter: match &function.args {
                    Some(args) => has_one_parameter(args.as_str()),
                    None => false,
                },
                managers: returns_manager_modules(index.body(at, &function.body).as_str()),
            };
            let known = match traits.get(key.as_str()) {
                Some(known) => *known,
                None => ALL,
            };
            traits.insert(key, join(known, own));
        }
        for (function, own) in traits {
            if exported.contains(function.as_str()) {
                lines.push_str(if own.one_parameter { "1" } else { "0" });
                lines.push_str(if own.managers { "1" } else { "0" });
                lines.push_str(function.as_str());
                lines.push('\n');
            }
        }
    } else if is_application_module(path) {
        for variable in &index.rows(at).variables {
            if let Some(value) = &variable.value {
                if is_export(name_key(value.as_str()).as_str()) {
                    lines.push_str(name_key(variable.name.as_str()).as_str());
                    lines.push('\n');
                }
            }
        }
    }
    if lines.is_empty() { None } else { Some(lines) }
}

/// Имя функции-фабрики и её признаки из строки `shared`.
fn factory_line(line: &str) -> Option<(&str, Traits)> {
    let (one_parameter, rest) = match line.strip_prefix('1') {
        Some(rest) => (true, rest),
        None => (false, line.strip_prefix('0')?),
    };
    let (managers, function) = match rest.strip_prefix('1') {
        Some(function) => (true, function),
        None => (false, rest.strip_prefix('0')?),
    };
    Some((
        function,
        Traits {
            one_parameter,
            managers,
        },
    ))
}

/// Фабрики, модули, которые они возвращают, и глобальные переменные.
#[derive(Default)]
pub struct Repository {
    /// Фабрики по ключу общего модуля. Функция берётся, если у всех функций с этим именем в
    /// модуле и у одноимённых модулей ровно один параметр.
    pub by_owner: FunctionSets,
    /// Фабрики по пути модуля.
    pub by_path: FunctionSets,
    /// Ключ общего модуля или `"<Папка>.<Имя>"` менеджера → номера файлов.
    pub modules: HashMap<String, Vec<usize>>,
    /// Экспортные переменные модулей приложения и внешнего соединения.
    pub globals: HashSet<String>,
}

fn is_application_module(path: &str) -> bool {
    let low = path.to_ascii_lowercase();
    low.ends_with("applicationmodule.bsl") || low.ends_with("externalconnectionmodule.bsl")
}

/// Ключ модуля, который может вернуть фабрика.
pub fn module_key(path: &str) -> Option<String> {
    if is_application_module(path) {
        return None;
    }
    let module = classify_module(path);
    let owner = module.owner?;
    match module.folder {
        None => Some(name_key(owner.as_str())),
        Some(folder) => {
            let folder = manager_folder(folder.as_str())?;
            Some(name_key(format!("{folder}.{owner}").as_str()))
        }
    }
}

impl Repository {
    pub fn new(files: &[SourceFile]) -> Repository {
        let mut out = Repository::default();
        let mut owners: BTreeMap<(String, String), Traits> = BTreeMap::new();
        let mut at = 0;
        for file in files {
            let path = file.path.as_str();
            if let Some(key) = module_key(path) {
                match out.modules.get_mut(key.as_str()) {
                    Some(files) => files.push(at),
                    None => {
                        out.modules.insert(key, vec![at]);
                    }
                }
            }
            at += 1;
            let shared = match &file.shared {
                Some(shared) => shared.as_str(),
                None => continue,
            };
            let owner = match common_module_name(path) {
                Some(name) => name_key(name.as_str()),
                None => {
                    for name in shared.lines() {
                        out.globals.insert(name.to_string());
                    }
                    continue;
                }
            };
            for line in shared.lines() {
                let (function, own) = match factory_line(line) {
                    Some(found) => found,
                    None => continue,
                };
                if own.one_parameter {
                    put(&mut out.by_path, path, function, own.managers);
                }
                let key = (owner.clone(), function.to_string());
                let known = match owners.get(&key) {
                    Some(known) => *known,
                    None => ALL,
                };
                owners.insert(key, join(known, own));
            }
        }
        for ((owner, function), traits) in owners {
            if traits.one_parameter {
                put(
                    &mut out.by_owner,
                    owner.as_str(),
                    function.as_str(),
                    traits.managers,
                );
            }
        }
        out
    }
}

/// Вызов фабрики в теле процедуры. Пустое поле: голая форма, аргумент не литерал,
/// результат не присвоен.
#[derive(Clone)]
pub struct FactoryCall {
    pub qualifier: String,
    pub literal: String,
    pub variable: String,
}

pub fn factory_calls(tokens: &[Token]) -> Vec<FactoryCall> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        if is_factory(word(tokens, at)) && sym(tokens, at + 1, '(') {
            let qualified = at >= 2 && sym(tokens, at - 1, '.');
            let start = if qualified { at - 2 } else { at };
            let qualifier = if qualified { word(tokens, start) } else { "" };
            let literal = match tokens.get(at + 2) {
                Some(Token::Str(text)) => name_key(text.as_str()),
                _ => String::new(),
            };
            let assigned = start >= 2 && sym(tokens, start - 1, '=');
            let variable = if assigned {
                word(tokens, back(start, 2))
            } else {
                ""
            };
            out.push(FactoryCall {
                qualifier: qualifier.to_string(),
                literal,
                variable: variable.to_string(),
            });
        }
        at += 1;
    }
    out
}
