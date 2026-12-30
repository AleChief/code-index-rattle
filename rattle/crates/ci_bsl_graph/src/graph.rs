//! Граф вызовов процедур: слои подписок, форм и расширений и прямые вызовы.
//!
//! Адрес процедуры — `<путь>::<имя>`. Правила идут от точных к приблизительным, каждое
//! трогает только рёбра без адреса; неоднозначный вызов остаётся без него.

use crate::forms::{
    form_owner_object_module_candidates, is_form_module_path, is_ordinary_form_module,
};
use crate::module_variables::resolve_module_variables;
use crate::names::{lower, name_key};
use crate::receivers::RESULT_CALL_PREFIX;
use crate::world::World;
use ci_base::form_bin::is_bsl_module;
use ci_base::index::Index;
use ci_base::rows::Function;
use ci_bsl_base::{
    CallGraphEdge, DirectEdgeFile, ExportedProc, ModuleVariableUser, Name, Pool, Procedure,
};
use std::collections::{HashMap, HashSet};

/// Прямой вызов.
pub struct Edge {
    pub caller: Name,
    pub callee: Name,
    pub key: Option<String>,
}

/// Методы модулей по ключу модуля: ключ метода → адрес; `None` — метод экспортируют
/// несколько одноимённых модулей.
pub type Methods = HashMap<String, HashMap<String, Option<String>>>;

/// Файл, вызовы которого связываются. Кроме `World`, его рёбра зависят только от него самого.
pub struct Module<'a> {
    /// Номер в `Facts`.
    pub file: usize,
    /// Номер в индексе.
    pub at: usize,
    pub path: &'a str,
    pub users: &'a [ModuleVariableUser],
}

/// Связывает вызовы одного файла за другим.
pub struct Linker<'a> {
    index: &'a Index,
    world: &'a World<'a>,
    /// Уже собранные методы: к одним модулям обращаются из многих файлов.
    methods: Methods,
    pool: Pool,
}

