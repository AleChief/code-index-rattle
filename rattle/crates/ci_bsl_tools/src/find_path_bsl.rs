//! `find_path_bsl` — цепочка вызовов между двумя процедурами по графу вызовов.

use crate::BslRepo;
use crate::cap::wrap_with_meta;
use crate::externals::{FormerRef, former_external_ref};
use crate::get_data_links::clamped_size;
use crate::get_object_structure::failure;
use crate::json::{count, name_or_null, object, str_of, text};
use crate::names::by_bytes;
use crate::qualified_callers::{places_in_any_case, spellings};
use ci_base::segment::Names;
use ci_bsl_base::{Name, text_of};
use ci_bsl_store::Tables;
use ci_json::Json;
use ci_tools::Limits;
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

const TOOL: &str = "find_path_bsl";
const EXTENSION_OVERRIDE: &str = "extension_override";
/// Предел пройденных рёбер.
const NODE_CAP: usize = 40_000;
const TIME_BUDGET: Duration = Duration::from_secs(5);
/// Сколько одноимённых начал пробовать. Голые имена (исходные методы перехватов) места не
/// занимают.
const MAX_FROM_KEYS: usize = 5;

/// Есть ли конец пути среди определений и в графе.
struct Endpoint {
    definitions: usize,
    in_graph: bool,
}

impl Endpoint {
    fn found(&self) -> bool {
        self.definitions > 0 || self.in_graph
    }

    fn to_json(&self) -> Json {
        object(vec![
            ("defined", Json::Bool(self.definitions > 0)),
            ("definitions", count(self.definitions)),
            ("in_graph", Json::Bool(self.in_graph)),
        ])
    }
}

/// Равно ли имя `folded` без учёта регистра; `folded` уже строчными. Без новых строк: обход
/// проверяет так десятки тысяч рёбер.
fn is_same_name(name: &str, folded: &str) -> bool {
    let mut rest = folded.chars();
    for c in name.chars() {
        for low in c.to_lowercase() {
            if rest.next() != Some(low) {
                return false;
            }
        }
    }
    rest.next().is_none()
}

/// Число определений: у полного ключа — в его модуле, у имени — во всём репозитории. Регистр
/// имени не важен.
fn definitions(repo: &BslRepo, name: &str) -> usize {
    match name.split_once("::") {
        Some((path, procedure)) => {
            let folded = procedure.to_lowercase();
            let mut found = 0;
            if let Some(file) = repo.index.find(path) {
                for function in &repo.index.rows(file).functions {
                    if is_same_name(function.name.as_str(), folded.as_str()) {
                        found += 1;
                    }
                }
            }
            found
        }
        None => places_in_any_case(repo.index, Names::Functions, name).len(),
    }
}

/// Ключи графа, равные `name` без учёта регистра: точный первым, остальные по возрастанию.
/// Если есть точный полный ключ, других не ищем: путь файла у него один.
fn graph_keys(keys: &[&str], name: &str) -> Vec<String> {
    let folded = name.to_lowercase();
    let mut out: Vec<String> = Vec::new();
    if name.is_empty() {
        return out;
    }
    for key in keys {
        if *key == name && name.contains("::") {
            return vec![name.to_string()];
        }
        if is_same_name(key, folded.as_str()) {
            out.push(key.to_string());
        }
    }
    out.sort();
    out.dedup();
    out.sort_by_key(|key: &String| key != name);
    out
}

/// Ключи вызывающих в порядке таблицы графа, с повторами.
fn callers(data: &Tables) -> Vec<&str> {
    let mut out = Vec::with_capacity(data.call_graph().len());
    for edge in data.call_graph() {
        out.push(edge.caller_proc_key.as_str());
    }
    out
}

/// Ведёт ли ключ к цели: `folded` — её имя или ключ строчными, `suffix` — `::<имя>` как задано.
fn is_target(key: &Option<Name>, suffix: &str, folded: &str) -> bool {
    let key = match key {
        Some(key) => key.as_str(),
        None => return false,
    };
    if key.ends_with(suffix) || is_same_name(key, folded) {
        return true;
    }
    match key.rsplit_once("::") {
        Some((_, name)) => is_same_name(name, folded),
        None => false,
    }
}

fn has_suffix(key: &Option<Name>, suffix: &str) -> bool {
    match key {
        Some(key) => key.ends_with(suffix),
        None => false,
    }
}

