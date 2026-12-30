//! `get_call_tree`: дерево вызовов вниз или вверх от функции.

use crate::graph::{allows_bsl, binding_path, empty_graph, note_ambiguous_root};
use crate::hints;
use crate::json::{count, object, set, wrap};
use crate::names::indexed_symbol;
use crate::page::{self, PageInfo, next_call_hint};
use crate::scope::Limits;
use crate::source::{Source, Targets};
use crate::store::{self, path_of};
use ci_base::index::{Index, Ref};
use ci_base::segment::Names;
use ci_json::Json;
use std::collections::{BTreeSet, HashMap, HashSet};

/// Запас бюджета под шапку ответа, служебные поля и подсказку.
const OVERHEAD_BYTES: usize = 2_000;
const DEFAULT_BUDGET_BYTES: usize = 48_000;
/// Столько рёбер можно пролистать. На одну страницу — не больше 5000.
const MOST_EDGES: usize = 50_000;

/// Условия `get_call_tree`.
#[derive(Debug, Clone, Default)]
pub struct TreeQuery {
    pub repo: String,
    pub root: String,
    pub direction: Option<String>,
    pub max_depth: Option<i64>,
    pub max_nodes: Option<i64>,
    pub language: Option<String>,
    pub max_response_bytes: Option<usize>,
    pub offset: usize,
}

impl TreeQuery {
    fn down(&self) -> bool {
        match self.direction.as_deref() {
            Some("callers") | Some("up") => false,
            _ => true,
        }
    }

    fn direction(&self) -> &'static str {
        if self.down() { "callees" } else { "callers" }
    }

    fn depth(&self) -> i64 {
        match self.max_depth {
            Some(depth) => ci_proved::bound(depth, 1, 10),
            None => 3,
        }
    }

    fn cap(&self) -> usize {
        match self.max_nodes {
            Some(cap) => usize::try_from(ci_proved::bound(cap, 1, 5000)).unwrap_or(1),
            None => 200,
        }
    }

    /// Сколько рёбер собрать. Рёбра идут уровнями в полном порядке, поэтому больший обход
    /// начинается с меньшего, и страница — его продолжение.
    fn walk(&self) -> usize {
        self.cap().saturating_add(self.offset).min(MOST_EDGES)
    }
}

/// Ребро дерева; `file` — где находится вызов (у привязки вне кода его может не быть).
#[derive(Debug, Clone)]
struct Edge {
    depth: i64,
    caller: String,
    callee: String,
    line: usize,
    file: Option<usize>,
    /// Файл определения вызываемой функции, если он известен и другой.
    target: Option<usize>,
}

/// Собранные рёбра и признак, что их больше предела.
struct Edges {
    rows: Vec<Edge>,
    truncated: bool,
}

/// Обход по именам, как рекурсивный запрос SQL: повтор узла на одном уровне
/// раскрывается один раз, на разных уровнях — снова.
fn walk_names(index: &Index, query: &TreeQuery) -> Edges {
    let down = query.down();
    let cap = query.walk();
    let names = if down { Names::Callers } else { Names::Callees };
    let mut rows: Vec<Edge> = Vec::new();
    let mut nodes = vec![query.root.clone()];
    let mut depth = 1;
    while depth <= query.depth() && !nodes.is_empty() {
        let mut level: Vec<Edge> = Vec::new();
        let mut next: Vec<String> = Vec::new();
        let mut queued: HashSet<String> = HashSet::new();
        for node in &nodes {
            let edges = edges_of(
                index,
                &index.places(names, node.as_str()),
                query.language.as_deref(),
                depth,
            );
            for edge in edges {
                let name = if down { &edge.callee } else { &edge.caller };
                if queued.insert(name.clone()) {
                    next.push(name.clone());
                }
                level.push(edge);
            }
        }
        level.sort_by(|a, b| edge_order(a, b));
        for edge in level {
            rows.push(edge);
        }
        // Дальние уровни идут в ответе позже: они уже не поместятся.
        if page::shorten(&mut rows, cap) {
            return Edges {
                rows,
                truncated: true,
            };
        }
        nodes = next;
        depth += 1;
    }
    Edges {
        rows,
        truncated: false,
    }
}

