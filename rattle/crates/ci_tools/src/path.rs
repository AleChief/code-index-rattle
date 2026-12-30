//! `find_path`: кратчайшая цепочка вызовов от функции до функции.
//!
//! Узел — функция вместе с файлом определения: одно имя носят функции многих файлов, и
//! обход по одному имени склеивал бы их в цепочку, которой в коде нет.

use crate::files::without_mark;
use crate::graph::{allows_bsl, ambiguous_name};
use crate::hints;
use crate::json::{count, object, set, wrap};
use crate::names::indexed_symbol;
use crate::source::{Source, Targets};
use crate::store::{self, path_of, resolve_path};
use crate::tree::{calls_in_file, defined_in_file};
use ci_base::index::{Index, Ref};
use ci_json::Json;
use std::collections::{HashMap, HashSet, VecDeque};

/// Больше узлов обход не посещает.
const NODE_CAP: usize = 200_000;
/// После стольких раскрытых узлов спрашиваем, кто вызывает цель: близкий путь находится
/// раньше, а у популярной цели вызывателей десятки тысяч.
const ASK_CALLERS_AFTER: usize = 200;

/// Условия `find_path`.
#[derive(Debug, Clone, Default)]
pub struct PathQuery {
    pub from: String,
    pub to: String,
    pub max_depth: Option<i64>,
    pub language: Option<String>,
}

/// Узел обхода: имя и файл определения. Без файла — все функции с этим именем.
type Node = (String, Option<usize>);

/// Куда ведёт вызов.
enum Step {
    /// Определение в файле. `false` — вызвана могла быть и другая функция с этим именем:
    /// «пути нет» надо перепроверить вторым проходом.
    Definition(Node, bool),
    /// Функций с этим именем несколько, и какая вызвана — неизвестно.
    Namesakes,
    /// Определений с этим именем нет, спутать не с чем: дальше идём по имени.
    Name,
    /// Вызов не привязан к определению, дальше пути нет.
    Leaf,
}

/// Кто вызывает цель пути напрямую. Без этого списка последний уровень, десятки тысяч
/// функций, раскрывался бы только ради проверки, не вызывают ли они цель.
#[derive(Default)]
struct DirectCallers {
    nodes: HashSet<Node>,
    names: HashSet<String>,
}

impl DirectCallers {
    fn add(&mut self, name: &str, file: usize) {
        self.names.insert(name.to_string());
        self.nodes.insert((name.to_string(), Some(file)));
    }

    fn contains(&self, node: &Node) -> bool {
        match node.1 {
            Some(_) => self.nodes.contains(node),
            None => self.names.contains(&node.0),
        }
    }
}

/// Все ли упоминания `name` в строке `line` (с единицы) стоят без приёмника: `save()`, а не
/// `db.save()`. Имени в строке нет или нет самого текста — `false`: утверждать нечего.
fn is_called_bare(content: &str, line: usize, name: &str) -> bool {
    let text = match content.lines().nth(line.wrapping_sub(1)) {
        Some(text) if !name.is_empty() => text,
        _ => return false,
    };
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut found = false;
    let mut from = 0;
    while let Some(at) = text[from..].find(name) {
        let start = from + at;
        let end = start + name.len();
        from = end;
        let before = &text[..start];
        if before.ends_with(is_word) || text[end..].starts_with(is_word) {
            continue;
        }
        let before = before.trim_end();
        if before.ends_with('.') || before.ends_with("->") || before.ends_with("::") {
            return false;
        }
        found = true;
    }
    found
}

/// Файлы, где определена функция с этим именем: не больше двух. Одного хватает, чтобы
/// продолжить путь, двух — чтобы узнать о неоднозначности.
fn definition_files(index: &Index, name: &str, language: Option<&str>) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::new();
    for at in store::exact_functions(index, name) {
        if store::language_fits(&index.files[at.file], language) && !out.contains(&at.file) {
            out.push(at.file);
            if out.len() == 2 {
                break;
            }
        }
    }
    out
}

/// Обход: что нужно каждому шагу и уже найденное.
struct Walker<'a> {
    source: Source<'a>,
    language: Option<&'a str>,
    /// Репозиторий 1С: куда ведёт вызов, знает граф языка.
    bsl: bool,
    to: Node,
    limit: i64,
    targets: Targets,
    /// Имя → файлы определений.
    places: HashMap<String, Vec<usize>>,
    near: Option<DirectCallers>,
}

