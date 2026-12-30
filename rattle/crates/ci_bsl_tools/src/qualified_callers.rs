//! Вызовы с квалификатором (`ОбщийМодуль.Метод`, `Справочники.X.Метод`,
//! `Переменная.Метод`): поиск по голому имени их не находит, а граф знает адрес.

use crate::BslRepo;
use crate::names::name_key;
use ci_base::index::{Index, Ref};
use ci_base::segment::Names;
use ci_bsl_base::{CallGraphEdge, ExportedProc, Name, text_of};
use ci_bsl_graph::meta_forms::collection_folder_pairs;
use std::collections::{BTreeSet, HashMap, HashSet};

/// Вызовы, записанные одинаково в одной процедуре.
struct Edge {
    /// `caller_proc_key` ребра.
    key: Name,
    file: usize,
    caller: String,
    callee: Name,
}

// ── Общие шаги ────────────────────────────────────────────────────────────

fn is_bsl(repo: &BslRepo, at: Ref) -> bool {
    repo.index.files[at.file].language == "bsl"
}

fn calls_to(repo: &BslRepo, callee: &str) -> Vec<Ref> {
    repo.index.places(Names::Callees, callee)
}

/// Имена, равные `name` без учёта регистра, без повторов по возрастанию.
pub fn spellings(index: &Index, kind: Names, name: &str) -> Vec<String> {
    let lower = name.to_lowercase();
    let mut out: Vec<String> = Vec::new();
    if name.is_empty() {
        return out;
    }
    for (found, _) in index.spellings(kind, name) {
        if found.to_lowercase() == lower {
            out.push(found);
        }
    }
    // Как у оригинала: точное написание первым.
    out.sort_by_key(|found| found != name);
    out
}

/// Записи с этим именем в любом регистре: встроенный язык его не различает. Порядок — по файлу.
pub fn places_in_any_case(index: &Index, kind: Names, name: &str) -> Vec<Ref> {
    let mut out = Vec::new();
    for spelling in spellings(index, kind, name) {
        out.append(&mut index.places(kind, spelling.as_str()));
    }
    out.sort();
    out
}

pub(crate) fn exported_spellings(repo: &BslRepo, name: &str) -> Vec<Name> {
    let mut out: Vec<Name> = Vec::new();
    if name.is_empty() {
        return out;
    }
    for export in repo.data.exports(name) {
        out.push(export.name);
    }
    out.sort();
    out.dedup();
    out.sort_by_key(|found| *found != name);
    out
}

/// Экспортные процедуры с этим именем в порядке таблицы.
pub(crate) fn exports_named(repo: &BslRepo, name: &str) -> Vec<ExportedProc> {
    let mut out = repo.data.exports(name);
    out.retain(|export| export.name == name);
    out
}

/// Прямые рёбра к определению `<путь>::<Имя>` в порядке таблицы. Рёбра без файла в
/// индексе не нужны: строк вызова за ними нет.
fn edges_to(repo: &BslRepo, key: &str) -> Vec<Edge> {
    let mut out = Vec::new();
    for edge in repo.data.edges_to(key) {
        if let Some((path, caller)) = edge.caller_proc_key.rsplit_once("::") {
            if let Some(file) = repo.index.find(path) {
                out.push(Edge {
                    key: edge.caller_proc_key.clone(),
                    file,
                    caller: caller.to_string(),
                    callee: edge.callee_proc_name.clone(),
                });
            }
        }
    }
    out
}

/// Прочитанные рёбра процедур: о соседних вызовах спрашивают одну и ту же.
#[derive(Default)]
struct Bound {
    key: String,
    edges: Vec<CallGraphEdge>,
}

/// Привязал ли граф этот вызов к какому-нибудь определению.
fn is_bound(repo: &BslRepo, last: &mut Bound, at: Ref) -> bool {
    let calls = repo.index.calls(at.file);
    let call = match calls.get(at.item) {
        Some(call) => call,
        None => return false,
    };
    let key = format!("{}::{}", repo.index.files[at.file].path, call.caller);
    if last.key != key {
        last.edges = repo.data.edges_from(key.as_str());
        last.key = key;
    }
    for edge in &last.edges {
        if edge.callee_proc_name == call.callee && edge.callee_proc_key.is_some() {
            return true;
        }
    }
    false
}

/// Собранные вызовы без повторов.
#[derive(Default)]
struct Found {
    calls: Vec<Ref>,
    seen: HashSet<(usize, usize)>,
}

impl Found {
    fn add(&mut self, at: Ref) {
        if self.seen.insert((at.file, at.item)) {
            self.calls.push(at);
        }
    }