fn edge_order(a: &Edge, b: &Edge) -> std::cmp::Ordering {
    a.caller
        .as_bytes()
        .cmp(b.caller.as_bytes())
        .then(a.callee.as_bytes().cmp(b.callee.as_bytes()))
        .then(a.line.cmp(&b.line))
        .then(a.file.cmp(&b.file))
}

/// Рёбра одного узла без повторов: один вызов на строку файла.
fn edges_of(index: &Index, list: &[Ref], language: Option<&str>, depth: i64) -> Vec<Edge> {
    let mut out = Vec::new();
    let mut seen: HashSet<(String, String, usize, usize)> = HashSet::new();
    for at in list {
        let row = match store::call(index, *at) {
            Some(row) if store::language_fits(&index.files[at.file], language) => row,
            _ => continue,
        };
        let key = (row.caller.clone(), row.callee.clone(), row.line, at.file);
        if seen.insert(key) {
            out.push(Edge {
                depth,
                caller: row.caller.clone(),
                callee: row.callee.clone(),
                line: row.line,
                file: Some(at.file),
                target: None,
            });
        }
    }
    out
}

/// Чьё определение раскрывает обход 1С.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Owner {
    /// Корень задан именем: берутся все его определения.
    Any,
    /// Файл источника не нашёлся в индексе.
    Lost,
    File(usize),
}

/// Узел обхода 1С: имя и файл определения.
type Node = (String, Owner);

/// Найденный вызов до отсечки по числу рёбер; порядок полей — порядок выдачи.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Found {
    caller: String,
    callee: String,
    line: usize,
    file: Option<usize>,
    /// Вниз — вызывающая, как она объявлена, и вызов, как он записан: по ним ищется адрес.
    written: Option<(String, String)>,
    /// Вверх — файл определения вызываемой.
    owner: Option<usize>,
}

/// Вызовы функции `name` из одного файла в порядке строк индекса.
pub fn calls_in_file(index: &Index, file: usize, name: &str) -> Vec<Ref> {
    let mut out = Vec::new();
    let calls = index.calls(file);
    let mut item = 0;
    while let Some(call) = calls.get(item) {
        if call.caller == name {
            out.push(Ref { file, item });
        }
        item += 1;
    }
    out
}

pub fn defined_in_file(index: &Index, file: usize, name: &str) -> bool {
    for row in &index.rows(file).functions {
        if row.name == name {
            return true;
        }
    }
    false
}

/// Обход 1С: узел различается именем и файлом, повторно не раскрывается.
fn walk_files(source: &Source, query: &TreeQuery) -> Edges {
    let down = query.down();
    let cap = query.walk();
    let mut targets = Targets::default();
    let mut rows: Vec<Edge> = Vec::new();
    let mut visited: HashSet<Node> = HashSet::new();
    let mut nodes: Vec<Node> = vec![(query.root.clone(), Owner::Any)];
    let mut depth = 1;
    while depth <= query.depth() && !nodes.is_empty() {
        let mut level: Vec<Found> = Vec::new();
        for (name, owner) in &nodes {
            if down {
                add_callees(source, &mut targets, name.as_str(), *owner, &mut level);
            } else {
                add_callers(source, name.as_str(), *owner, &mut level);
            }
        }
        level.sort();
        level.dedup();
        let room = cap.saturating_sub(rows.len());
        let truncated = level.len() > room;
        level.truncate(room);
        nodes = Vec::new();
        for found in level {
            let (edge, next) = finish(source, &mut targets, found, depth);
            if let Some(next) = next {
                if next.0 != query.root && visited.insert(next.clone()) {
                    nodes.push(next);
                }
            }
            rows.push(edge);
        }
        if truncated {
            return Edges {
                rows,
                truncated: true,
            };
        }
        depth += 1;
    }
    Edges {
        rows,
        truncated: false,
    }
}