/// Чем кончился обход.
#[derive(Default)]
struct Walk {
    /// Звенья от начала к концу; `None` — пути нет.
    path: Option<Vec<Link>>,
    nodes_capped: bool,
    depth_exhausted: bool,
    /// Встретился неоднозначный переход.
    uncertain: bool,
}

/// Звено цепочки: вызов и файл, где определена вызванная функция.
#[derive(Clone)]
struct Link {
    from: Node,
    at: Ref,
    /// Вызов как записан.
    callee: String,
    line: usize,
    target: Option<usize>,
    /// Узел, в который ведёт звено; у ещё не пройденного — его начало.
    to: Node,
}

impl<'a> Walker<'a> {
    fn is_bsl_file(&self, file: usize) -> bool {
        self.source.index.files[file].language == "bsl"
    }

    /// Переход для 1С. Адрес вызова берётся из графа, вызов без адреса ведёт в процедуру
    /// своего модуля, а если её там нет — путь на нём кончается.
    fn bsl_step(&mut self, file: usize, caller: &str, callee: &str) -> Step {
        let index = self.source.index;
        if let Some((path, name)) = self.targets.find(&self.source, file, caller, callee) {
            if let Some(target) = index.find(path.as_str()) {
                return Step::Definition((name, Some(target)), true);
            }
        }
        if !callee.contains('.') && defined_in_file(index, file, callee) {
            return Step::Definition((callee.to_string(), Some(file)), true);
        }
        Step::Leaf
    }

    /// Переход по имени — для языков, где приёмник вызова не записан. Своя функция файла
    /// вероятнее чужой, а единственная в репозитории сомнений не оставляет.
    fn step_by_name(&mut self, file: usize, callee: &str, line: usize, namesakes: bool) -> Step {
        let index = self.source.index;
        let files = match self.places.get(callee) {
            Some(files) => files.clone(),
            None => {
                let files = definition_files(index, callee, self.language);
                self.places.insert(callee.to_string(), files.clone());
                files
            }
        };
        let own = (callee.to_string(), Some(file));
        if files.is_empty() {
            return Step::Name;
        }
        if files.len() == 1 {
            return Step::Definition((callee.to_string(), Some(files[0])), true);
        }
        if !files.contains(&file) && !defined_in_file(index, file, callee) {
            return Step::Namesakes;
        }
        if !namesakes {
            return Step::Definition(own, false);
        }
        if is_called_bare(without_mark(index.text(file).as_str()), line, callee) {
            Step::Definition(own, true)
        } else {
            Step::Namesakes
        }
    }

    fn step(&mut self, node: &Node, link: &Link, namesakes: bool) -> Step {
        let callee = link.callee.as_str();
        // Файлы других языков в той же папке граф 1С не знает: там переходы по имени.
        if self.bsl && self.is_bsl_file(link.at.file) {
            self.bsl_step(link.at.file, node.0.as_str(), callee)
        } else {
            self.step_by_name(link.at.file, callee, link.line, namesakes)
        }
    }

    /// Все, кто вызывает цель напрямую: пропущенный вызыватель спрятал бы путь.
    fn direct_callers(&self) -> DirectCallers {
        let index = self.source.index;
        let name = self.to.0.as_str();
        let mut out = DirectCallers::default();
        for at in store::calls(index, false, name, self.language, None) {
            if let Some(row) = store::call(index, at) {
                out.add(row.caller.as_str(), at.file);
            }
        }
        if self.bsl {
            for (path, caller) in self.source.bindings.addressed_callers(index, name) {
                if let Some(file) = index.find(path.as_str()) {
                    out.add(caller.as_str(), file);
                }
            }
        }
        out
    }

    /// Вызывает ли узел цель сам. `None` — кто её вызывает, ещё не спрашивали.
    fn calls_goal(&self, node: &Node) -> Option<bool> {
        Some(self.near.as_ref()?.contains(node))
    }

    /// Вызовы из узла, начала звеньев.
    fn calls_of(&self, node: &Node) -> Vec<Link> {
        let index = self.source.index;
        let rows = match node.1 {
            Some(file) => calls_in_file(index, file, node.0.as_str()),
            None => store::calls(index, true, node.0.as_str(), self.language, None),
        };
        let mut out = Vec::new();
        for at in rows {
            if let Some(row) = store::call(index, at) {
                out.push(Link {
                    from: node.clone(),
                    at,
                    callee: row.callee,
                    line: row.line,
                    target: None,
                    to: node.clone(),
                });
            }
        }
        out
    }