/// Вызывают ли в коде такое имя, хотя определения у него нет: метод платформы или вызов,
/// адрес которого неизвестен.
fn is_called(repo: &BslRepo, name: &str) -> bool {
    let suffix = format!("::{name}");
    let written = spellings(repo.index, Names::Callees, name);
    for edge in repo.data.call_graph() {
        if edge.callee_proc_name == name || has_suffix(&edge.callee_proc_key, suffix.as_str()) {
            return true;
        }
        for spelling in &written {
            if edge.callee_proc_name == *spelling {
                return true;
            }
        }
    }
    false
}

/// Есть ли обработчик формы (`<владелец>::<форма>::<имя>`), подписки
/// (`CommonModule.<модуль>.<имя>`) или перехват под этим именем.
fn is_handler(repo: &BslRepo, name: &str) -> bool {
    let folded = name.to_lowercase();
    for edge in repo.data.call_graph() {
        let is_layer = match edge.call_type.as_str() {
            "form_event" | "subscription" | EXTENSION_OVERRIDE => true,
            _ => false,
        };
        if is_layer && is_same_name(edge.callee_proc_name.as_str(), folded.as_str()) {
            return true;
        }
    }
    false
}

fn check_target(repo: &BslRepo, name: &str) -> Endpoint {
    let definitions = definitions(repo, name);
    let mut keys = Vec::new();
    for edge in repo.data.call_graph() {
        if let Some(key) = text_of(&edge.callee_proc_key) {
            keys.push(key);
        }
    }
    let mut in_graph = !graph_keys(&keys, name).is_empty();
    if !in_graph && definitions == 0 {
        in_graph = !name.contains("::") && is_called(repo, name);
        if !in_graph && (name.contains('.') || name.contains(':')) {
            in_graph = is_handler(repo, name);
        }
    }
    Endpoint {
        definitions,
        in_graph,
    }
}

/// Добавить начало, если его ещё нет и процедур с событиями набрано не больше предела.
fn add_key(keys: &mut Vec<String>, key: String) {
    let mut taken = 0;
    for known in keys.iter() {
        if *known == key {
            return;
        }
        if known.contains("::") {
            taken += 1;
        }
    }
    if taken < MAX_FROM_KEYS || !key.contains("::") {
        keys.push(key);
    }
}

/// Процедуры и события, чьё имя отличается от `from` только регистром. Найденные по точному
/// имени (`keys`) остаются первыми.
fn add_callers_in_any_case(repo: &BslRepo, from: &str, known: &[&str], keys: &mut Vec<String>) {
    for key in graph_keys(known, from) {
        add_key(keys, key);
    }
    for name in spellings(repo.index, Names::Functions, from) {
        if name == from {
            continue;
        }
        let mut modules = 0;
        for at in repo.index.places(Names::Functions, name.as_str()) {
            let Some(file) = repo.index.files.get(at.file) else {
                continue;
            };
            let key = format!("{}::{name}", file.path);
            if modules >= MAX_FROM_KEYS || file.language != "bsl" {
                continue;
            }
            if !repo.data.edges_from(key.as_str()).is_empty() {
                add_key(keys, key);
                modules += 1;
            }
        }
    }
    if keys.iter().any(|key: &String| key.contains("::")) {
        return;
    }
    // Событие формы или подписки: таких ключей на порядок меньше, чем процедур.
    let suffix = format!("::{from}").to_lowercase();
    let mut events: Vec<&str> = Vec::new();
    for key in known {
        if (key.starts_with("form::") || key.starts_with("event::"))
            && key.to_lowercase().ends_with(suffix.as_str())
        {
            events.push(*key);
        }
    }
    events.sort_by(|a, b| by_bytes(a, b));
    events.dedup();
    for key in events {
        add_key(keys, key.to_string());
    }
}

