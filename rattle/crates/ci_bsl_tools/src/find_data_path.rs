//! `find_data_path` — кратчайшая цепочка ссылок между двумя объектами.

use crate::BslRepo;
use crate::cap::{next_call_hint, wrap_with_meta};
use crate::common::{flag, resolve_object, similar_object_names};
use crate::externals::{
    canonical_object_name, external_namesakes, note_namesakes, resolve_object_or_external,
};
use crate::get_data_links::{clamped_size, links_by_end};
use crate::get_object_structure::failure;
use crate::json::{count, object, remove, set, str_of, text, texts};
use crate::names::{name_key, normalize_object_ref};
use ci_bsl_store::Tables;
use ci_json::Json;
use ci_tools::Limits;
use std::collections::{HashMap, HashSet, VecDeque};

const TOOL: &str = "find_data_path";
const DEFAULT_DEPTH: i64 = 4;
const MAX_DEPTH: usize = 8;
const TYPE_KIND: &str = "DefinedType.";
const TYPE_CONTENT: &str = "defined_type_content";

/// Имя определяемого типа, со звёздочкой или без; регистр вида не важен.
fn is_defined_type(name: &str) -> bool {
    let name = name.strip_prefix('*').unwrap_or(name).as_bytes();
    name.len() >= TYPE_KIND.len()
        && name[..TYPE_KIND.len()].eq_ignore_ascii_case(TYPE_KIND.as_bytes())
}

/// Обобщённый узел графа: `*AnyRef`, `*Multiple`, `*CatalogRef` и подобные.
fn is_generic_node(name: &str) -> bool {
    match name {
        "*AnyRef"
        | "*Multiple"
        | "*AnyIBRef"
        | "*CatalogRef"
        | "*DocumentRef"
        | "*EnumRef"
        | "*ChartOfCharacteristicTypesRef"
        | "*ChartOfAccountsRef"
        | "*ChartOfCalculationTypesRef"
        | "*BusinessProcessRef"
        | "*BusinessProcessRoutePointRef"
        | "*TaskRef"
        | "*ExchangePlanRef" => true,
        _ => false,
    }
}

/// `*DefinedType.X` → `DefinedType.X`: у реквизита узел со звёздочкой, а состав
/// типа записан рёбрами от узла без неё.
fn node_key(name: &str) -> &str {
    match name.strip_prefix('*') {
        Some(rest) if is_defined_type(rest) => rest,
        _ => name,
    }
}

fn is_starred_type(name: &str) -> bool {
    node_key(name).len() != name.len()
}

struct Request {
    from: String,
    to: String,
    from_key: String,
    /// Остальные внешние обработки с именем `from`: обход идёт и от них.
    namesakes: Vec<String>,
    to_key: String,
    max_depth: usize,
    through_types: bool,
}

/// Ход обхода: посещённые узлы, ребро прихода и встреченные определяемые типы.
struct Search<'a> {
    data: &'a Tables,
    links: HashMap<&'a str, Vec<usize>>,
    visited: HashSet<&'a str>,
    parent: HashMap<&'a str, usize>,
    reached: bool,
    depth_exhausted: bool,
    checked_types: HashSet<String>,
    /// Тип и длина пути через него до объекта состава, в порядке обхода.
    met_types: Vec<(String, usize)>,
    /// Длина пути до цели, если цель — сам тип.
    to_type_len: Option<usize>,
    /// Точная длина пути через тип, в составе которого есть цель.
    shorter: Option<(usize, String)>,
}

impl<'a> Search<'a> {
    fn new(data: &'a Tables) -> Search<'a> {
        Search {
            data,
            links: links_by_end(data, true),
            visited: HashSet::new(),
            parent: HashMap::new(),
            reached: false,
            depth_exhausted: false,
            checked_types: HashSet::new(),
            met_types: Vec::new(),
            to_type_len: None,
            shorter: None,
        }
    }

    /// Объекты состава типа.
    fn content(&self, key: &str) -> Vec<&'a str> {
        let mut out = Vec::new();
        if let Some(rows) = self.links.get(key) {
            for &row in rows {
                let link = &self.data.data_links()[row];
                if link.link_kind == TYPE_CONTENT {
                    out.push(link.to_object.as_str());
                }
            }
        }
        out
    }

