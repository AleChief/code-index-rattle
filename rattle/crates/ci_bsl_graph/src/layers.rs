//! Слои графа, которых нет в коде: подписки на события, обработчики форм, перехваты
//! расширений.

use crate::facts::Facts;
use crate::graph::has_override;
use crate::names::name_key;
use ci_base::index::Index;
use ci_bsl_base::{CallGraphEdge, EventSubscription, MetadataForm, MetadataModule, Name};
use ci_json::Json;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Рёбра одного слоя; повтор пары «вызывающий, вызываемый» отбрасывается.
struct Layer {
    call_type: Name,
    rows: Vec<CallGraphEdge>,
    seen: HashSet<(String, String)>,
}

impl Layer {
    fn new(call_type: &'static str) -> Layer {
        Layer {
            call_type: Name::from(call_type),
            rows: Vec::new(),
            seen: HashSet::new(),
        }
    }

    fn add(&mut self, caller: String, callee: String, key: Option<String>) {
        if self.seen.insert((caller.clone(), callee.clone())) {
            self.rows.push(CallGraphEdge {
                caller_proc_key: Name::from(caller),
                callee_proc_name: Name::from(callee),
                callee_proc_key: key.map(Name::from),
                call_type: self.call_type.clone(),
            });
        }
    }
}

fn has_procedure(facts: &Facts, file: usize, name: &str) -> bool {
    for procedure in facts.procedures_of(file) {
        if procedure.name == name {
            return true;
        }
    }
    false
}

/// Единственный адрес из набора.
fn single(keys: &BTreeSet<String>) -> Option<String> {
    if keys.len() == 1 {
        keys.first().cloned()
    } else {
        None
    }
}

/// Адреса процедур этих файлов по ключу имени: регистр имени обработчика не важен, в описании и
/// в модуле он бывает разным.
fn addresses(facts: &Facts, files: &[usize]) -> HashMap<String, BTreeSet<String>> {
    let mut found: HashMap<String, BTreeSet<String>> = HashMap::new();
    for file in files {
        for procedure in facts.procedures_of(*file) {
            let keys = found
                .entry(name_key(procedure.name.as_str()))
                .or_insert_with(BTreeSet::new);
            keys.insert(format!("{}::{}", facts.files[*file].path, procedure.name));
        }
    }
    found
}

/// Файлы модулей вида `module_type` по ключу имени объекта.
fn module_files(
    facts: &Facts,
    modules: &[MetadataModule],
    module_type: &str,
) -> HashMap<String, Vec<usize>> {
    let mut files: HashMap<String, Vec<usize>> = HashMap::new();
    for module in modules {
        if module.module_type != module_type {
            continue;
        }
        let file = match &module.code_path {
            Some(path) => match facts.find(path.as_str()) {
                Some(file) => file,
                None => continue,
            },
            None => continue,
        };
        let object = name_key(module.object_name.as_str());
        match files.get_mut(object.as_str()) {
            Some(list) if list.contains(&file) => {}
            Some(list) => list.push(file),
            None => {
                files.insert(object, vec![file]);
            }
        }
    }
    files
}

/// `CommonModule.Имя` в подписке — модуль `CommonModules.Имя`.
fn common_module_object(handler_module: &str) -> String {
    let name = match (handler_module.get(..13), handler_module.get(13..)) {
        (Some(head), Some(rest)) if head.eq_ignore_ascii_case("CommonModule.") => rest,
        _ => handler_module,
    };
    format!("CommonModules.{name}")
}

/// Рёбра всех слоёв. Стоят в графе перед прямыми вызовами.
pub fn edges(
    index: &Index,
    facts: &Facts,
    modules: &[MetadataModule],
    events: &[EventSubscription],
    forms: &[MetadataForm],
) -> Vec<CallGraphEdge> {
    let mut out = subscriptions(facts, modules, events);
    out.append(&mut form_events(facts, modules, forms));
    out.append(&mut extension_overrides(index, facts));
    out
}

/// Процедура `key` в модуле `files`. Если файл один, сначала берётся имя, записанное как в
/// подписке (`written`), а остальные написания — только когда такого нет.
fn subscribed(
    facts: &Facts,
    files: &[usize],
    key: &str,
    written: &BTreeSet<&str>,
) -> Option<String> {
    if let [file] = files {
        for name in written {
            if has_procedure(facts, *file, name) {
                return Some(format!("{}::{name}", facts.files[*file].path));
            }
        }
    }
    // Несколько процедур с этим именем — пустой адрес лучше ложного.
    single(addresses(facts, files).get(key)?)
}

