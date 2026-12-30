//! Обход вверх от изменённых процедур к точкам входа 1С: событиям форм, подпискам,
//! заданиям. Идёт по графу текущего индекса, а не снимка.

use std::collections::{BTreeSet, VecDeque};

use ci_base::index::Index;
use ci_base::segment::Names;
use ci_json::Json;

use crate::GitRepo;
use crate::answer::{Fields, number, put};
use crate::clock::Clock;
use crate::failure::LATE;
use crate::functions::EXAMPLES_SHOWN;

/// Больше узлов обход не посещает.
pub const NODE_CAP: usize = 500;
const MAX_DEPTH: usize = 6;
/// Сколько изменённых процедур служат началом обхода.
const START_CAP: usize = 100;
const SHOWN: usize = 50;

const NOTE: &str = "Граф содержит только прямые вызовы с подтверждённым адресом и \
     декларативные привязки платформы из индекса. Динамические вызовы (Выполнить, Вычислить, \
     вызов по имени из строки, ОбщийМодуль(\"…\") с вычисляемым именем) в нём не видны: \
     отсутствие пути не доказывает, что точка входа недостижима.";

/// Языки, у которых в оригинале есть обработчик. Привязки знает только `bsl`, но от
/// остальных обход начинается и сообщает, что они не поддерживаются.
const PROCESSED: [&str; 7] = [
    "bsl",
    "go",
    "java",
    "javascript",
    "python",
    "rust",
    "typescript",
];

/// Пределы обхода.
pub struct Limits {
    pub depth: usize,
    pub nodes: usize,
    pub clock: Clock,
}

/// Процедура, до которой дошёл обход.
struct Node {
    path: String,
    name: String,
    depth: usize,
    /// Изменённая процедура, от которой он начался: `путь::имя`.
    origin: String,
}

/// Состояние обхода.
struct Walk<'a> {
    target: &'a GitRepo<'a>,
    max_depth: usize,
    max_nodes: usize,
    clock: Clock,
    queue: VecDeque<Node>,
    visited: BTreeSet<(String, String, String)>,
    seen: BTreeSet<Vec<String>>,
    found: Vec<Json>,
    unconfirmed: usize,
    no_callers: Vec<String>,
    is_capped: bool,
    is_deep: bool,
}

fn unsupported(reason: &str) -> Json {
    let mut out: Fields = Vec::new();
    put(&mut out, "supported", Json::Bool(false));
    put(&mut out, "reason", Json::text(reason));
    put(&mut out, "note", Json::text(NOTE));
    Json::Object(out)
}

fn is_defined_in(index: &Index, path: &str, name: &str) -> bool {
    let file = match index.find(path) {
        Some(file) => file,
        None => return false,
    };
    for place in index.places(Names::Functions, name) {
        if place.file == file {
            return true;
        }
    }
    false
}

/// Относится ли привязка к процедуре модуля. У привязки формы путь ведёт к описанию
/// формы, а модуль лежит рядом с ним.
pub fn is_binding_of(binding: &Json, kind: &str, module: &str) -> bool {
    let path = match binding.get("path").and_then(|path: &Json| path.as_str()) {
        Some(path) => path,
        None => return false,
    };
    if path == module {
        return true;
    }
    if kind != "form_binding" {
        return false;
    }
    if let Some(folder) = path.strip_suffix("/Form.xml") {
        return module.strip_suffix("/Form/Module.bsl") == Some(folder);
    }
    match path.strip_suffix("/Form.form") {
        Some(folder) => module.strip_suffix("/Module.bsl") == Some(folder),
        None => false,
    }
}

/// Лежит ли в файле `module` обработчик, имя которого код отдаёт платформе строкой.
fn is_handler_in(binding: &Json, module: &str) -> bool {
    match binding.get("definition") {
        Some(Json::String(definition)) => definition == module,
        _ => false,
    }
}