    /// Цель без файла в вызове из BSL узнаётся в любом регистре.
    fn is_goal(&self, next: &Node, link: &Link, onward: bool) -> bool {
        let callee = link.callee.as_str();
        match (self.to.1, next.1) {
            (None, _) if self.is_bsl_file(link.at.file) => {
                let goal = self.to.0.as_str();
                store::same_name(next.0.as_str(), goal) || store::same_name(callee, goal)
            }
            (None, _) => next.0 == self.to.0 || callee == self.to.0,
            (Some(goal), Some(file)) => next.0 == self.to.0 && file == goal,
            (Some(_), None) => next.0 == self.to.0 && onward,
        }
    }

    /// Один проход в ширину. `namesakes` — идти и через функции-тёзки: такой путь надо
    /// проверить. Каждый узел раскрывается один раз, поэтому циклы и повторы не мешают.
    fn walk(&mut self, from: &Node, namesakes: bool) -> Walk {
        let mut out = Walk::default();
        let mut visited: HashSet<Node> = HashSet::new();
        visited.insert(from.clone());
        let mut parent: HashMap<Node, Link> = HashMap::new();
        let mut queue: VecDeque<(Node, i64)> = VecDeque::new();
        queue.push_back((from.clone(), 0));
        // Узлы, которые вызывают цель сами, раскрываются вне очереди: первый такой узел и
        // даёт кратчайший путь.
        let mut ready: VecDeque<(Node, i64)> = VecDeque::new();
        let mut expanded = 0;
        while let Some((node, depth)) = next_in(&mut ready, &mut queue) {
            if depth >= self.limit {
                out.depth_exhausted = true;
                continue;
            }
            if self.near.is_none() && expanded >= ASK_CALLERS_AFTER {
                let list = self.direct_callers();
                if list.nodes.is_empty() {
                    // Цель никто не вызывает: пути нет ни при какой глубине.
                    out.depth_exhausted = false;
                    out.uncertain = false;
                    return out;
                }
                queue.push_front((node, depth));
                (ready, queue) = split(queue, &list);
                self.near = Some(list);
                continue;
            }
            // С последнего уровня можно попасть только в саму цель.
            if depth + 1 == self.limit && self.calls_goal(&node) == Some(false) {
                out.depth_exhausted = true;
                continue;
            }
            expanded += 1;
            for mut link in self.calls_of(&node) {
                let named = (link.callee.clone(), None);
                let (next, onward) = match self.step(&node, &link, namesakes) {
                    Step::Definition(next, certain) => {
                        out.uncertain = out.uncertain || !certain;
                        (next, true)
                    }
                    Step::Name => (named, true),
                    Step::Leaf => (named, false),
                    Step::Namesakes => {
                        out.uncertain = true;
                        (named, namesakes)
                    }
                };
                // Корень без файла уже раскрыт по всем своим определениям.
                if (next.0 == from.0 && from.1.is_none()) || visited.contains(&next) {
                    continue;
                }
                let found = self.is_goal(&next, &link, onward);
                if !found && !onward {
                    continue;
                }
                visited.insert(next.clone());
                link.target = next.1;
                link.to = next.clone();
                parent.insert(next.clone(), link);
                if found {
                    out.path = Some(chain(&parent, next));
                    return out;
                }
                if visited.len() >= NODE_CAP {
                    out.nodes_capped = true;
                    return out;
                }
                if self.calls_goal(&next) == Some(true) {
                    ready.push_back((next, depth + 1));
                } else {
                    queue.push_back((next, depth + 1));
                }
            }
        }
        out
    }
}

fn next_in(
    ready: &mut VecDeque<(Node, i64)>,
    queue: &mut VecDeque<(Node, i64)>,
) -> Option<(Node, i64)> {
    match ready.pop_front() {
        Some(next) => Some(next),
        None => queue.pop_front(),
    }
}