/// `event::<событие>` → обработчик подписки.
fn subscriptions(
    facts: &Facts,
    modules: &[MetadataModule],
    subscriptions: &[EventSubscription],
) -> Vec<CallGraphEdge> {
    let files = module_files(facts, modules, "Module");
    // Как имя обработчика записано в подписках: модуль и ключ процедуры → написания.
    let mut written: BTreeMap<(String, String), BTreeSet<&str>> = BTreeMap::new();
    let place = |row: &EventSubscription| {
        let object = common_module_object(row.handler_module.as_str());
        (
            name_key(object.as_str()),
            name_key(row.handler_proc.as_str()),
        )
    };
    for row in subscriptions {
        if !row.handler_module.is_empty() && !row.handler_proc.is_empty() {
            let names = written.entry(place(row)).or_insert_with(BTreeSet::new);
            names.insert(row.handler_proc.as_str());
        }
    }
    let mut layer = Layer::new("subscription");
    for row in subscriptions {
        let place = place(row);
        let key = match (written.get(&place), files.get(place.0.as_str())) {
            _ if row.handler_module.is_empty() || row.handler_proc.is_empty() => continue,
            (Some(names), Some(list)) => subscribed(facts, list, place.1.as_str(), names),
            _ => None,
        };
        layer.add(
            format!("event::{}", row.event),
            format!("{}.{}", row.handler_module, row.handler_proc),
            key,
        );
    }
    layer.rows
}

fn text<'a>(value: &'a Json, field: &str) -> Option<&'a str> {
    match value.get(field) {
        Some(value) => value.as_str(),
        None => None,
    }
}

/// Описание формы 1C:EDT, если строка сделана по нему: события такой формы относятся
/// к модулю рядом с описанием.
fn edt_descriptor(source_paths_json: &str) -> Option<String> {
    if !source_paths_json
        .to_ascii_lowercase()
        .ends_with("/form.form\"]")
    {
        return None;
    }
    let paths = Json::parse(source_paths_json).ok()?;
    let first = paths.as_array()?.first()?.as_str()?.to_string();
    Some(first)
}

/// Модуль формы по пути её описания. У обычной формы это один файл.
fn module_of_descriptor(descriptor: &str) -> String {
    if descriptor.ends_with("/Form.bin") {
        return descriptor.to_string();
    }
    if let Some(dir) = descriptor.strip_suffix("Form.form") {
        return format!("{dir}Module.bsl");
    }
    let dir = match descriptor.strip_suffix("Form.xml") {
        Some(dir) => dir,
        None => descriptor,
    };
    format!("{dir}Form/Module.bsl")
}

/// Процедуры модуля формы по ключу имени.
#[derive(Default)]
struct ModuleNames {
    path: String,
    /// `None` — под этим ключом разные имена. Повтор с тем же написанием (ветки `#Если`)
    /// адреса не меняет.
    names: HashMap<String, Option<String>>,
}

impl ModuleNames {
    fn of(facts: &Facts, path: String) -> ModuleNames {
        let mut names: HashMap<String, Option<String>> = HashMap::new();
        for procedure in facts.procedures_in(path.as_str()) {
            let name = procedure.name.as_str();
            let known = names
                .entry(name_key(name))
                .or_insert_with(|| Some(name.to_string()));
            if known.as_deref() != Some(name) {
                *known = None;
            }
        }
        ModuleNames { path, names }
    }

    /// Адрес обработчика: единственная процедура с этим именем.
    fn address(&self, handler: &str) -> Option<String> {
        let name = self.names.get(name_key(handler).as_str())?.as_ref()?;
        Some(format!("{}::{name}", self.path))
    }
}

/// Имя объекта модуля формы в `metadata_modules`. `None` — оригинал модуль не найдёт: он
/// делит это имя обратно на владельца и форму по первому `.Form.`, а всё, что начинается с
/// `CommonForms.`, считает общей формой.
fn form_object(owner: &str, form: &str) -> Option<String> {
    let object = format!("{owner}.Form.{form}");
    if object.starts_with("CommonForms.") {
        return match owner.strip_prefix("CommonForms.") {
            Some(name) if name == form => Some(owner.to_string()),
            _ => None,
        };
    }
    if object.find(".Form.") == Some(owner.len()) {
        Some(object)
    } else {
        None
    }
}