    /// Строки вызовов, стоящие за рёбрами графа; `skip` — написания, уже взятые.
    ///
    /// Места вызовов одного написания берутся один раз, а у ребра просматриваются только те,
    /// что в его файле: у шаблонов типовой конфигурации мест тысячи.
    fn add_edges(&mut self, repo: &BslRepo, edges: &[Edge], skip: &BTreeSet<String>) {
        let mut by_name: HashMap<&str, Vec<Ref>> = HashMap::new();
        for edge in edges {
            if skip.contains(edge.callee.as_str()) {
                continue;
            }
            let callee = edge.callee.as_str();
            if !by_name.contains_key(callee) {
                by_name.insert(callee, calls_to(repo, callee));
            }
            let places = match by_name.get(callee) {
                Some(places) => places,
                None => continue,
            };
            let calls = repo.index.calls(edge.file);
            let mut at = places.partition_point(|place| place.file < edge.file);
            while at < places.len() && places[at].file == edge.file {
                if let Some(call) = calls.get(places[at].item) {
                    if call.caller == edge.caller {
                        self.add(places[at]);
                    }
                }
                at += 1;
            }
        }
    }
}

/// Как в коде записан вызов этих объявлений: `Модуль.Метод` у общего модуля,
/// `Коллекция.Объект.Метод` на обоих языках у модуля менеджера.
fn call_spellings(repo: &BslRepo, exports: &[ExportedProc], name: &str) -> BTreeSet<String> {
    let mut wanted: BTreeSet<String> = BTreeSet::new();
    let pairs = collection_folder_pairs();
    for export in exports {
        let owner = match &export.owner {
            Some(owner) => owner,
            None => continue,
        };
        if export.kind == "common" {
            wanted.insert(format!("{owner}.{name}"));
        } else if export.kind == "manager" {
            for (collection, folder) in &pairs {
                if text_of(&export.folder) == Some(*folder) {
                    wanted.insert(format!("{collection}.{owner}.{name}"));
                }
            }
        }
    }
    let mut out = BTreeSet::new();
    for spelling in &wanted {
        for found in spellings(repo.index, Names::Callees, spelling.as_str()) {
            out.insert(found);
        }
    }
    out
}

// ── Вызывающие ────────────────────────────────────────────────────────────

/// Вызовы процедуры `name`, записанные с квалификатором.
pub fn qualified_callers(repo: &BslRepo, name: &str) -> Vec<Ref> {
    let mut out = Vec::new();
    // Имя с точкой — уже квалификатор.
    if name.is_empty() || name.contains('.') {
        return out;
    }
    for spelling in exported_spellings(repo, name) {
        let mut found = Found::default();
        let exports = exports_named(repo, spelling.as_str());
        let written = call_spellings(repo, &exports, spelling.as_str());
        for callee in &written {
            for at in calls_to(repo, callee.as_str()) {
                if is_bsl(repo, at) {
                    found.add(at);
                }
            }
        }
        // Вызовы через переменную: адрес им проставил граф.
        let mut keys: BTreeSet<String> = BTreeSet::new();
        for export in &exports {
            keys.insert(format!("{}::{}", export.path, export.name));
        }
        let mut edges = Vec::new();
        for key in &keys {
            for edge in edges_to(repo, key.as_str()) {
                if edge.callee.contains('.') {
                    edges.push(edge);
                }
            }
        }
        found.add_edges(repo, &edges, &written);
        out.append(&mut found.calls);
    }
    out
}

/// Есть ли среди `others` такое же объявление: тот же вид, папка и владелец.
fn has_namesake(export: &ExportedProc, others: &[ExportedProc]) -> bool {
    let owner_key = |export: &ExportedProc| match &export.owner {
        Some(owner) => Some(name_key(owner.as_str())),
        None => None,
    };
    let owner = owner_key(export);
    for other in others {
        if other.kind == export.kind && other.folder == export.folder && owner_key(other) == owner {
            return true;
        }
    }
    false
}

/// Вызовы процедуры `name` из файла `path`: по голому имени в этом же файле и рёбра
/// графа с этим адресом. Метод, который экспортирует и копия модуля в расширении, адреса
/// не имеет — тогда добавляются вызовы без адреса, записанные как `Модуль.Метод`.
pub fn callers_of_definition(repo: &BslRepo, name: &str, path: &str) -> Vec<Ref> {
    let mut found = Found::default();
    let file = match repo.index.find(path) {
        Some(file) => file,
        None => return found.calls,
    };
    let calls = repo.index.calls(file);
    let mut item = 0;
    while let Some(call) = calls.get(item) {
        if call.callee == name {
            found.add(Ref { file, item });
        }
        item += 1;
    }
    let mut edges = edges_to(repo, format!("{path}::{name}").as_str());
    edges.retain(|edge: &Edge| edge.callee != name || edge.file != file);
    found.add_edges(repo, &edges, &BTreeSet::new());

    let mut exports: Vec<ExportedProc> = Vec::new();
    let mut others: Vec<ExportedProc> = Vec::new();
    for export in exports_named(repo, name) {
        if export.path == path {
            exports.push(export);
        } else {
            others.push(export);
        }
    }
    exports.retain(|export| has_namesake(export, &others));
    if exports.is_empty() {
        return found.calls;
    }
    let mut last = Bound::default();
    for callee in call_spellings(repo, &exports, name) {
        for at in calls_to(repo, callee.as_str()) {
            if is_bsl(repo, at) && !is_bound(repo, &mut last, at) {
                found.add(at);
            }
        }
    }
    found.calls
}