/// Узлы, которые вызывают цель сами, и остальные.
fn split(
    queue: VecDeque<(Node, i64)>,
    list: &DirectCallers,
) -> (VecDeque<(Node, i64)>, VecDeque<(Node, i64)>) {
    let mut near = VecDeque::new();
    let mut rest = VecDeque::new();
    for item in queue {
        if list.contains(&item.0) {
            near.push_back(item);
        } else {
            rest.push_back(item);
        }
    }
    (near, rest)
}

/// Собирает путь от последнего узла назад.
fn chain(parent: &HashMap<Node, Link>, last: Node) -> Vec<Link> {
    let mut out: Vec<Link> = Vec::new();
    let mut current = last;
    while out.len() <= parent.len() {
        let link = match parent.get(&current) {
            Some(link) => link.clone(),
            None => break,
        };
        current = link.from.clone();
        out.push(link);
    }
    out.reverse();
    out
}

/// Конец пути: имя либо `путь::имя` — функция этого файла. В репозитории 1С (`bsl`) имя
/// принимается в любом регистре.
fn node_of(index: &Index, text: &str, bsl: bool) -> Node {
    if let Some((path, name)) = text.rsplit_once("::") {
        if let Ok(Some(file)) = resolve_path(index, path) {
            let declared = if bsl {
                store::declared_in_file(index, file, name)
            } else {
                None
            };
            return (declared.unwrap_or(name.to_string()), Some(file));
        }
    }
    if bsl {
        (store::declared_name(index, text), None)
    } else {
        (text.to_string(), None)
    }
}

/// Известен ли узел: функция объявлена либо участвует в графе вызовов.
fn is_known(index: &Index, node: &Node, language: Option<&str>) -> bool {
    let name = node.0.as_str();
    match node.1 {
        None => store::symbol_known(index, name, language),
        Some(file) => {
            defined_in_file(index, file, name) || !calls_in_file(index, file, name).is_empty()
        }
    }
}

/// Кратчайший путь. Первый проход идёт только по однозначным переходам; пути нет, но выбор
/// был — второй берёт и функции-тёзки.
fn find(walker: &mut Walker<'_>, from: &Node) -> Walk {
    let is_same = from.0 == walker.to.0 && (walker.to.1.is_none() || from.1 == walker.to.1);
    if is_same {
        return Walk {
            path: Some(Vec::new()),
            ..Walk::default()
        };
    }
    let first = walker.walk(from, false);
    if first.path.is_some() || !first.uncertain {
        return first;
    }
    walker.walk(from, true)
}

/// Точно ли вызов ведёт в `target`: имя единственное либо это вызов без приёмника
/// единственной функции своего файла.
fn is_certain(index: &Index, link: &Link, target: Option<usize>) -> bool {
    let name = link.callee.as_str();
    if store::definition_places(index, name).len() < 2 {
        return true;
    }
    if target != Some(link.at.file) {
        return false;
    }
    let mut own = 0;
    for row in &index.rows(link.at.file).functions {
        if row.name == name {
            own += 1;
        }
    }
    own <= 1
        && is_called_bare(
            without_mark(index.text(link.at.file).as_str()),
            link.line,
            name,
        )
}

/// Имена внутри цепочки, где вызвана могла быть и другая функция с тем же именем. Для
/// языков без записанного приёмника: у 1С адрес вызова даёт граф.
fn uncertain_names(index: &Index, path: &[Link], goal: Option<usize>) -> Vec<Json> {
    let mut out = Vec::new();
    for (at, link) in path.iter().enumerate() {
        // Цель задана именем — подходит любая функция с ним.
        let target = match path.get(at + 1) {
            Some(next) => Some(next.at.file),
            None if goal.is_none() => break,
            None => goal,
        };
        if index.files[link.at.file].language == "bsl" || is_certain(index, link, target) {
            continue;
        }
        if let Some(mut note) = ambiguous_name(index, link.callee.as_str(), false) {
            let text = "Цепочка проходит через имя с несколькими определениями, и вызвана могла быть не та \
                        функция, что продолжает путь. Сверьте файлы соседних звеньев в path.";
            set(&mut note, "note", Json::text(text));
            out.push(Json::Object(note));
        }
    }
    out
}

fn link_json(index: &Index, link: &Link) -> Json {
    let mut out = vec![
        ("caller", Json::text(link.from.0.as_str())),
        ("callee", Json::text(link.callee.as_str())),
        ("line", count(link.line)),
        ("path", Json::text(path_of(index, link.at.file))),
    ];
    if let Some(target) = link.target
        && target != link.at.file
    {
        out.push(("callee_path", Json::text(path_of(index, target))));
    }
    object(out)
}

