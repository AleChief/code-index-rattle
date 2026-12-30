//! Вызовы через переменную, в которую модуль положен по имени, и справочник
//! процедур, где это встречается.

use crate::factories::{factory_calls, is_factory};
use crate::graph::{Edge, Methods, Module};
use crate::local_factories::{infer, local_names, possible_transfers, single_body, with_wrappers};
use crate::names::{lower, name_key};
use crate::receivers::{Context, RESULT_CALL_PREFIX, module_variables};
use crate::tokens::lex;
use crate::world::World;
use ci_base::index::{FileEntry, Index};
use ci_bsl_base::{DirectEdgeFile, ModuleVariableUser, Name};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Имя вызванной функции без приёмника.
fn method_of(callee: &str) -> &str {
    match callee.rsplit_once('.') {
        Some((_, method)) => method,
        None => callee,
    }
}

fn user(
    file: &Name,
    caller: &Name,
    qualifier: String,
    literal: &str,
    variable: &str,
) -> ModuleVariableUser {
    ModuleVariableUser {
        file: file.clone(),
        caller: caller.clone(),
        qualifier: Name::from(qualifier),
        literal: Name::from(literal),
        variable: Name::from(variable),
    }
}

/// Процедуры файла, которые зовут фабрику модулей: квалификатор, литерал и переменная.
/// Строка с `@` — процедура, которой такая переменная передаётся; `*` — вызов в теле
/// не найден. Порядок в оригинале случайный, здесь — по возрастанию.
pub fn module_variable_users(
    index: &Index,
    at: usize,
    direct: &[DirectEdgeFile],
) -> Vec<ModuleVariableUser> {
    let mut callers: BTreeSet<Name> = BTreeSet::new();
    for edge in direct {
        if is_factory(name_key(method_of(edge.callee.as_str())).as_str()) {
            callers.insert(edge.caller.clone());
        }
    }
    let mut out = Vec::new();
    if callers.is_empty() {
        return out;
    }
    let path = Name::from(index.files[at].path.as_str());
    let file = index.whole(at);
    let names = local_names(&file);
    for caller in callers {
        let mut found = false;
        for function in &file.parsed.functions {
            if caller != function.name.as_str() {
                continue;
            }
            let tokens = lex(function.body.as_str());
            let calls = factory_calls(&tokens);
            for (target, at) in possible_transfers(&tokens, &calls) {
                if let Some(Some(name)) = names.get(target.as_str()) {
                    let call = &calls[at];
                    let qualifier = format!("@{}", call.qualifier);
                    out.push(user(
                        &path,
                        &Name::from(name.as_str()),
                        qualifier,
                        &call.literal,
                        &call.variable,
                    ));
                }
            }
            for call in calls {
                found = true;
                out.push(user(
                    &path,
                    &caller,
                    call.qualifier,
                    &call.literal,
                    &call.variable,
                ));
            }
        }
        if !found {
            out.push(user(&path, &caller, "*".to_string(), "*", "*"));
        }
    }
    out.sort_by(|a, b| compare(a, b));
    out.dedup();
    out
}

fn compare(a: &ModuleVariableUser, b: &ModuleVariableUser) -> std::cmp::Ordering {
    a.caller
        .cmp(&b.caller)
        .then_with(|| a.qualifier.cmp(&b.qualifier))
        .then_with(|| a.literal.cmp(&b.literal))
        .then_with(|| a.variable.cmp(&b.variable))
}

/// `Переменная.Метод` или помеченный вызов результата `().….Метод`.
fn may_have_receiver(callee: &str) -> bool {
    match callee.strip_prefix(RESULT_CALL_PREFIX) {
        Some(call) => call.contains('.'),
        None => match callee.split_once('.') {
            Some((_, rest)) => !rest.contains('.'),
            None => false,
        },
    }
}

/// Номера рёбер без адреса, которые может разрешить переменная, по вызывающей процедуре:
/// метод экспортирует общий модуль, а в процедурах с фабрикой — и модуль менеджера. Тела
/// остальных читать незачем.
fn candidates(world: &World, users: &HashSet<&str>, edges: &[Edge]) -> BTreeMap<Name, Vec<usize>> {
    let mut found: BTreeMap<Name, Vec<usize>> = BTreeMap::new();
    let mut i = 0;
    while i < edges.len() {
        let edge = &edges[i];
        if edge.key.is_none() && may_have_receiver(edge.callee.as_str()) {
            let method = name_key(method_of(edge.callee.as_str()));
            let via_factory =
                edge.callee.starts_with(RESULT_CALL_PREFIX) || users.contains(edge.caller.as_str());
            if world.is_common_method(method.as_str())
                || (via_factory && world.is_manager_method(method.as_str()))
            {
                match found.get_mut(&edge.caller) {
                    Some(list) => list.push(i),
                    None => {
                        found.insert(edge.caller.clone(), vec![i]);
                    }
                }
            }
        }
        i += 1;
    }
    found
}