/// Вызовы из процедуры. Вызов с приёмником назван именем процедуры, если адрес
/// известен: иначе дерево не связать по уровням.
fn add_callees(
    source: &Source,
    targets: &mut Targets,
    name: &str,
    owner: Owner,
    level: &mut Vec<Found>,
) {
    let index = source.index;
    let calls = match owner {
        Owner::Any => store::calls(index, true, name, None, None),
        Owner::Lost => Vec::new(),
        Owner::File(file) => calls_in_file(index, file, name),
    };
    for at in calls {
        if let Some(row) = store::call(index, at) {
            let mut callee = row.callee.clone();
            if callee.contains('.') {
                let caller = row.caller.as_str();
                let written = row.callee.as_str();
                if let Some((_, bound)) = targets.find(source, at.file, caller, written) {
                    callee = bound;
                }
            }
            level.push(Found {
                caller: name.to_string(),
                callee,
                line: row.line,
                file: Some(at.file),
                written: Some((row.caller, row.callee)),
                owner: None,
            });
        }
    }
}

/// Кто вызывает процедуру: вызовы кода и привязки, у которых вызова в коде нет.
/// Дальше корня вызывающих именно этого определения знает только граф языка.
fn add_callers(source: &Source, name: &str, owner: Owner, level: &mut Vec<Found>) {
    let index = source.index;
    let mut calls = Vec::new();
    let known;
    let bindings;
    let mut defined = None;
    if owner == Owner::Any {
        calls = store::calls(index, false, name, None, None);
        known = source.bindings.qualified_callers(index, name);
        bindings = source.bindings.declarative_callers(index, name);
    } else {
        let mut path = "";
        if let Owner::File(file) = owner {
            path = path_of(index, file);
            defined = Some(file);
        }
        known = source.bindings.callers_of_definition(index, name, path);
        bindings = source.bindings.bindings_of_definition(index, name, path);
    }
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    for at in &calls {
        seen.insert((at.file, at.item));
    }
    for at in known {
        if seen.insert((at.file, at.item)) {
            calls.push(at);
        }
    }
    for at in calls {
        if let Some(row) = store::call(index, at) {
            level.push(Found {
                caller: row.caller.clone(),
                callee: name.to_string(),
                line: row.line,
                file: Some(at.file),
                written: None,
                owner: defined,
            });
        }
    }
    for binding in bindings {
        if let Some(Json::String(caller)) = binding.get("caller") {
            let file = match binding_path(&binding) {
                Some(path) => index.find(path),
                None => None,
            };
            level.push(Found {
                caller: caller.clone(),
                callee: name.to_string(),
                line: 0,
                file,
                written: None,
                owner: defined,
            });
        }
    }
}

/// Ребро по найденному вызову и узел, с которого продолжать обход.
fn finish(
    source: &Source,
    targets: &mut Targets,
    found: Found,
    depth: i64,
) -> (Edge, Option<Node>) {
    let index = source.index;
    let mut callee = found.callee;
    let mut defined = found.owner;
    let next;
    if let (Some((caller, written)), Some(file)) = (&found.written, found.file) {
        let target = targets.find(source, file, caller.as_str(), written.as_str());
        if let Some((path, name)) = target {
            callee = name;
            defined = index.find(path.as_str());
        } else if defined_in_file(index, file, callee.as_str()) {
            defined = Some(file);
        }
        // Вызов без адреса остаётся листом.
        next = match defined {
            Some(file) => Some((callee.clone(), Owner::File(file))),
            None => None,
        };
    } else {
        let owner = match found.file {
            Some(file) => Owner::File(file),
            None => Owner::Lost,
        };
        next = Some((found.caller.clone(), owner));
    }
    let edge = Edge {
        depth,
        caller: found.caller,
        callee,
        line: found.line,
        file: found.file,
        target: if defined == found.file { None } else { defined },
    };
    (edge, next)
}