/// `form::<владелец>::<форма>::<событие>` → обработчик в модуле формы.
fn form_events(
    facts: &Facts,
    modules: &[MetadataModule],
    forms: &[MetadataForm],
) -> Vec<CallGraphEdge> {
    let files = module_files(facts, modules, "FormModule");
    let mut layer = Layer::new("form_event");
    // Обработчики одной формы идут подряд и ведут в один модуль.
    let mut module = ModuleNames::default();
    for form in forms {
        let handlers = match &form.handlers_json {
            Some(json) => match Json::parse(json.as_str()) {
                Ok(handlers) => handlers,
                Err(_) => continue,
            },
            None => continue,
        };
        let handlers = match handlers.as_array() {
            Some(handlers) => handlers,
            None => continue,
        };
        let descriptor = edt_descriptor(form.source_paths_json.as_str());
        let owner = form.owner_full_name.as_str();
        let name = form.form_name.as_str();
        let list = match form_object(owner, name) {
            Some(object) => files.get(name_key(object.as_str()).as_str()),
            None => None,
        };
        let found = match list {
            Some(list) if !handlers.is_empty() => addresses(facts, list),
            _ => HashMap::new(),
        };
        for item in handlers {
            let event = text(item, "event").unwrap_or("");
            let handler = text(item, "handler").unwrap_or("");
            if event.is_empty() || handler.is_empty() {
                continue;
            }
            let mut caller = format!("form::{owner}::{name}::{event}");
            let source = match text(item, "source_path") {
                Some(path) => Some(path.to_string()),
                None => descriptor.clone(),
            };
            let key = match source {
                Some(path) => {
                    caller.push_str("::source=");
                    caller.push_str(path.as_str());
                    let path = module_of_descriptor(path.as_str());
                    if module.path != path {
                        module = ModuleNames::of(facts, path);
                    }
                    module.address(handler)
                }
                None => match found.get(name_key(handler).as_str()) {
                    Some(keys) => single(keys),
                    None => None,
                },
            };
            layer.add(caller, format!("{owner}::{name}::{handler}"), key);
        }
    }
    layer.rows
}

/// Перехваченный метод основы → перехватчик расширения.
fn extension_overrides(index: &Index, facts: &Facts) -> Vec<CallGraphEdge> {
    let mut files = Vec::new();
    let mut file = 0;
    while file < facts.files.len() {
        if has_override(facts.procedures_of(file)) {
            if let Some(at) = index.find(facts.files[file].path.as_str()) {
                files.push(at);
            }
        }
        file += 1;
    }
    // Одноимённые перехватчики разных расширений адреса не получают.
    let mut keys: HashMap<String, BTreeSet<String>> = HashMap::new();
    for at in &files {
        for function in &index.rows(*at).functions {
            if function.override_type.is_none() || function.name.is_empty() {
                continue;
            }
            let address = format!("{}::{}", index.files[*at].path, function.name);
            match keys.get_mut(function.name.as_str()) {
                Some(known) => {
                    known.insert(address);
                }
                None => {
                    let mut known = BTreeSet::new();
                    known.insert(address);
                    keys.insert(function.name.clone(), known);
                }
            }
        }
    }
    let mut layer = Layer::new("extension_override");
    for at in &files {
        for function in &index.rows(*at).functions {
            let target = match (&function.override_type, &function.override_target) {
                (Some(_), Some(target)) => target.clone(),
                _ => continue,
            };
            if target.is_empty() || function.name.is_empty() {
                continue;
            }
            let key = match keys.get(function.name.as_str()) {
                Some(known) => single(known),
                None => None,
            };
            layer.add(target, function.name.clone(), key);
        }
    }
    let mut rows = layer.rows;
    rows.sort_by(|a: &CallGraphEdge, b: &CallGraphEdge| {
        a.caller_proc_key
            .cmp(&b.caller_proc_key)
            .then_with(|| a.callee_proc_name.cmp(&b.callee_proc_name))
    });
    rows
}