    fn offer_shorter(&mut self, len: usize, key: &str) {
        let better = match &self.shorter {
            Some((known, _)) => *known > len,
            None => true,
        };
        if better {
            self.shorter = Some((len, key.to_string()));
        }
    }

    /// Запомнить тип при первой встрече: `len` — длина пути до объекта состава.
    fn meet_type(&mut self, key: &str, len: usize, to_key: &str) {
        if !self.checked_types.insert(key.to_string()) {
            return;
        }
        if self.content(key).contains(&to_key) {
            self.offer_shorter(len, key);
        }
        self.met_types.push((key.to_string(), len));
    }

    fn run(&mut self, request: &'a Request, to_type: Option<&str>) {
        let data = self.data;
        let mut queue: VecDeque<(&'a str, usize)> = VecDeque::new();
        self.visited.insert(request.from_key.as_str());
        queue.push_back((request.from_key.as_str(), 0));
        for name in &request.namesakes {
            if self.visited.insert(name.as_str()) {
                queue.push_back((name.as_str(), 0));
            }
        }
        while let Some((node, depth)) = queue.pop_front() {
            if depth >= request.max_depth {
                self.depth_exhausted = true;
                continue;
            }
            let rows = match self.links.get(node) {
                Some(rows) => rows.clone(),
                None => continue,
            };
            for row in rows {
                let target = data.data_links()[row].to_object.as_str();
                let next = if request.through_types {
                    node_key(target)
                } else {
                    target
                };
                let key = node_key(next);
                if !request.through_types && to_type == Some(key) {
                    if self.to_type_len.is_none() {
                        self.to_type_len = Some(depth + 1);
                    }
                    self.offer_shorter(depth + 1, key);
                } else if !request.through_types
                    && key.len() != next.len()
                    && !self.visited.contains(key)
                {
                    self.meet_type(key, depth + 2, request.to_key.as_str());
                }
                if next == request.to_key {
                    self.parent.insert(next, row);
                    self.reached = true;
                    return;
                }
                if self.visited.insert(next) {
                    self.parent.insert(next, row);
                    queue.push_back((next, depth + 1));
                }
            }
        }
    }

    fn path(&self, request: &Request) -> Vec<Json> {
        let mut out = Vec::new();
        let mut current = request.to_key.as_str();
        while let Some(&row) = self.parent.get(current) {
            let link = &self.data.data_links()[row];
            out.push(object(vec![
                ("from_object", text(link.from_object.as_str())),
                ("from_path", text(link.from_path.as_str())),
                ("to_object", text(link.to_object.as_str())),
                ("link_kind", text(link.link_kind.as_str())),
            ]));
            let from = link.from_object.as_str();
            current = if request.through_types {
                node_key(from)
            } else {
                from
            };
            // Узлов на пути не больше, чем шагов обхода.
            if current == request.from_key || out.len() > MAX_DEPTH {
                break;
            }
        }
        out.reverse();
        out
    }

    /// Нижняя граница длины пути через тип для ненайденного пути: цель-тип или
    /// первый встреченный тип с непосещённым объектом состава.
    fn open_type_len(&self) -> Option<usize> {
        let mut best = self.to_type_len;
        for (key, len) in &self.met_types {
            if let Some(known) = best {
                if known <= *len {
                    break;
                }
            }
            for member in self.content(key.as_str()) {
                if !self.visited.contains(member) {
                    best = Some(*len);
                    break;
                }
            }
        }
        best
    }
}

/// Глубина вызова с типами: та же, если путь через тип в неё помещается.
fn types_depth(via: usize, max_depth: usize) -> Option<usize> {
    if via <= max_depth {
        Some(max_depth)
    } else if max_depth < MAX_DEPTH {
        Some((max_depth + 2).min(MAX_DEPTH))
    } else {
        None
    }
}

fn retry_call(alias: &str, request: &Request, max_depth: usize, through_types: bool) -> String {
    let mut params = vec![
        ("repo", text(alias)),
        ("from", text(request.from.as_str())),
        ("to", text(request.to.as_str())),
        ("max_depth", count(max_depth)),
    ];
    if through_types {
        params.push(("through_defined_types", Json::Bool(true)));
    }
    next_call_hint(TOOL, &params)
}

fn found_value(alias: &str, request: &Request, search: &Search) -> Json {
    let path = search.path(request);
    let steps = path.len();
    // У тёзок путь может начаться не от самой полной.
    let mut from = request.from.as_str();
    if !request.namesakes.is_empty() {
        if let Some(first) = path.first() {
            from = str_of(first, "from_object").unwrap_or(from);
        }
    }
    let from = text(from);
    let mut value = object(vec![
        ("from", from),
        ("to", text(request.to.as_str())),
        ("found", Json::Bool(true)),
        ("path", Json::Array(path)),
    ]);
    if let Some((len, key)) = &search.shorter {
        if *len < steps {
            let hint = format!(
                "Путь найден без состава определяемых типов; через '{}' он \
                 короче: {} шаг(а) вместо {}. С through_defined_types — 1 вызов:\n{}",
                key,
                len,
                steps,
                retry_call(alias, request, request.max_depth, true)
            );
            set(&mut value, "defined_types_skipped", Json::Bool(true));
            set(&mut value, "hint", Json::String(hint));
        }
    }
    value
}

fn missing_value(alias: &str, request: &Request, search: &Search) -> Json {
    let max_depth = request.max_depth;
    let mut value = object(vec![
        ("from", text(request.from.as_str())),
        ("to", text(request.to.as_str())),
        ("found", Json::Bool(false)),
        ("path", Json::Array(Vec::new())),
        ("max_depth", count(max_depth)),
        ("depth_exhausted", Json::Bool(search.depth_exhausted)),
        ("visited_nodes", count(search.visited.len())),
    ]);
    let mut hints = Vec::new();
    let through = match search.open_type_len() {
        Some(via) => types_depth(via, max_depth),
        None => None,
    };
    if let Some(depth) = through {
        hints.push(format!(
            "Путь через состав определяемых типов ('*DefinedType.X') не \
             проверялся: без through_defined_types тип — конец пути. \
             С ним — 1 вызов:\n{}",
            retry_call(alias, request, depth, true)
        ));
        set(&mut value, "defined_types_skipped", Json::Bool(true));
    }
    if search.depth_exhausted && max_depth < MAX_DEPTH {
        let deeper = (max_depth + 2).min(MAX_DEPTH);
        hints.push(format!(
            "Пути в пределах {} шагов нет, но обход упёрся в эту границу — \
             «пути не существует» отсюда НЕ следует. Глубже — 1 вызов:\n{}",
            max_depth,
            retry_call(alias, request, deeper, request.through_types)
        ));
    }
    if !hints.is_empty() {
        set(&mut value, "hint", Json::String(hints.join("\n")));
    }
    value
}

/// Есть ли такой узел в графе связей.
fn node_exists(data: &Tables, names: &[&str]) -> bool {
    for link in data.data_links() {
        for name in names {
            if link.from_object == *name || link.to_object == *name {
                return true;
            }
        }
    }
    false
}

fn end_exists(data: &Tables, name: &str, in_metadata: bool, nodes: &[&str]) -> bool {
    in_metadata
        || (is_starred_type(name) && resolve_object(data, node_key(name)).1)
        || is_generic_node(name)
        || node_exists(data, nodes)
}

/// Узел обхода в том написании, в каком он записан в графе.
fn traversal_key(data: &Tables, name: &str, through_types: bool) -> String {
    if is_starred_type(name) {
        let known = canonical_object_name(data, node_key(name));
        return if through_types {
            known
        } else {
            format!("*{known}")
        };
    }
    if name.starts_with('*') {
        // Обобщённого узла (`*CatalogRef`) в перечне нет: его имя — из графа.
        let key = name_key(name);
        for link in data.data_links() {
            let node = link.to_object.as_str();
            if node.starts_with('*') && name_key(node) == key {
                return node.to_string();
            }
        }
    }
    name.to_string()
}

/// Заменить советы указанием на неизвестное имя.
fn mark_unknown(data: &Tables, request: &Request, from: bool, to: bool, value: &mut Json) {
    remove(value, "defined_types_skipped");
    let mut unknown = Vec::new();
    for (found, side, name) in [(from, "from", &request.from), (to, "to", &request.to)] {
        if !found {
            let similar = similar_object_names(data, name.as_str());
            set(
                value,
                format!("{side}_did_you_mean").as_str(),
                texts(&similar),
            );
            unknown.push(format!("'{name}'"));
        }
    }
    let hint = format!(
        "{} нет ни в перечне метаданных, ни в графе связей: путь не найдётся \
         ни при какой max_depth. Проверьте тип и имя ('<Тип>.<Имя>'); похожие — \
         в *_did_you_mean.",
        unknown.join(" и ")
    );
    set(value, "hint", Json::String(hint));
}

pub fn run(repo: &BslRepo, args: &Json, limits: &Limits) -> Json {
    let from = match str_of(args, "from") {
        Some(from) => normalize_object_ref(from),
        None => return failure("missing required parameter 'from' (string)"),
    };
    let to = match str_of(args, "to") {
        Some(to) => normalize_object_ref(to),
        None => return failure("missing required parameter 'to' (string)"),
    };
    let data = repo.data;
    let through_types = flag(args, "through_defined_types", false);
    let namesakes = external_namesakes(data, from.as_str());
    let (from, from_known) = resolve_object_or_external(data, from.as_str());
    let (to, to_known) = resolve_object_or_external(data, to.as_str());
    let request = Request {
        from_key: traversal_key(data, from.as_str(), through_types),
        to_key: traversal_key(data, to.as_str(), through_types),
        namesakes,
        from,
        to,
        max_depth: clamped_size(args, "max_depth", DEFAULT_DEPTH, 1, 8),
        through_types,
    };
    let from_nodes = [request.from.as_str(), request.from_key.as_str()];
    let starred = format!("*{}", request.to_key);
    let to_nodes = [
        request.to.as_str(),
        request.to_key.as_str(),
        starred.as_str(),
    ];
    let from_found = end_exists(data, request.from.as_str(), from_known, &from_nodes);
    let to_found = end_exists(data, request.to.as_str(), to_known, &to_nodes);
    let to_type = if !through_types && is_defined_type(request.to.as_str()) {
        Some(canonical_object_name(data, node_key(request.to.as_str())))
    } else {
        None
    };
    let mut search = Search::new(data);
    if !through_types && is_starred_type(request.from.as_str()) {
        // От `*DefinedType.X` рёбер нет: нужна только нижняя граница длины.
        let key = canonical_object_name(data, node_key(request.from.as_str()));
        search.checked_types.insert(key.clone());
        search.met_types.push((key, 1));
    }
    search.run(&request, to_type.as_deref());
    let mut value = if search.reached {
        found_value(repo.alias, &request, &search)
    } else {
        missing_value(repo.alias, &request, &search)
    };
    note_namesakes(&mut value, &request.namesakes);
    set(&mut value, "from_found", Json::Bool(from_found));
    set(&mut value, "to_found", Json::Bool(to_found));
    if !from_found || !to_found {
        mark_unknown(data, &request, from_found, to_found, &mut value);
    }
    wrap_with_meta(TOOL, value, Vec::new(), limits)
}