/// Дешёвый отбор: упомянута ли фабрика. Ищется `модуль`, а не `общиймодуль`: в NFD
/// буква `й` занимает две кодовые точки.
fn mentions_factory(body: &str) -> bool {
    let low = lower(body);
    low.contains("модуль") || low.contains("commonmodule")
}

/// Сколько сегментов пути называются `CommonModules`. Если их два, прямой вызов
/// считает модулем другой сегмент, и адрес был бы спорным.
pub fn is_nested(path: &str) -> bool {
    let mut count = 0;
    for part in path.split('/') {
        if part.eq_ignore_ascii_case("CommonModules") {
            count += 1;
        }
    }
    count > 1
}

/// Методы модуля с ключом `module`: ключ метода → адрес.
fn methods_of(world: &World, module: &str) -> HashMap<String, Option<String>> {
    let mut methods: HashMap<String, Option<String>> = HashMap::new();
    let files = match world.repository.modules.get(module) {
        Some(files) => files,
        None => return methods,
    };
    for file in files {
        if is_nested(world.path(*file)) {
            return methods;
        }
    }
    for file in files {
        let path = world.path(*file);
        for export in world.facts.exports_of(*file) {
            let key = name_key(export.name.as_str());
            let value = if methods.contains_key(key.as_str()) {
                None
            } else {
                Some(format!("{path}::{}", export.name))
            };
            methods.insert(key, value);
        }
    }
    methods
}

/// Контекст файла: фабрики самого модуля и его переменные. `None` — фабрик нет.
fn context_of(world: &World, module: &Module, entry: &FileEntry, is_bare: bool) -> Option<Context> {
    let repository = &world.repository;
    if repository.by_owner.is_empty() && repository.by_path.is_empty() && !is_bare {
        return None;
    }
    let mut module_vars = HashSet::new();
    for variable in &entry.parsed.variables {
        module_vars.insert(name_key(variable.name.as_str()));
    }
    let mut context = Context {
        qualifiers: repository.by_owner.clone(),
        bare: match repository.by_path.get(module.path) {
            Some(functions) => functions.clone(),
            None => HashMap::new(),
        },
        module_vars,
        globals: repository.globals.clone(),
    };
    if is_bare {
        context.bare = with_wrappers(entry, &context);
    }
    Some(context)
}

/// Адрес вызова через переменную с модулем или прямо через фабрику. Трогает только
/// рёбра без адреса.
pub fn resolve_module_variables(
    index: &Index,
    world: &World,
    module: &Module,
    methods: &mut Methods,
    edges: &mut [Edge],
) {
    let mut users: HashSet<&str> = HashSet::new();
    let mut transfers: HashSet<&str> = HashSet::new();
    let mut is_bare = false;
    for row in module.users {
        users.insert(row.caller.as_str());
        if row.qualifier.starts_with('@') {
            transfers.insert(row.caller.as_str());
        }
        is_bare = is_bare || row.qualifier.is_empty();
    }
    let callers = candidates(world, &users, edges);
    if callers.is_empty() {
        return;
    }
    let entry = index.whole(module.at);
    let mut context = None;
    for (caller, list) in callers {
        // Из двух процедур с одним именем (ветки `#Если`) вызывающую не выбрать.
        let body = match single_body(&entry, caller.as_str()) {
            Some(body) => body,
            None => continue,
        };
        let is_transfer = transfers.contains(caller.as_str());
        if !is_transfer && !mentions_factory(body) {
            continue;
        }
        if context.is_none() {
            context = context_of(world, module, &entry, is_bare);
        }
        let context = match &context {
            Some(context) => context,
            None => return,
        };
        let mut callees = Vec::new();
        for at in &list {
            callees.push(edges[*at].callee.to_string());
        }
        let tokens = lex(body);
        let mut variables = module_variables(&tokens, context, &HashSet::new(), &callees);
        if is_transfer {
            for (name, value) in infer(&entry, &tokens, context, &callees) {
                variables.insert(name, value);
            }
        }
        for at in list {
            if let Some(key) = address_by_variable(world, methods, &variables, &edges[at].callee) {
                edges[at].key = Some(key);
            }
        }
    }
}

/// Адрес вызова `callee`, если его приёмник — переменная с известным модулем.
fn address_by_variable(
    world: &World,
    methods: &mut Methods,
    variables: &HashMap<String, String>,
    callee: &str,
) -> Option<String> {
    let (receiver, method) = callee.rsplit_once('.')?;
    let value = if receiver.starts_with(RESULT_CALL_PREFIX) {
        variables.get(receiver)?
    } else {
        variables.get(name_key(receiver).as_str())?
    };
    let module = name_key(value.as_str());
    if !methods.contains_key(module.as_str()) {
        methods.insert(module.clone(), methods_of(world, module.as_str()));
    }
    methods
        .get(module.as_str())?
        .get(name_key(method).as_str())?
        .clone()
}