fn unknown_end(query: &PathQuery, depth: i64, from: bool, to: bool) -> Json {
    let mut names = Vec::new();
    if !from {
        names.push(format!("'{}'", query.from));
    }
    if !to {
        names.push(format!("'{}'", query.to));
    }
    let scope = if query.language.is_some() {
        " (с учётом language=)"
    } else {
        ""
    };
    let hint = format!(
        "{} нет ни среди объявленных функций, ни в графе вызовов{scope}: путь не найдётся \
         ни при какой max_depth. Проверьте точное имя (find_symbol, search_function).",
        names.join(" и ")
    );
    let result = object(vec![
        ("from", Json::text(query.from.as_str())),
        ("to", Json::text(query.to.as_str())),
        ("found", Json::Bool(false)),
        ("path", Json::Array(Vec::new())),
        ("max_depth", Json::Int(depth)),
        ("from_found", Json::Bool(from)),
        ("to_found", Json::Bool(to)),
    ]);
    let mut extra = Vec::new();
    set(&mut extra, "hint", Json::String(hint));
    wrap(result, extra)
}

/// Почему пути нет. Обход мог оборваться — тогда «не найден» значит «не досмотрели».
fn no_path_hint(walk: &Walk) -> &'static str {
    if walk.nodes_capped {
        hints::HINT_PATH_NODES_CAPPED
    } else if walk.depth_exhausted {
        hints::HINT_PATH_DEPTH
    } else {
        hints::HINT_NO_PATH
    }
}

pub fn find_path(source: &Source, query: &PathQuery) -> Json {
    let index = source.index;
    let mut query = query.clone();
    query.from = indexed_symbol(index, query.from.as_str());
    query.to = indexed_symbol(index, query.to.as_str());
    let language = query.language.as_deref();
    let depth = ci_proved::bound(query.max_depth.unwrap_or(5), 1, 10);
    let bsl = source.is_bsl() && allows_bsl(language);
    let from = node_of(index, query.from.as_str(), bsl);
    let to = node_of(index, query.to.as_str(), bsl);
    let from_found = is_known(index, &from, language);
    let to_found = is_known(index, &to, language);
    if !from_found || !to_found {
        return unknown_end(&query, depth, from_found, to_found);
    }
    let mut walker = Walker {
        source: *source,
        language,
        bsl,
        to: to.clone(),
        limit: depth,
        targets: Targets::default(),
        places: HashMap::new(),
        near: None,
    };
    let mut walk = find(&mut walker, &from);
    // Путь отдаётся, только если он годен: шаги идут друг за другом от начала, их не больше глубины.
    if let Some(links) = &walk.path {
        let steps: Vec<(Node, Node)> = links
            .iter()
            .map(|link| (link.from.clone(), link.to.clone()))
            .collect();
        if !crate::paths::is_linked(&steps, &from, usize::try_from(depth).unwrap_or(0)) {
            walk.path = None;
        }
    }
    let mut result = Vec::new();
    set(&mut result, "from", Json::text(query.from.as_str()));
    set(&mut result, "to", Json::text(query.to.as_str()));
    set(&mut result, "found", Json::Bool(walk.path.is_some()));
    set(&mut result, "max_depth", Json::Int(depth));
    set(&mut result, "from_found", Json::Bool(true));
    set(&mut result, "to_found", Json::Bool(true));
    let mut path = Vec::new();
    let mut extra = Vec::new();
    match &walk.path {
        Some(links) => {
            for link in links {
                path.push(link_json(index, link));
            }
            let names = uncertain_names(index, links, to.1);
            if !names.is_empty() {
                set(&mut result, "ambiguous_names", Json::Array(names));
            }
        }
        None => {
            let exhausted = Json::Bool(walk.depth_exhausted);
            set(&mut result, "walk_depth_exhausted", exhausted);
            if walk.nodes_capped {
                set(&mut result, "walk_nodes_capped", Json::Bool(true));
            }
            set(&mut extra, "hint", Json::text(no_path_hint(&walk)));
        }
    }
    set(&mut result, "path", Json::Array(path));
    wrap(Json::Object(result), extra)
}