/// Ключи начала: полный ключ как есть, а голое имя — ещё и первые его тёзки. Регистр имени не
/// важен.
fn from_keys(repo: &BslRepo, from: &str) -> Vec<String> {
    let known = callers(repo.data);
    let mut keys = vec![from.to_string()];
    if from.contains("::") {
        // Ключ формы внешней обработки до 1.28.0 начинался с имени объекта конфигурации.
        let mut more = match former_external_ref(repo.data, from) {
            Some(FormerRef::One(key)) => vec![key],
            Some(FormerRef::Several { names, .. }) => names,
            None => Vec::new(),
        };
        more.append(&mut graph_keys(&known, from));
        for key in more {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        return keys;
    }
    let suffix = format!("::{from}");
    let mut found: Vec<&str> = Vec::new();
    for key in &known {
        if key.ends_with(suffix.as_str()) {
            found.push(*key);
        }
    }
    found.sort_by(|a, b| by_bytes(a, b));
    found.dedup();
    found.truncate(MAX_FROM_KEYS);
    for key in found {
        keys.push(key.to_string());
    }
    add_callers_in_any_case(repo, from, &known, &mut keys);
    keys
}

/// Исходные методы перехватов: имя строчными → как записано. Перехват расширением записан
/// голым именем исходного метода, а в вызове оно бывает другим регистром.
fn overridden_names(data: &Tables) -> HashMap<String, Vec<&str>> {
    let mut out: HashMap<String, Vec<&str>> = HashMap::new();
    for edge in data.call_graph() {
        if edge.call_type == EXTENSION_OVERRIDE {
            let name = edge.caller_proc_key.as_str();
            let names = out.entry(name.to_lowercase()).or_insert_with(Vec::new);
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    out
}

/// Пройденное ребро: узел, от которого шли, строка графа и ребро, по которому пришли.
struct Step<'a> {
    from: &'a str,
    edge: usize,
    parent: Option<usize>,
}

struct Walk {
    /// Начальный ключ и рёбра найденного пути.
    found: Option<(String, Json)>,
    visited: usize,
    steps: usize,
    stopped_by_time: bool,
    capped: bool,
}

fn path_to(
    repo: &BslRepo,
    steps: &[Step<'_>],
    last: usize,
    max_depth: usize,
) -> Option<(String, Json)> {
    let mut path = Vec::new();
    let mut links: Vec<(String, String)> = Vec::new();
    let mut root = "";
    let mut current = Some(last);
    while let Some(at) = current {
        let edge = &repo.data.call_graph()[steps[at].edge];
        let from = steps[at].from;
        path.push(object(vec![
            ("caller", text(from)),
            ("callee", text(edge.callee_proc_name.as_str())),
            ("callee_key", name_or_null(&edge.callee_proc_key)),
            ("call_type", text(edge.call_type.as_str())),
        ]));
        let next = match &edge.callee_proc_key {
            Some(key) => key.as_str(),
            None => edge.callee_proc_name.as_str(),
        };
        links.push((from.to_string(), next.to_string()));
        root = from;
        current = steps[at].parent;
    }
    path.reverse();
    links.reverse();
    // Путь отдаётся, только если он годен: шаги идут друг за другом от начала, их не больше глубины.
    if !ci_tools::is_linked(&links, &root.to_string(), max_depth) {
        return None;
    }
    Some((root.to_string(), Json::Array(path)))
}

fn walk(repo: &BslRepo, keys: &[String], to: &str, max_depth: usize) -> Walk {
    let graph = repo.data.call_graph();
    let mut by_caller: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut at = 0;
    for edge in graph {
        by_caller
            .entry(edge.caller_proc_key.as_str())
            .or_insert_with(Vec::new)
            .push(at);
        at += 1;
    }
    let mut out = Walk {
        found: None,
        visited: 0,
        steps: 0,
        stopped_by_time: false,
        capped: false,
    };
    let suffix = format!("::{to}");
    let folded = to.to_lowercase();
    let overridden = overridden_names(repo.data);
    let mut steps: Vec<Step> = Vec::new();
    let mut visited: HashSet<&str> = HashSet::new();
    let mut queue: VecDeque<(&str, usize, Option<usize>)> = VecDeque::new();
    for key in keys {
        if visited.insert(key.as_str()) {
            queue.push_back((key.as_str(), 0, None));
        }
    }
    let started = Instant::now();
    'walk: while let Some((node, depth, parent)) = queue.pop_front() {
        if started.elapsed() > TIME_BUDGET {
            out.stopped_by_time = true;
            break;
        }
        if depth >= max_depth {
            continue;
        }
        let mut rows = by_caller.get(node).cloned().unwrap_or_default();
        if !node.contains("::") {
            if let Some(names) = overridden.get(node.to_lowercase().as_str()) {
                for name in names {
                    if *name != node {
                        let same = by_caller.get(name).cloned();
                        rows.append(&mut same.unwrap_or_default());
                    }
                }
            }
        }
        for row in rows {
            let edge = &graph[row];
            steps.push(Step {
                from: node,
                edge: row,
                parent,
            });
            let last = steps.len() - 1;
            if is_same_name(edge.callee_proc_name.as_str(), folded.as_str())
                || is_target(&edge.callee_proc_key, suffix.as_str(), folded.as_str())
            {
                out.found = path_to(repo, &steps, last, max_depth);
                break 'walk;
            }
            if steps.len() >= NODE_CAP {
                out.capped = true;
                break 'walk;
            }
            let next = match &edge.callee_proc_key {
                Some(key) => key.as_str(),
                None => edge.callee_proc_name.as_str(),
            };
            if visited.insert(next) {
                queue.push_back((next, depth + 1, Some(last)));
            }
        }
    }
    out.visited = visited.len();
    out.steps = steps.len();
    out
}

fn no_path_hint(walk: &Walk) -> &'static str {
    if walk.stopped_by_time {
        "Обход остановлен по времени — «пути нет» отсюда НЕ следует. \
         Уменьшите max_depth либо задайте более точный конец пути (полный ключ)."
    } else if walk.capped {
        "Обход остановлен на потолке узлов — «пути нет» отсюда НЕ следует. \
         Уменьшите max_depth либо задайте более точный конец пути."
    } else if walk.steps == 0 {
        "Процедура 'from' есть, но исходящих вызовов в графе у неё нет — \
         пути от неё нет ни при какой max_depth. Если имя неоднозначно, \
         задайте полный ключ '<путь>::<имя>'."
    } else {
        "Пути нет в пределах max_depth: увеличьте max_depth либо проверьте имя 'to'."
    }
}

/// Ответ, когда хотя бы один конец неизвестен: обход не выполняется.
fn unknown_end(from: &str, to: &str, max_depth: usize, start: &Endpoint, end: &Endpoint) -> Json {
    let mut unknown = Vec::new();
    if !start.found() {
        unknown.push(format!("'{from}'"));
    }
    if !end.found() {
        unknown.push(format!("'{to}'"));
    }
    let hint = format!(
        "{} нет ни среди определений процедур, ни в графе вызовов: путь не \
         найдётся ни при какой max_depth. Проверьте имя (search_terms или \
         find_symbol) либо задайте полный ключ '<путь>::<имя>'.",
        unknown.join(" и ")
    );
    object(vec![
        ("from", text(from)),
        ("to", text(to)),
        ("found", Json::Bool(false)),
        ("path", Json::Array(Vec::new())),
        ("max_depth", count(max_depth)),
        ("from_found", Json::Bool(start.found())),
        ("to_found", Json::Bool(end.found())),
        ("from_check", start.to_json()),
        ("to_check", end.to_json()),
        ("hint", Json::String(hint)),
    ])
}

pub fn run(repo: &BslRepo, args: &Json, limits: &Limits) -> Json {
    let from = match str_of(args, "from") {
        Some(from) => from,
        None => return failure("missing required parameter 'from' (string)"),
    };
    let to = match str_of(args, "to") {
        Some(to) => to,
        None => return failure("missing required parameter 'to' (string)"),
    };
    let max_depth = clamped_size(args, "max_depth", 3, 1, 10);
    let keys = from_keys(repo, from);
    let mut start = Endpoint {
        definitions: definitions(repo, from),
        in_graph: false,
    };
    for edge in repo.data.call_graph() {
        if keys.iter().any(|key| edge.caller_proc_key == *key) {
            start.in_graph = true;
            break;
        }
    }
    let end = check_target(repo, to);
    if !start.found() || !end.found() {
        return wrap_with_meta(
            TOOL,
            unknown_end(from, to, max_depth, &start, &end),
            Vec::new(),
            limits,
        );
    }
    let walk = walk(repo, &keys, to, max_depth);
    let hint = no_path_hint(&walk);
    let value = match walk.found {
        Some((key, path)) => object(vec![
            ("from", text(from)),
            ("from_key", Json::String(key)),
            ("to", text(to)),
            ("found", Json::Bool(true)),
            ("path", path),
            ("from_found", Json::Bool(true)),
            ("to_found", Json::Bool(true)),
        ]),
        None => object(vec![
            ("from", text(from)),
            ("to", text(to)),
            ("found", Json::Bool(false)),
            ("path", Json::Array(Vec::new())),
            ("max_depth", count(max_depth)),
            ("from_keys_tried", count(keys.len())),
            ("walk_stopped_by_time", Json::Bool(walk.stopped_by_time)),
            ("walk_nodes_capped", Json::Bool(walk.capped)),
            ("visited_nodes", count(walk.visited)),
            ("from_found", Json::Bool(true)),
            ("to_found", Json::Bool(true)),
            ("from_check", start.to_json()),
            ("to_check", end.to_json()),
            ("hint", text(hint)),
        ]),
    };
    wrap_with_meta(TOOL, value, Vec::new(), limits)
}