impl Walk<'_> {
    /// Ставит процедуру в очередь. Ложь — предел узлов исчерпан.
    fn add(&mut self, node: Node) -> bool {
        let key = (
            node.path.clone(),
            node.name.to_lowercase(),
            node.origin.clone(),
        );
        if self.visited.contains(&key) {
            return true;
        }
        if self.visited.len() == self.max_nodes {
            self.is_capped = true;
            return false;
        }
        self.visited.insert(key);
        self.queue.push_back(node);
        true
    }

    /// Записывает точки входа процедуры. Истина — хотя бы одна подтверждена.
    fn take_bindings(&mut self, node: &Node) -> bool {
        let index = self.target.index;
        let (path, name) = (node.path.as_str(), node.name.as_str());
        let mut bindings = self.target.bindings.declarative_callers(index, name);
        bindings.extend(self.target.bindings.indexed_entry_points(index, path, name));
        let mut is_confirmed = false;
        for binding in bindings.iter() {
            let kind = match binding.get("kind") {
                Some(Json::String(kind)) => kind.as_str(),
                _ => "",
            };
            // Перехват расширением связывает две процедуры, платформа тут ни при чём.
            if kind.starts_with("extension_override") {
                continue;
            }
            // `path` здесь — файл, где обработчик назначают, а сам он в `definition`. Запись о другом
            // модуле и сводка «показано 20 из N» к этой процедуре не относятся, сомневаться не в чем.
            if kind == "callback_binding" && !is_handler_in(binding, path) {
                continue;
            }
            let count = index.places(Names::Functions, name).len();
            let is_only = kind == "subscription" && binding.get("path").is_none() && count == 1;
            let is_own = kind == "callback_binding" || is_binding_of(binding, kind, path);
            if !is_own && !is_only {
                self.unconfirmed += 1;
                continue;
            }
            is_confirmed = true;
            let caller = binding.get("caller").cloned().unwrap_or(Json::Null);
            let key = vec![
                node.origin.clone(),
                node.path.clone(),
                node.name.clone(),
                kind.to_string(),
                caller.to_text(),
            ];
            if self.seen.insert(key) {
                let mut out: Fields = Vec::new();
                put(&mut out, "changed", Json::text(node.origin.as_str()));
                put(&mut out, "name", Json::text(name));
                put(&mut out, "path", Json::text(path));
                put(&mut out, "kind", Json::text(kind));
                put(&mut out, "binding", caller);
                put(&mut out, "depth", number(node.depth));
                self.found.push(Json::Object(out));
            }
        }
        is_confirmed
    }

    fn run(&mut self) -> Result<(), String> {
        let index = self.target.index;
        while let Some(node) = self.queue.pop_front() {
            if self.clock.is_over() {
                return Err(LATE.to_string());
            }
            let is_confirmed = self.take_bindings(&node);
            let accept = |path: &str| path == node.path.as_str();
            let callers =
                self.target
                    .bindings
                    .resolved_callers(index, node.name.as_str(), &accept)?;
            if callers.is_empty() {
                if !is_confirmed {
                    self.no_callers
                        .push(format!("{}::{}", node.path, node.name));
                }
                continue;
            }
            if node.depth >= self.max_depth {
                self.is_deep = true;
                continue;
            }
            for place in callers.iter() {
                let file = &index.files[place.file];
                let calls = index.calls(place.file);
                let caller = match calls.get(place.item) {
                    Some(call) if !call.caller.is_empty() => call.caller,
                    _ => continue,
                };
                let next = Node {
                    path: file.path.clone(),
                    name: caller.to_string(),
                    depth: node.depth + 1,
                    origin: node.origin.clone(),
                };
                if !self.add(next) {
                    break;
                }
            }
        }
        Ok(())
    }
}

/// Раздел `entry_points` ответа. `starts` — изменённые процедуры: путь и имя.
pub fn section(
    target: &GitRepo,
    starts: &[(String, String)],
    limits: &Limits,
    files_truncated: bool,
) -> Json {
    if !PROCESSED.contains(&target.language) {
        return unsupported("обход к точкам входа доступен для репозиториев 1С (BSL)");
    }
    let mut walk = Walk {
        target,
        max_depth: ci_proved::bound_size(limits.depth, 0, MAX_DEPTH),
        max_nodes: ci_proved::bound_size(limits.nodes, 0, NODE_CAP),
        clock: limits.clock,
        queue: VecDeque::new(),
        visited: BTreeSet::new(),
        seen: BTreeSet::new(),
        found: Vec::new(),
        unconfirmed: 0,
        no_callers: Vec::new(),
        is_capped: false,
        is_deep: false,
    };
    let mut not_in_index = Vec::new();
    for (path, name) in starts.iter().take(START_CAP) {
        let origin = format!("{path}::{name}");
        if !is_defined_in(target.index, path.as_str(), name.as_str()) {
            not_in_index.push(Json::String(origin));
            continue;
        }
        if !walk.add(Node {
            path: path.clone(),
            name: name.clone(),
            depth: 0,
            origin,
        }) {
            break;
        }
    }
    if let Err(reason) = walk.run() {
        return unsupported(reason.as_str());
    }
    let starts_truncated = starts.len() > START_CAP;
    let incomplete = walk.is_capped
        || walk.is_deep
        || walk.unconfirmed > 0
        || starts_truncated
        || !not_in_index.is_empty()
        || files_truncated;
    let mut out: Fields = Vec::new();
    put(&mut out, "supported", Json::Bool(true));
    put(&mut out, "max_depth", number(walk.max_depth));
    put(&mut out, "nodes_visited", number(walk.visited.len()));
    put(&mut out, "max_nodes", number(walk.max_nodes));
    put(&mut out, "nodes_capped", Json::Bool(walk.is_capped));
    put(&mut out, "depth_exhausted", Json::Bool(walk.is_deep));
    put(&mut out, "starts_total", number(starts.len()));
    put(&mut out, "starts_truncated", Json::Bool(starts_truncated));
    put(&mut out, "incomplete", Json::Bool(incomplete));
    put(&mut out, "entry_points_total", number(walk.found.len()));
    put(
        &mut out,
        "entry_points_truncated",
        Json::Bool(walk.found.len() > SHOWN),
    );
    walk.found.truncate(SHOWN);
    put(&mut out, "entry_points", Json::Array(walk.found));
    put(&mut out, "unconfirmed_bindings", number(walk.unconfirmed));
    put(
        &mut out,
        "no_known_callers_total",
        number(walk.no_callers.len()),
    );
    let mut examples = Vec::new();
    for name in walk.no_callers.iter().take(EXAMPLES_SHOWN) {
        examples.push(Json::text(name.as_str()));
    }
    put(&mut out, "no_known_callers", Json::Array(examples));
    put(&mut out, "not_in_index", Json::Array(not_in_index));
    put(&mut out, "graph", Json::text("текущий индекс репозитория"));
    put(&mut out, "note", Json::text(NOTE));
    Json::Object(out)
}