fn edge_json(index: &Index, edge: &Edge) -> Json {
    let mut out = vec![
        ("caller", Json::text(edge.caller.as_str())),
        ("callee", Json::text(edge.callee.as_str())),
        ("depth", Json::Int(edge.depth)),
    ];
    // Строки нет у привязок вне кода (форма, подписка).
    if edge.line != 0 {
        out.push(("line", count(edge.line)));
    }
    if let Some(file) = edge.file {
        out.push(("path", Json::text(path_of(index, file))));
    }
    if let Some(target) = edge.target {
        out.push(("callee_path", Json::text(path_of(index, target))));
    }
    object(out)
}

/// Место узла в дереве: имя и файл, если узлы различаются файлами.
type Place = (String, String);

/// Дети узлов одного уровня по порядку.
type Level = HashMap<Place, BTreeSet<(Place, usize)>>;

fn place(index: &Index, by_file: bool, root: &str, name: &str, file: Option<usize>) -> Place {
    let mut path = "";
    if let Some(file) = file {
        if by_file && name != root {
            path = path_of(index, file);
        }
    }
    (name.to_string(), path.to_string())
}

/// Рёбра, которые висят на корне: уровень от 1 до `max_depth`, ребро первого уровня идёт из корня, ребро уровня `d` —
/// из узла, куда ведёт ребро уровня `d - 1` раньше по списку. Родителя здесь ищет словарь, а проверяет и ставит
/// отметки доказанная `ci_proved::levels`; узлы — те же места, что в `build_tree`. Обход других рёбер не даёт,
/// отбор их только подтверждает.
fn hanging(index: &Index, query: &TreeQuery, by_file: bool, rows: Vec<Edge>) -> Vec<Edge> {
    let root = query.root.as_str();
    let mut numbers: HashMap<Place, usize> = HashMap::new();
    let mut number = |place: Place| -> usize {
        let next = numbers.len();
        *numbers.entry(place).or_insert(next)
    };
    let start = number((root.to_string(), String::new()));
    let mut depths = Vec::with_capacity(rows.len());
    let mut froms = Vec::with_capacity(rows.len());
    let mut tos = Vec::with_capacity(rows.len());
    let mut parents = Vec::with_capacity(rows.len());
    // Первое ребро уровня, которое ведёт в узел.
    let mut first: HashMap<(usize, usize), usize> = HashMap::new();
    for edge in &rows {
        let caller = place(index, by_file, root, edge.caller.as_str(), edge.file);
        let callee = place(
            index,
            by_file,
            root,
            edge.callee.as_str(),
            edge.target.or(edge.file),
        );
        let (parent, child) = if query.down() {
            (caller, callee)
        } else {
            (callee, caller)
        };
        let depth = usize::try_from(edge.depth).unwrap_or(0);
        let from = number(parent);
        let to = number(child);
        let at = depths.len();
        parents.push(match first.get(&(depth.saturating_sub(1), from)) {
            Some(parent) => *parent,
            None => at,
        });
        first.entry((depth, to)).or_insert(at);
        depths.push(depth);
        froms.push(from);
        tos.push(to);
    }
    let most = usize::try_from(query.depth()).unwrap_or(0);
    let marks = ci_proved::levels(&depths, &froms, &tos, &parents, start, most);
    crate::paths::keep_passed(rows, &marks)
}

/// Вложенное дерево `{name, children}`; узел раскрывается один раз.
fn build_tree(index: &Index, query: &TreeQuery, by_file: bool, rows: &[Edge]) -> Json {
    let root = query.root.as_str();
    let mut levels: Vec<Level> = Vec::new();
    for edge in rows {
        let depth = usize::try_from(edge.depth).unwrap_or(1);
        while levels.len() < depth {
            levels.push(HashMap::new());
        }
        let caller = place(index, by_file, root, edge.caller.as_str(), edge.file);
        let target = edge.target.or(edge.file);
        let callee = place(index, by_file, root, edge.callee.as_str(), target);
        let (parent, child) = if query.down() {
            (caller, callee)
        } else {
            (callee, caller)
        };
        let level = &mut levels[depth - 1];
        match level.get_mut(&parent) {
            Some(children) => {
                children.insert((child, edge.line));
            }
            None => {
                let mut children = BTreeSet::new();
                children.insert((child, edge.line));
                level.insert(parent, children);
            }
        }
    }
    let mut expanded = HashSet::new();
    let start = (root.to_string(), String::new());
    Json::Object(build_node(&start, 0, &levels, &mut expanded))
}