impl<'a> Linker<'a> {
    pub fn new(index: &'a Index, world: &'a World<'a>) -> Linker<'a> {
        Linker {
            index,
            world,
            methods: HashMap::new(),
            pool: Pool::default(),
        }
    }

    /// Строки графа файла `file` по возрастанию вызывающей и вызываемой процедуры.
    /// `direct` и `users` — строки этого файла.
    pub fn link(
        &mut self,
        file: usize,
        direct: &[DirectEdgeFile],
        users: &[ModuleVariableUser],
    ) -> Vec<CallGraphEdge> {
        let world = self.world;
        let path = world.path(file);
        let at = match self.index.find(path) {
            Some(at) if !direct.is_empty() => at,
            _ => return Vec::new(),
        };
        let module = Module {
            file,
            at,
            path,
            users,
        };
        let mut edges = Vec::with_capacity(direct.len());
        for call in direct {
            edges.push(Edge {
                caller: call.caller.clone(),
                callee: call.callee.clone(),
                key: None,
            });
        }
        resolve_local(world, &module, &mut edges);
        for edge in &mut edges {
            if edge.key.is_none() {
                edge.key = world.qualified(edge.callee.as_str());
            }
        }
        resolve_own_module(self.index, world, &module, &mut edges);
        // До форм: иначе вызов через переменную привязался бы к модулю объекта формы.
        resolve_module_variables(self.index, world, &module, &mut self.methods, &mut edges);
        resolve_form_owner(self.index, world, &module, &mut edges);
        for edge in &mut edges {
            if edge.key.is_none() {
                edge.key = world.procedure(lower(edge.callee.as_str()).as_str());
            }
        }
        let mut rows = self.rows(path, edges);
        resolve_proceed_calls(self.index, world, &module, &mut rows);
        rows
    }

    /// Строки графа без вызовов, у которых в коде конфигурации нет цели.
    fn rows(&mut self, path: &str, edges: Vec<Edge>) -> Vec<CallGraphEdge> {
        let is_bsl = is_bsl_module(path);
        let mut out: Vec<CallGraphEdge> = Vec::with_capacity(edges.len());
        for edge in edges {
            let callee = edge.callee.as_str();
            let is_platform = edge.key.is_none() && self.world.is_platform(callee);
            if edge.key.is_none() && !is_platform && self.world.is_ballast(callee, is_bsl) {
                continue;
            }
            out.push(CallGraphEdge {
                caller_proc_key: self.pool.take(format!("{path}::{}", edge.caller).as_str()),
                callee_proc_name: edge.callee,
                callee_proc_key: self.pool.maybe(edge.key.as_deref()),
                call_type: self
                    .pool
                    .take(if is_platform { "platform" } else { "direct" }),
            });
        }
        out
    }
}

/// Имена процедур: в нижнем регистре → в исходном написании.
fn names_of(procedures: &[Procedure]) -> HashMap<String, &str> {
    let mut names: HashMap<String, &str> = HashMap::new();
    for procedure in procedures {
        let name = procedure.name.as_str();
        let key = lower(name);
        // При написаниях, различных регистром, оригинал берёт меньшее.
        let is_better = match names.get(key.as_str()) {
            Some(known) => name < *known,
            None => true,
        };
        if is_better {
            names.insert(key, name);
        }
    }
    names
}

/// Вызов по голому имени: процедура своего модуля, модуля основы для расширения,
/// затем единственная экспортная во всей конфигурации.
fn resolve_local(world: &World, module: &Module, edges: &mut [Edge]) {
    let own = names_of(world.facts.procedures_of(module.file));
    let base_path = world.map.base_module_path(world.modules, module.path);
    let base = match &base_path {
        Some(path) => names_of(world.facts.procedures_in(path.as_str())),
        None => HashMap::new(),
    };
    for edge in edges {
        if edge.callee.contains('.') {
            continue;
        }
        let key = lower(edge.callee.as_str());
        if let Some(name) = own.get(key.as_str()) {
            edge.key = Some(format!("{}::{name}", module.path));
        } else if let (Some(name), Some(path)) = (base.get(key.as_str()), &base_path) {
            edge.key = Some(format!("{path}::{name}"));
        } else {
            edge.key = world.exported(key.as_str());
        }
    }
}

/// Экспортные процедуры модуля: в нижнем регистре → в исходном написании. Из написаний,
/// различных регистром, берётся меньшее.
fn exports_in(exports: &[ExportedProc]) -> HashMap<String, &str> {
    let mut names: HashMap<String, &str> = HashMap::new();
    for export in exports {
        let name = export.name.as_str();
        let key = lower(name);
        let is_better = match names.get(key.as_str()) {
            Some(known) => name < *known,
            None => true,
        };
        if is_better {
            names.insert(key, name);
        }
    }
    names
}

/// Указывает ли приёмник вызова на сам модуль `path`. `ЭтаФорма` вне модуля формы — обычное
/// имя параметра. В обычной форме `ЭтотОбъект` — объект, а не форма: такой вызов остаётся
/// правилу о модуле объекта формы.
fn is_own_module(index: &Index, path: &str, receiver: &str) -> bool {
    match lower(receiver).as_str() {
        "этотобъект" | "thisobject" => !is_ordinary_form_module(index, path),
        "этаформа" | "thisform" => {
            is_form_module_path(path) || path.ends_with("/Form.obj.bsl")
        }
        _ => false,
    }
}

/// `ЭтотОбъект.Метод` и `ЭтаФорма.Метод`: экспортный метод своего модуля.
fn resolve_own_module(index: &Index, world: &World, module: &Module, edges: &mut [Edge]) {
    let mut methods: Option<HashMap<String, &str>> = None;
    for edge in edges {
        if edge.key.is_some() {
            continue;
        }
        let (receiver, method) = match edge.callee.split_once('.') {
            Some((receiver, method)) if !method.contains('.') => (receiver, method),
            _ => continue,
        };
        if !is_own_module(index, module.path, receiver) {
            continue;
        }
        if methods.is_none() {
            methods = Some(exports_in(world.facts.exports_of(module.file)));
        }
        if let Some(methods) = &methods {
            if let Some(name) = methods.get(lower(method).as_str()) {
                edge.key = Some(format!("{}::{name}", module.path));
            }
        }
    }
}

/// Процедура с директивой `&НаКлиенте`: модуль объекта из неё недоступен. Директиву
/// разборщик кладёт в `docstring`.
fn is_client(docstring: &Option<String>) -> bool {
    match docstring {
        Some(text) => {
            let text = format!(" {} ", lower(text.as_str()));
            text.contains(" &наклиенте ") || text.contains(" &atclient ")
        }
        None => false,
    }
}

/// `Переменная.Метод` в модуле формы, если метод экспортирует модуль объекта формы.
fn resolve_form_owner(index: &Index, world: &World, module: &Module, edges: &mut [Edge]) {
    let mut object = String::new();
    let mut methods: HashMap<String, &str> = HashMap::new();
    for path in form_owner_object_module_candidates(module.path) {
        if let Some(file) = world.facts.find(path.as_str()) {
            methods = exports_in(world.facts.exports_of(file));
        }
        if !methods.is_empty() {
            object = path;
            break;
        }
    }
    if methods.is_empty() {
        return;
    }
    let mut clients: HashSet<String> = HashSet::new();
    for function in &index.rows(module.at).functions {
        if is_client(&function.docstring) {
            clients.insert(function.name.clone());
        }
    }
    for edge in edges {
        if edge.key.is_some()
            || edge.callee.starts_with(RESULT_CALL_PREFIX)
            || clients.contains(edge.caller.as_str())
        {
            continue;
        }
        if let Some((first, method)) = edge.callee.split_once('.') {
            if let Some(name) = methods.get(lower(method).as_str()) {
                if !world.is_module(first) {
                    edge.key = Some(format!("{object}::{name}"));
                }
            }
        }
    }
}

/// `ПродолжитьВызов` в любом регистре.
fn is_proceed_call(name: &str) -> bool {
    match name_key(name).as_str() {
        "продолжитьвызов" | "proceedwithcall" => true,
        _ => false,
    }
}

/// `ПродолжитьВызов` в перехватчике `&Вместо` ведёт в исходный метод основы.
fn resolve_proceed_calls(
    index: &Index,
    world: &World,
    module: &Module,
    rows: &mut [CallGraphEdge],
) {
    // Перехватчики есть только в расширениях: записи остальных файлов читать незачем.
    if !has_override(world.facts.procedures_of(module.file)) {
        return;
    }
    let functions = index.rows(module.at);
    let targets = overridden_targets(&functions.functions);
    let mut done: HashSet<&str> = HashSet::new();
    for function in &functions.functions {
        if !is_around(&function.override_type) || !done.insert(function.name.as_str()) {
            continue;
        }
        let caller = Name::from(format!("{}::{}", module.path, function.name));
        let mut at = rows.partition_point(|row: &CallGraphEdge| row.caller_proc_key < caller);
        // Цель ищется, только если вызов есть.
        let mut key: Option<Option<String>> = None;
        while at < rows.len() && rows[at].caller_proc_key == caller {
            let row = &mut rows[at];
            at += 1;
            if row.call_type != "direct" || !is_proceed_call(row.callee_proc_name.as_str()) {
                continue;
            }
            let origin = match &key {
                Some(known) => known.clone(),
                None => {
                    let found = match targets.get(function.name.as_str()) {
                        Some(Some(target)) => world.origin(module.path, target.as_str()),
                        _ => None,
                    };
                    key = Some(found.clone());
                    found
                }
            };
            // Адрес процедуры, которая сама так называется, поставили другие правила.
            if origin.is_some() || !is_proceed_address(&row.callee_proc_key) {
                row.callee_proc_key = origin.map(Name::from);
            }
        }
    }
}

/// Есть ли среди процедур перехватчики.
pub fn has_override(procedures: &[Procedure]) -> bool {
    for procedure in procedures {
        if procedure.is_override {
            return true;
        }
    }
    false
}

fn is_around(override_type: &Option<String>) -> bool {
    match override_type {
        Some(kind) => kind == "Вместо",
        None => false,
    }
}

fn is_proceed_address(key: &Option<Name>) -> bool {
    match key {
        Some(key) => match key.rsplit_once("::") {
            Some((_, name)) => is_proceed_call(name),
            None => false,
        },
        None => false,
    }
}

/// Ключи исходных методов по именам перехватчиков. У процедур с одним именем (ветки `#Если`)
/// все должны быть перехватчиками `&Вместо` одного метода, иначе цели нет.
fn overridden_targets(functions: &[Function]) -> HashMap<&str, Option<String>> {
    let mut out: HashMap<&str, Option<String>> = HashMap::new();
    for function in functions {
        let target = match &function.override_target {
            Some(target) if is_around(&function.override_type) => Some(name_key(target.as_str())),
            _ => None,
        };
        match out.get_mut(function.name.as_str()) {
            Some(known) => {
                if *known != target {
                    *known = None;
                }
            }
            None => {
                out.insert(function.name.as_str(), target);
            }
        }
    }
    out
}