/// Прямые вызовы, привязанные к определениям имени в файлах, которые принял
/// `accept_path`.
pub fn resolved_callers(
    repo: &BslRepo,
    name: &str,
    accept_path: &dyn Fn(&str) -> bool,
) -> Vec<Ref> {
    let index = repo.index;
    let mut edges: Vec<Edge> = Vec::new();
    // Вызовы, которые записаны в другом регистре и адреса не получили: файл и имена.
    let mut unbound: Vec<(usize, String, String)> = Vec::new();
    let mut known = Bound::default();
    for spelling in spellings(index, Names::Functions, name) {
        let exports = exports_named(repo, spelling.as_str());
        let mut last = usize::MAX;
        for definition in index.places(Names::Functions, spelling.as_str()) {
            let file = &index.files[definition.file];
            if definition.file == last || file.language != "bsl" {
                continue;
            }
            last = definition.file;
            if !accept_path(file.path.as_str()) {
                continue;
            }
            let mut bound = edges_to(repo, format!("{}::{spelling}", file.path).as_str());
            bound.sort_by(|a, b| a.key.cmp(&b.key).then(a.callee.cmp(&b.callee)));
            edges.append(&mut bound);
            let mut written = vec![(spelling.clone(), true)];
            for export in &exports {
                if let (Some(owner), "common") = (&export.owner, export.kind.as_str()) {
                    if export.path == file.path {
                        written.push((format!("{owner}.{spelling}"), false));
                    }
                }
            }
            for (exact, is_local) in &written {
                for callee in spellings(index, Names::Callees, exact.as_str()) {
                    if callee == *exact {
                        continue;
                    }
                    for at in calls_to(repo, callee.as_str()) {
                        if !is_bsl(repo, at)
                            || (*is_local && at.file != definition.file)
                            || is_bound(repo, &mut known, at)
                        {
                            continue;
                        }
                        if let Some(call) = index.calls(at.file).get(at.item) {
                            unbound.push((at.file, call.caller.to_string(), callee.clone()));
                        }
                    }
                }
            }
        }
    }
    let mut found = Found::default();
    found.add_edges(repo, &edges, &BTreeSet::new());
    let mut edges = Vec::new();
    for (file, caller, callee) in unbound {
        edges.push(Edge {
            key: Name::default(),
            file,
            caller,
            callee: Name::from(callee),
        });
    }
    found.add_edges(repo, &edges, &BTreeSet::new());
    found.calls
}

/// Определения вызовов процедуры `caller` из файла `caller_path`: вызов, как он записан,
/// → файл и имя.
pub fn bound_callees(
    repo: &BslRepo,
    caller_path: &str,
    caller: &str,
) -> HashMap<String, (String, String)> {
    let mut out = HashMap::new();
    let key = format!("{caller_path}::{caller}");
    for edge in repo.data.edges_from(key.as_str()) {
        if let Some(callee) = &edge.callee_proc_key {
            // Разделитель может встретиться и в самом пути.
            if let Some((path, name)) = callee.rsplit_once("::") {
                let address = (path.to_string(), name.to_string());
                out.insert(edge.callee_proc_name.to_string(), address);
            }
        }
    }
    out
}

/// Процедуры (файл, имя), вызовы которых граф привязал к определениям `name`, — те же рёбра,
/// что отдаёт `bound_callees`, только с другого конца.
pub fn addressed_callers(repo: &BslRepo, name: &str) -> Vec<(String, String)> {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    for at in places_in_any_case(repo.index, Names::Functions, name) {
        let Some(file) = repo.index.files.get(at.file) else {
            continue;
        };
        let Some(function) = repo.index.function(at) else {
            continue;
        };
        let address = format!("{}::{}", file.path, function.name);
        for edge in repo.data.edges_to(address.as_str()) {
            let key = edge.caller_proc_key.to_string();
            if let Some((path, caller)) = key.rsplit_once("::")
                && !seen.contains(&key)
            {
                out.push((path.to_string(), caller.to_string()));
                seen.insert(key);
            }
        }
    }
    out
}