/// Глубина рекурсии не больше числа уровней, а их не больше десяти.
fn build_node(
    node: &Place,
    depth: usize,
    levels: &Vec<Level>,
    expanded: &mut HashSet<Place>,
) -> Vec<(String, Json)> {
    let mut out = Vec::new();
    set(&mut out, "name", Json::text(node.0.as_str()));
    if !expanded.insert(node.clone()) {
        set(&mut out, "repeated", Json::Bool(true));
        return out;
    }
    let mut children = Vec::new();
    if let Some(level) = levels.get(depth) {
        if let Some(kids) = level.get(node) {
            for (child, line) in kids {
                let mut sub = build_node(child, depth + 1, levels, expanded);
                if *line != 0 {
                    set(&mut sub, "line", count(*line));
                }
                children.push(Json::Object(sub));
            }
        }
    }
    set(&mut out, "children", Json::Array(children));
    out
}

/// Предел ответа в байтах: запрос клиента, иначе предел сервера, но не больше 48 КБ.
fn budget(asked: Option<usize>, limits: &Limits) -> usize {
    let applied = limits.for_request(asked);
    match asked {
        None | Some(0) => applied.min(DEFAULT_BUDGET_BYTES),
        Some(_) => applied,
    }
}

/// Рёбра и дерево, уместившиеся в предел. Без места дерево опускается, потом —
/// дальние рёбра; хотя бы одно ребро остаётся всегда.
fn fit(
    index: &Index,
    query: &TreeQuery,
    by_file: bool,
    rows: &mut Vec<Edge>,
    budget: usize,
) -> Option<Json> {
    let tree = build_tree(index, query, by_file, rows);
    if budget == 0 || rows.len() <= 1 {
        return Some(tree);
    }
    let limit = budget.saturating_sub(OVERHEAD_BYTES);
    let mut sizes = Vec::new();
    // Скобки массива; запятая перед каждым ребром, кроме первого.
    let mut total = 1;
    for edge in rows.iter() {
        total += edge_json(index, edge).to_text().len() + 1;
        sizes.push(total);
    }
    // `{"edges":…,"tree":…}`
    if total + tree.to_text().len() + 18 <= limit {
        return Some(tree);
    }
    rows.sort_by(|a, b| a.depth.cmp(&b.depth));
    let mut kept = 1;
    while kept < sizes.len() && sizes[kept] <= limit {
        kept += 1;
    }
    rows.truncate(kept);
    None
}

fn cut_hint(query: &TreeQuery, levels: i64, shown: usize, total: usize) -> String {
    let down = query.down();
    let mut steps = Vec::new();
    if levels > 1 {
        let call = next_call_hint(
            "get_call_tree",
            &[
                ("repo", Json::text(query.repo.as_str())),
                ("root", Json::text(query.root.as_str())),
                ("direction", Json::text(query.direction())),
                ("max_depth", Json::Int(levels - 1)),
            ],
        );
        steps.push(format!("меньше уровней — {call}"));
    }
    steps.push(
        "дальние уровни от нужного узла — get_call_tree с root = этот узел из edges".to_string(),
    );
    steps.push("цепочка до конкретной функции — find_path".to_string());
    steps.push(if down {
        "все вызываемые одного узла — get_callees с limit".to_string()
    } else {
        "все вызывающие одного узла — get_callers с limit".to_string()
    });
    format!(
        "Ответ сокращён по размеру: показано {shown} из {total} рёбер, ближние уровни — первыми; \
         поля tree нет. Сузить запрос: {}.",
        steps.join("; ")
    )
}

/// Сколько рёбер собрано и сколько осталось в ответе.
struct Shape {
    total: usize,
    shown: usize,
    levels: i64,
    truncated: bool,
    tree_omitted: bool,
}

fn tree_extra(source: &Source, query: &TreeQuery, shape: &Shape) -> Vec<(String, Json)> {
    let mut out = Vec::new();
    let cap = query.cap();
    let cut = "Дерево обрезано по max_nodes. Уменьшите max_depth или увеличьте max_nodes.";
    if shape.shown < shape.total {
        let mut hint = cut_hint(query, shape.levels, shape.shown, shape.total);
        set(&mut out, "truncated", Json::Bool(true));
        set(&mut out, "edges_total", count(shape.total));
        set(&mut out, "edges_shown", count(shape.shown));
        if shape.truncated {
            hint = format!("Обход остановлен на max_nodes={cap}: рёбер в графе больше. {hint}");
            set(&mut out, "limit", count(cap));
        }
        set(&mut out, "hint", Json::String(hint));
    } else if shape.truncated && shape.shown == 0 {
        let hint = "Дальше дерево не листается: обход ограничен 50000 рёбер. Уменьшите max_depth или возьмите корнем одну из ветвей.";
        set(&mut out, "truncated", Json::Bool(true));
        set(&mut out, "hint", Json::text(hint));
    } else if shape.truncated {
        let mut hint = cut.to_string();
        set(&mut out, "truncated", Json::Bool(true));
        set(&mut out, "limit", count(cap));
        if shape.tree_omitted {
            hint = format!("{cut} {}", hints::CALL_TREE_OMITTED_HINT);
            set(&mut out, "tree_omitted", Json::Bool(true));
        }
        set(&mut out, "hint", Json::String(hint));
    } else if shape.tree_omitted {
        set(&mut out, "tree_omitted", Json::Bool(true));
        set(&mut out, "hint", Json::text(hints::CALL_TREE_OMITTED_HINT));
    } else if shape.shown == 0 {
        let hint = "Дерево пустое: у корня нет рёбер в этом направлении. Проверьте точное имя (get_function) или смените direction. Динамические вызовы могут отсутствовать в графе.";
        out = empty_graph(source, query.root.as_str(), query.language.as_deref(), hint);
    }
    out
}

pub fn get_call_tree(source: &Source, query: &TreeQuery, limits: &Limits) -> Json {
    let index = source.index;
    let mut query = query.clone();
    query.root = indexed_symbol(index, query.root.as_str());
    let bsl = source.is_bsl() && allows_bsl(query.language.as_deref());
    if bsl {
        query.root = store::declared_name(index, query.root.as_str());
    }
    let query = &query;
    let edges = if bsl {
        walk_files(source, query)
    } else {
        walk_names(index, query)
    };
    let mut rows = hanging(index, query, bsl, edges.rows);
    page::slice(&mut rows, query.offset, usize::MAX);
    let total = rows.len();
    let mut levels = 1;
    for edge in &rows {
        levels = levels.max(edge.depth);
    }
    let budget = budget(query.max_response_bytes, limits);
    let mut tree = fit(index, query, bsl, &mut rows, budget);
    let is_omitted = tree.is_none() && query.offset == 0;
    // Продолжение начинается с середины дерева: собрать его не из чего.
    if query.offset > 0 {
        tree = None;
    }
    let has_more = !rows.is_empty() && (rows.len() < total || edges.truncated);
    let shape = Shape {
        total,
        shown: rows.len(),
        levels,
        truncated: edges.truncated,
        tree_omitted: is_omitted,
    };
    let mut list = Vec::new();
    for edge in &rows {
        list.push(edge_json(index, edge));
    }
    let mut result = vec![
        ("root", Json::text(query.root.as_str())),
        ("direction", Json::text(query.direction())),
        ("max_depth", Json::Int(query.depth())),
        ("edge_count", count(rows.len())),
        ("edges", Json::Array(list)),
    ];
    if let Some(tree) = tree {
        result.push(("tree", tree));
    }
    let mut extra = tree_extra(source, query, &shape);
    if bsl {
        note_ambiguous_root(&mut extra, index, query.root.as_str());
    }
    PageInfo::open(query.offset, rows.len(), has_more).put(&mut extra);
    wrap(object(result), extra)
}
