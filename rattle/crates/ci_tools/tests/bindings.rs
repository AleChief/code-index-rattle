//! Общие инструменты с привязками языка: поддельные реализации `Bindings` из тестов
//! оригинала (`mcp/tools.rs`, `storage/mod.rs`) и свои.

mod common;

use ci_base::index::{Index, Ref};
use ci_base::segment::Names;
use ci_json::Json;
use ci_tools::bindings::Bindings;
use ci_tools::{Limits, Source, call_sources};
use common::*;
use std::cell::RefCell;
use std::collections::HashMap;

/// Ссылки на вызовы, записанные как `callee`.
fn calls_of(index: &Index, callee: &str) -> Vec<Ref> {
    index.places(Names::Callees, callee)
}

/// Граф привязал `ПродолжитьВызов` и обычный вызов через переменную.
struct ProceedBound;

impl Bindings for ProceedBound {
    fn bound_callees(
        &self,
        _index: &Index,
        _caller_path: &str,
        caller: &str,
    ) -> HashMap<String, (String, String)> {
        let mut out = HashMap::new();
        if caller == "Расш_Цель" || caller == "Вторая" {
            for callee in ["продолжитьвызов", "Перем.Цель"] {
                let target = ("base/М.bsl".to_string(), "Цель".to_string());
                out.insert(callee.to_string(), target);
            }
        }
        out
    }
}

fn proceed_index() -> Index {
    let base = with_functions(code("base/М.bsl", "bsl", ""), &[("Цель", 7)]);
    let extension = with_functions(
        code("ext/М.bsl", "bsl", ""),
        &[("Расш_Цель", 2), ("Обычная", 9), ("Вторая", 12)],
    );
    let calls = [
        ("Расш_Цель", "продолжитьвызов", 3),
        ("Расш_Цель", "Перем.Цель", 4),
        ("Обычная", "продолжитьвызов", 10),
        ("Вторая", "продолжитьвызов", 13),
    ];
    index(vec![base, with_calls(extension, &calls)])
}

#[test]
fn get_callees_names_the_proceed_call_target() {
    let index = proceed_index();
    let args = r#"{"function_name":"Расш_Цель"}"#;
    let answer = ask_with(&index, &ProceedBound, "get_callees", args);
    assert_eq!(str_at(&answer, "result.0.callee"), "продолжитьвызов");
    assert_eq!(str_at(&answer, "result.0.override_target"), "Цель");
    assert_eq!(str_at(&answer, "result.0.callee_path"), "base/М.bsl");
    assert_eq!(int_at(&answer, "result.0.callee_line"), 7);
    assert_eq!(str_at(&answer, "result.1.callee"), "Перем.Цель");
    assert_eq!(str_at(&answer, "result.1.callee_path"), "base/М.bsl");
    assert!(at(&answer, "result.1.override_target").is_null());

    let args = r#"{"function_name":"Обычная"}"#;
    let outside = ask_with(&index, &ProceedBound, "get_callees", args);
    assert_eq!(str_at(&outside, "result.0.callee"), "продолжитьвызов");
    for field in ["callee_path", "callee_line", "override_target"] {
        assert!(at(&outside, "result.0").get(field).is_none(), "{field}");
    }
}

#[test]
fn find_path_follows_the_proceed_call() {
    let index = proceed_index();
    for (from, found) in [("Вторая", true), ("Обычная", false)] {
        let args = format!(r#"{{"from":"{from}","to":"Цель"}}"#);
        let answer = ask_with(&index, &ProceedBound, "find_path", args.as_str());
        assert_eq!(at(&answer, "result.found"), &Json::Bool(found), "{from}");
    }
}

/// Вызов `Объект.Б` из `А` привязан к процедуре `Б` другого файла.
struct ObjectBound;

impl Bindings for ObjectBound {
    fn bound_callees(
        &self,
        _index: &Index,
        _caller_path: &str,
        caller: &str,
    ) -> HashMap<String, (String, String)> {
        let mut out = HashMap::new();
        if caller == "А" {
            let target = ("b.bsl".to_string(), "Б".to_string());
            out.insert("Объект.Б".to_string(), target);
        }
        out
    }
}

fn object_index() -> Index {
    index(vec![
        with_calls(code("a.bsl", "bsl", ""), &[("А", "Объект.Б", 1)]),
        with_calls(code("b.bsl", "bsl", ""), &[("Б", "В", 1)]),
    ])
}

#[test]
fn find_path_follows_a_bound_call() {
    let index = object_index();
    let to_b = r#"{"from":"А","to":"Б","max_depth":3}"#;
    let to_c = r#"{"from":"А","to":"В","max_depth":3}"#;
    assert_eq!(
        at(&ask(&index, "find_path", to_b), "result.found"),
        &Json::Bool(false)
    );
    let one = ask_with(&index, &ObjectBound, "find_path", to_b);
    assert_eq!(len_at(&one, "result.path"), 1);
    assert_eq!(str_at(&one, "result.path.0.caller"), "А");
    // В ответе вызов остаётся таким, как записан.
    assert_eq!(str_at(&one, "result.path.0.callee"), "Объект.Б");
    let two = ask_with(&index, &ObjectBound, "find_path", to_c);
    assert_eq!(len_at(&two, "result.path"), 2);
    assert_eq!(str_at(&two, "result.path.1.caller"), "Б");
    assert_eq!(str_at(&two, "result.path.1.callee"), "В");
}

#[test]
fn call_tree_down_uses_the_bound_name() {
    let index = object_index();
    let args = r#"{"root":"А","max_depth":2}"#;
    let bound = ask_with(&index, &ObjectBound, "get_call_tree", args);
    assert_eq!(edges(&bound), ["1 a.bsl: А -> Б @b.bsl", "2 b.bsl: Б -> В"]);
    // Без привязки вызов с приёмником не разворачивается.
    let raw = ask(&index, "get_call_tree", args);
    assert_eq!(edges(&raw), ["1 a.bsl: А -> Объект.Б"]);
}

/// Рёбра дерева строками вида `1 файл: кто -> кого @файл определения`.
fn edges(answer: &Json) -> Vec<String> {
    let mut out = Vec::new();
    for edge in at(answer, "result.edges").as_array().unwrap() {
        let mut line = format!(
            "{} {}: {} -> {}",
            int_at(edge, "depth"),
            str_at(edge, "path"),
            str_at(edge, "caller"),
            str_at(edge, "callee")
        );
        if edge.get("callee_path").is_some() {
            line.push_str(format!(" @{}", str_at(edge, "callee_path")).as_str());
        }
        out.push(line);
    }
    out
}

/// Файл, вызывающая, вызов как записан, файл определения (пусто — не привязан).
const NAMESAKE_CALLS: [(&str, &str, &str, &str); 21] = [
    ("Start", "Main", "Goods.Fill", "Goods"),
    ("Goods", "Fill", "Prices.Load", "Prices"),
    ("Goods", "Fill", "Fill", "Goods"),
    ("Prices", "Load", "PricesEnd", "Prices"),
    ("Prices", "Load", "Foreign.Fill", "Foreign"),
    ("Prices", "PricesEnd", "Notify", ""),
    ("Foreign", "Fill", "Step", "Foreign"),
    ("Foreign", "Step", "Start.Main", "Start"),
    ("Global", "Notify", "Done", "Global"),
    ("Auto", "Dynamic", "Load", ""),
    ("Namesake", "Fill", "Wrong", "Namesake"),
    ("Namesake", "Load", "Wrong", "Namesake"),
    ("OtherStart", "Run", "Namesake.Fill", "Namesake"),
    ("OtherStart", "RunLoad", "Namesake.Load", "Namesake"),
    ("Pair", "Both", "Goods.Check", "Goods"),
    ("Pair", "Both", "Prices.Check", "Prices"),
    ("Pair", "OnlyGoods", "Goods.Check", "Goods"),
    ("Goods", "Check", "StepGoods", "Goods"),
    ("Goods", "Check", "Shared.End", "Shared"),
    ("Prices", "Check", "StepPrices", "Prices"),
    ("Prices", "Check", "Shared.End", "Shared"),
];

fn last_part(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

struct NamesakeGraph;

impl Bindings for NamesakeGraph {
    fn qualified_callers(&self, index: &Index, name: &str) -> Vec<Ref> {
        let mut out = Vec::new();
        for call in NAMESAKE_CALLS {
            if call.2.ends_with(format!(".{name}").as_str()) {
                out.extend(calls_of(index, call.2));
            }
        }
        out
    }

    fn callers_of_definition(&self, index: &Index, name: &str, path: &str) -> Vec<Ref> {
        let mut out = Vec::new();
        for call in NAMESAKE_CALLS {
            if call.3 == path && last_part(call.2) == name {
                out.extend(calls_of(index, call.2));
            }
        }
        out
    }

    fn bound_callees(
        &self,
        _index: &Index,
        caller_path: &str,
        caller: &str,
    ) -> HashMap<String, (String, String)> {
        let mut out = HashMap::new();
        for call in NAMESAKE_CALLS {
            if call.0 == caller_path && call.1 == caller && !call.3.is_empty() {
                let target = (call.3.to_string(), last_part(call.2).to_string());
                out.insert(call.2.to_string(), target);
            }
        }
        out
    }
}

fn namesake_index() -> Index {
    let mut files: Vec<ci_base::index::FileEntry> = Vec::new();
    for call in NAMESAKE_CALLS {
        for path in [call.0, call.3] {
            if !path.is_empty() && files.iter().all(|file| file.path != path) {
                files.push(code(path, "bsl", ""));
            }
        }
        let at = files.iter().position(|file| file.path == call.0).unwrap();
        files[at] = with_calls(files[at].clone(), &[(call.1, call.2, 1)]);
    }
    index(files)
}

fn namesake_tree(index: &Index, root: &str, direction: &str, depth: i64) -> Json {
    let args = format!(r#"{{"root":"{root}","direction":"{direction}","max_depth":{depth}}}"#);
    ask_with(index, &NamesakeGraph, "get_call_tree", args.as_str())
}

/// Ветви первого уровня: имя и имена детей.
fn branches(answer: &Json) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    for node in at(answer, "result.tree.children").as_array().unwrap() {
        let name = str_at(node, "name").to_string();
        out.push((name, column(node, "children", "name")));
    }
    out
}

fn branch(kids: &[&str]) -> (String, Vec<String>) {
    let mut names = Vec::new();
    for kid in kids {
        names.push(kid.to_string());
    }
    ("Check".to_string(), names)
}

#[test]
fn call_tree_keeps_namesakes_apart() {
    let index = namesake_index();
    let down = namesake_tree(&index, "Main", "callees", 6);
    assert_eq!(
        edges(&down),
        [
            "1 Start: Main -> Fill @Goods",
            "2 Goods: Fill -> Fill",
            "2 Goods: Fill -> Load @Prices",
            "3 Prices: Load -> Fill @Foreign",
            "3 Prices: Load -> PricesEnd",
            "4 Foreign: Fill -> Step",
            "4 Prices: PricesEnd -> Notify",
            "5 Foreign: Step -> Main @Start",
        ]
    );
    // Второй Fill — из другого модуля, а не повтор первого.
    let namesake = at(&down, "result.tree.children.0.children.1.children.0");
    assert_eq!(str_at(namesake, "name"), "Fill");
    assert_eq!(str_at(namesake, "children.0.name"), "Step");

    let up = namesake_tree(&index, "PricesEnd", "callers", 3);
    assert_eq!(
        edges(&up),
        [
            "1 Prices: Load -> PricesEnd",
            "2 Goods: Fill -> Load @Prices",
            "3 Goods: Fill -> Fill",
            "3 Start: Main -> Fill @Goods",
        ]
    );
}

#[test]
fn call_tree_splits_namesakes_of_one_level() {
    let index = namesake_index();
    let down = namesake_tree(&index, "Both", "callees", 2);
    assert_eq!(
        edges(&down),
        [
            "1 Pair: Both -> Check @Goods",
            "1 Pair: Both -> Check @Prices",
            "2 Goods: Check -> End @Shared",
            "2 Prices: Check -> End @Shared",
            "2 Goods: Check -> StepGoods",
            "2 Prices: Check -> StepPrices",
        ]
    );
    assert_eq!(
        branches(&down),
        [
            branch(&["End", "StepGoods"]),
            branch(&["End", "StepPrices"])
        ]
    );
    let up = namesake_tree(&index, "End", "callers", 2);
    assert_eq!(
        edges(&up),
        [
            "1 Goods: Check -> End",
            "1 Prices: Check -> End",
            "2 Pair: Both -> Check @Goods",
            "2 Pair: Both -> Check @Prices",
            "2 Pair: OnlyGoods -> Check @Goods",
        ]
    );
    assert_eq!(
        branches(&up),
        [branch(&["Both", "OnlyGoods"]), branch(&["Both"])]
    );
}

/// Записывает, про какие определения спросили, и ничего не отвечает.
struct Asked {
    seen: RefCell<Vec<(String, String)>>,
}

impl Bindings for Asked {
    fn callers_of_definition(&self, _index: &Index, name: &str, path: &str) -> Vec<Ref> {
        self.seen
            .borrow_mut()
            .push((name.to_string(), path.to_string()));
        Vec::new()
    }

    fn bound_callees(
        &self,
        _index: &Index,
        _caller_path: &str,
        _caller: &str,
    ) -> HashMap<String, (String, String)> {
        let mut out = HashMap::new();
        for (callee, name, path) in [
            ("Goods.Fill", "Fill", "goods.bsl"),
            ("Main", "Main", "start.bsl"),
        ] {
            out.insert(callee.to_string(), (path.to_string(), name.to_string()));
        }
        out
    }
}

#[test]
fn call_tree_walk_opens_only_known_definitions() {
    let goods = with_functions(code("goods.bsl", "bsl", ""), &[("Fill", 1), ("Load", 2)]);
    let namesake = with_functions(
        code("namesake.bsl", "bsl", ""),
        &[("Fill", 1), ("Close", 2)],
    );
    let start = code("start.bsl", "bsl", "");
    let index = index(vec![
        with_calls(start, &[("Main", "Goods.Fill", 1), ("Main", "Close", 1)]),
        with_calls(goods, &[("Fill", "Load", 1), ("Load", "Main", 1)]),
        with_calls(namesake, &[("Fill", "Чужой", 1), ("Close", "Чужой", 1)]),
    ]);
    let asked = Asked {
        seen: RefCell::new(Vec::new()),
    };
    // Вызов без адреса — лист, корень повторно не раскрывается.
    let args = r#"{"root":"Main","max_depth":10}"#;
    let down = ask_with(&index, &asked, "get_call_tree", args);
    assert_eq!(
        edges(&down),
        [
            "1 start.bsl: Main -> Close",
            "1 start.bsl: Main -> Fill @goods.bsl",
            "2 goods.bsl: Fill -> Load",
            "3 goods.bsl: Load -> Main @start.bsl",
        ]
    );
    // Вверх дальше корня спрашиваются вызывающие конкретного определения.
    let args = r#"{"root":"Load","direction":"up","max_depth":3}"#;
    ask_with(&index, &asked, "get_call_tree", args);
    assert_eq!(
        *asked.seen.borrow(),
        [("Fill".to_string(), "goods.bsl".to_string())]
    );
}

/// Процессор 1С без единого подтверждённого вызова.
struct NoCallers;

impl Bindings for NoCallers {
    fn resolved_callers(
        &self,
        _index: &Index,
        _name: &str,
        _accept_path: &dyn Fn(&str) -> bool,
    ) -> Result<Vec<Ref>, String> {
        Ok(Vec::new())
    }
}

#[test]
fn get_callers_reports_unmatched_callee_path_glob() {
    let mut files = vec![
        with_functions(
            code("CommonModules/Б/Ext/Module.bsl", "bsl", ""),
            &[("Выполнить", 1)],
        ),
        with_functions(
            code("CommonModules/А/Ext/Module.bsl", "bsl", ""),
            &[("ВЫПОЛНИТЬ", 1)],
        ),
        with_functions(code("tools/run.py", "python", ""), &[("Выполнить", 1)]),
    ];
    for number in 10..22 {
        let path = format!("CommonModules/М{number}/Ext/Module.bsl");
        files.push(with_functions(
            code(path.as_str(), "bsl", ""),
            &[("Частая", 1)],
        ));
    }
    let index = index(files);
    let run = |name: &str, glob: &str| {
        let args = format!(r#"{{"function_name":"{name}","callee_path_glob":"{glob}"}}"#);
        ask_with(&index, &NoCallers, "get_callers", args.as_str())
    };
    // Опечатка в пути: признак и пути определений 1С в любом регистре имени.
    let typo = run("выполнить", "CommonModules/В/**");
    assert_eq!(at(&typo, "found"), &Json::Bool(true));
    assert_eq!(at(&typo, "callee_path_found"), &Json::Bool(false));
    assert_eq!(int_at(&typo, "definitions_total"), 2);
    assert_eq!(
        column(&typo, "definitions", "path"),
        [
            "CommonModules/А/Ext/Module.bsl",
            "CommonModules/Б/Ext/Module.bsl"
        ]
    );
    assert!(str_at(&typo, "hint").contains("definitions"));
    // Перечень ограничен, полное число — в definitions_total.
    let many = run("Частая", "CommonModules/В/**");
    assert_eq!(int_at(&many, "definitions_total"), 12);
    assert_eq!(len_at(&many, "definitions"), 10);
    // Определение отобрано, вызовов нет: прежняя подсказка, без перечня.
    let unused = run("выполнить", "CommonModules/А/**");
    assert_eq!(at(&unused, "callee_path_found"), &Json::Bool(true));
    assert!(unused.get("definitions").is_none());
    assert!(str_at(&unused, "hint").contains("подтверждённым адресом"));
    // Неизвестное имя: про glob сказать нечего.
    let unknown = run("НетТакой", "CommonModules/А/**");
    assert_eq!(at(&unknown, "found"), &Json::Bool(false));
    assert!(unknown.get("callee_path_found").is_none());
    let plain = ask_with(
        &index,
        &NoCallers,
        "get_callers",
        r#"{"function_name":"НетТакой"}"#,
    );
    assert!(plain.get("callee_path_found").is_none());
}

/// Обработчик `Обработать` привязан к форме и вызывается с квалификатором.
struct Handler {
    /// Подсказка расширения в записи о привязке.
    hint: &'static str,
}

fn event(path: &str, hint: &str) -> Json {
    let mut fields = vec![
        ("caller".to_string(), Json::text("Форма.ПриОткрытии")),
        ("kind".to_string(), Json::text("form_event")),
    ];
    if !path.is_empty() {
        fields.push(("path".to_string(), Json::text(path)));
    }
    if !hint.is_empty() {
        fields.push(("hint".to_string(), Json::text(hint)));
    }
    Json::Object(fields)
}

impl Bindings for Handler {
    fn add_event_xml(&self, _index: &Index, bindings: &mut Vec<Json>) {
        for binding in bindings {
            if let Json::Object(fields) = binding {
                fields.push(("event_xml".to_string(), Json::text("<Event/>")));
            }
        }
    }

    fn indirect_call_hint(&self, _index: &Index, name: &str) -> Option<String> {
        if name == "Обработать" {
            return Some("Есть косвенные ссылки.".to_string());
        }
        None
    }

    fn declarative_callers(&self, _index: &Index, name: &str) -> Vec<Json> {
        if name == "Обработать" {
            return vec![event("forms/Форма.xml", self.hint), event("", self.hint)];
        }
        Vec::new()
    }

    fn function_overrides(&self, _index: &Index, name: &str, path: &str) -> Vec<Json> {
        let mut out = Vec::new();
        let mut size = 0;
        if name == "Обработать" && path == "a.bsl" {
            size = 2;
        }
        if name == "Частая" {
            size = 6;
        }
        while out.len() < size {
            out.push(event("ext/Модуль.bsl", ""));
        }
        out
    }

    fn qualified_callers(&self, index: &Index, name: &str) -> Vec<Ref> {
        let mut out = calls_of(index, format!("Модуль.{name}").as_str());
        // Тот же вызов расширение может назвать дважды, а точный — ещё раз.
        out.extend(out.clone());
        out.extend(calls_of(index, name));
        out
    }

    fn resolved_callers(
        &self,
        index: &Index,
        name: &str,
        accept_path: &dyn Fn(&str) -> bool,
    ) -> Result<Vec<Ref>, String> {
        if name == "Сбой" {
            return Err("граф не построен".to_string());
        }
        if accept_path("a.bsl") {
            return Ok(calls_of(index, format!("Модуль.{name}").as_str()));
        }
        Ok(Vec::new())
    }
}

fn handler_index() -> Index {
    let text = "Процедура Обработать()\nКонецПроцедуры\n";
    let a = with_functions(
        code("a.bsl", "bsl", text),
        &[("Обработать", 1), ("Частая", 2)],
    );
    index(vec![
        with_calls(a, &[("Начало", "Обработать", 5)]),
        with_calls(
            with_functions(code("b.bsl", "bsl", ""), &[("Обработать", 3)]),
            &[("Другая", "Модуль.Обработать", 9)],
        ),
    ])
}

const PLAIN: Handler = Handler { hint: "" };

#[test]
fn get_callers_adds_qualified_calls_and_platform_bindings() {
    let index = handler_index();
    let args = r#"{"function_name":"Обработать"}"#;
    let answer = ask_with(&index, &PLAIN, "get_callers", args);
    // Точные вызовы, затем вызовы с квалификатором, затем привязки.
    assert_eq!(
        column(&answer, "result", "caller"),
        ["Начало", "Другая", "Форма.ПриОткрытии", "Форма.ПриОткрытии"]
    );
    let hint = str_at(&answer, "hint");
    assert!(
        hint.starts_with("Часть записей — декларативные привязки"),
        "{hint}"
    );
    assert!(hint.ends_with(" Есть косвенные ссылки."), "{hint}");
    // Имя носят два определения 1С: сервер подсказывает callee_path_glob.
    assert_eq!(int_at(&answer, "ambiguous_name.definitions_total"), 2);
    assert!(str_at(&answer, "ambiguous_name.note").contains("callee_path_glob"));
    assert!(at(&answer, "result.2.event_xml").is_null());

    let args = r#"{"function_name":"Обработать","include_event_xml":true}"#;
    let with_xml = ask_with(&index, &PLAIN, "get_callers", args);
    assert_eq!(str_at(&with_xml, "result.2.event_xml"), "<Event/>");
}

#[test]
fn get_callers_filters_and_limits_bindings() {
    let index = handler_index();
    // Привязка без пути отбор по пути не проходит.
    let args = r#"{"function_name":"Обработать","path_glob":"forms/**"}"#;
    let forms = ask_with(&index, &PLAIN, "get_callers", args);
    assert_eq!(column(&forms, "result", "path"), ["forms/Форма.xml"]);
    // Общий предел: место привязок — после вызовов.
    let args = r#"{"function_name":"Обработать","limit":3}"#;
    let three = ask_with(&index, &PLAIN, "get_callers", args);
    assert_eq!(len_at(&three, "result"), 3);
    assert_eq!(int_at(&three, "total"), 4);
    assert_eq!(int_at(&three, "limit"), 3);
    assert_eq!(at(&three, "truncated"), &Json::Bool(true));
    assert!(str_at(&three, "hint").starts_with("Показаны первые N вызывателей"));
    let args = r#"{"function_name":"Обработать","limit":1}"#;
    let one = ask_with(&index, &PLAIN, "get_callers", args);
    assert_eq!(column(&one, "result", "caller"), ["Начало"]);
    // Язык запроса не 1С: ни вызовов с квалификатором, ни косвенной подсказки.
    let args = r#"{"function_name":"Обработать","language":"python"}"#;
    let python = ask_with(&index, &PLAIN, "get_callers", args);
    assert_eq!(len_at(&python, "result"), 2);
    assert!(!str_at(&python, "hint").contains("косвенные"));
}

#[test]
fn get_callers_of_one_definition() {
    let index = handler_index();
    let args = r#"{"function_name":"Обработать","callee_path_glob":"a.bsl"}"#;
    let answer = ask_with(&index, &PLAIN, "get_callers", args);
    // Привязки и неоднозначность имени здесь не показываются.
    assert_eq!(column(&answer, "result", "caller"), ["Другая"]);
    assert_eq!(str_at(&answer, "hint"), "Есть косвенные ссылки.");
    assert!(answer.get("ambiguous_name").is_none());
    let args = r#"{"function_name":"Обработать","callee_path_glob":"a.bsl","path_glob":"c/**"}"#;
    let outside = ask_with(&index, &PLAIN, "get_callers", args);
    assert_eq!(len_at(&outside, "result"), 0);
    let args = r#"{"function_name":"Сбой","callee_path_glob":"a.bsl"}"#;
    let failed = ask_with(&index, &PLAIN, "get_callers", args);
    assert_eq!(str_at(&failed, "error"), "get_callers: граф не построен");
    let args = r#"{"function_name":"Сбой","callee_path_glob":"a.bsl","language":"python"}"#;
    let python = ask_with(&index, &PLAIN, "get_callers", args);
    let text = "callee_path_glob поддерживается только для BSL";
    assert_eq!(str_at(&python, "error"), text);
    // У репозитория без языка 1С отказ тот же, с `language` и без него.
    for args in [
        r#"{"function_name":"Сбой","callee_path_glob":"a.bsl"}"#,
        r#"{"function_name":"Сбой","callee_path_glob":"a.bsl","language":"bsl"}"#,
    ] {
        let plain = ask(&index, "get_callers", args);
        assert_eq!(str_at(&plain, "error"), text);
    }
}

#[test]
fn get_function_lists_overrides() {
    let index = handler_index();
    let two = ask_with(&index, &PLAIN, "get_function", r#"{"name":"Обработать"}"#);
    assert_eq!(str_at(&two, "result.0.path"), "a.bsl");
    assert_eq!(len_at(&two, "result.0.extension_overrides"), 2);
    let record = at(&two, "result.0");
    assert!(record.get("extension_overrides_truncated").is_none());
    // Омоним из другого модуля.
    assert!(at(&two, "result.1").get("extension_overrides").is_none());
    let many = ask_with(&index, &PLAIN, "get_function", r#"{"name":"Частая"}"#);
    assert_eq!(len_at(&many, "result.0.extension_overrides"), 5);
    let cut = at(&many, "result.0.extension_overrides_truncated");
    assert_eq!(cut, &Json::Bool(true));
}

#[test]
fn searches_hint_at_platform_bindings() {
    let index = handler_index();
    let calls = [
        ("search_function", r#"{"query":"Обработать"}"#),
        ("find_symbol", r#"{"name":"Обработать"}"#),
        ("grep_code", r#"{"regex":"Обработать"}"#),
        ("grep_body", r#"{"pattern":"Обработать"}"#),
        ("grep_body", r#"{"regex":"Обработать"}"#),
    ];
    let own = "У «Обработать» есть привязка вне кода: процедуру выполняет платформа по записи в \
               описании объекта, вызова в коде нет. Кто и по какому событию — \
               get_callers(function_name='Обработать').";
    let named = Handler {
        hint: "Смотрите обработчики формы.",
    };
    let next =
        "У «Обработать» есть привязка вне кода, вызова в коде нет. Смотрите обработчики формы.";
    for (tool, args) in calls {
        let answer = ask_with(&index, &PLAIN, tool, args);
        assert_eq!(str_at(&answer, "hint"), own, "{tool}");
        let answer = ask_with(&index, &named, tool, args);
        assert_eq!(str_at(&answer, "hint"), next, "{tool}");
        let answer = ask(&index, tool, args);
        assert!(answer.get("hint").is_none(), "{tool}");
    }
    // Не голое имя и буквальный поиск grep_code: о чём спросить, неизвестно.
    for (tool, args) in [
        ("grep_code", r#"{"regex":"Обработать\\("}"#),
        ("grep_code", r#"{"pattern":"Обработать"}"#),
        ("search_class", r#"{"query":"Обработать"}"#),
    ] {
        let answer = ask_with(&index, &PLAIN, tool, args);
        assert!(!str_at(&answer, "hint").contains("привязка"), "{tool}");
    }
}

#[test]
fn a_set_of_repos_keeps_bindings_apart() {
    let index = handler_index();
    let sources = [
        Source {
            alias: "with",
            index: &index,
            bindings: &PLAIN,
            language: None,
        },
        Source {
            alias: "without",
            index: &index,
            bindings: &ci_tools::bindings::NoBindings,
            language: None,
        },
    ];
    let args = json(r#"{"name":"Обработать","repos":["with","without"]}"#);
    let reply = call_sources(&sources, "find_symbol", &args, &Limits::standard());
    let answer = json(reply.text.as_str());
    let hint = str_at(&answer, "result.repos.0.payload.hint");
    assert!(hint.contains("есть привязка вне кода"), "{}", reply.text);
    assert!(at(&answer, "result.repos.1.payload.hint").is_null());
}

/// Обработчик события: вызова в коде нет, вверх по дереву ведёт только привязка.
struct Events;

impl Bindings for Events {
    fn declarative_callers(&self, _index: &Index, name: &str) -> Vec<Json> {
        if name == "Конец" {
            return vec![event("form.bsl", ""), event("нет.xml", "")];
        }
        Vec::new()
    }

    fn bindings_of_definition(&self, _index: &Index, name: &str, path: &str) -> Vec<Json> {
        match (name, path) {
            ("Середина", "m.bsl") => vec![event("form.bsl", "")],
            // Источник привязки не нашёлся в индексе — путь пуст.
            ("Форма.ПриОткрытии", "") => vec![event("form.bsl", "")],
            _ => Vec::new(),
        }
    }
}

#[test]
fn call_tree_up_adds_platform_bindings() {
    let index = index(vec![
        code("form.bsl", "bsl", ""),
        with_calls(code("m.bsl", "bsl", ""), &[("Середина", "Конец", 4)]),
    ]);
    let args = r#"{"root":"Конец","direction":"callers","max_depth":3}"#;
    let answer = ask_with(&index, &Events, "get_call_tree", args);
    assert_eq!(
        edges(&answer),
        [
            "1 m.bsl: Середина -> Конец",
            "1 : Форма.ПриОткрытии -> Конец",
            "1 form.bsl: Форма.ПриОткрытии -> Конец",
            "2 form.bsl: Форма.ПриОткрытии -> Середина @m.bsl",
            "2 form.bsl: Форма.ПриОткрытии -> Форма.ПриОткрытии",
        ]
    );
    // Строки у такой привязки нет.
    assert!(at(&answer, "result.edges.1").get("line").is_none());
    assert!(at(&answer, "result.edges.1").get("path").is_none());
}

/// Обработчики по имени: одному его код отдаёт строкой, другого назначает форма, третьему —
/// и то и другое.
struct Callbacks;

impl Bindings for Callbacks {
    fn declarative_callers(&self, _index: &Index, name: &str) -> Vec<Json> {
        let named = Json::Object(vec![
            ("caller".to_string(), Json::text("Назначает")),
            ("kind".to_string(), Json::text("callback_binding")),
            ("path".to_string(), Json::text("a.bsl")),
        ]);
        match name {
            "Строкой" => vec![named],
            "Формой" => vec![event("form.bsl", "")],
            "Обоими" => vec![event("form.bsl", ""), named],
            _ => Vec::new(),
        }
    }
}

fn callbacks_index() -> Index {
    let names = ["Строкой", "Формой", "Обоими"];
    let text = names.map(|name| format!("{name}()\n")).concat();
    let functions = [(names[0], 1), (names[1], 2), (names[2], 3)];
    index(vec![with_functions(
        code("a.bsl", "bsl", text.as_str()),
        &functions,
    )])
}

/// О имени, отданном строкой, поиски молчат: их ответ тот же, что без привязок.
#[test]
fn searches_do_not_mention_callbacks() {
    let index = callbacks_index();
    for (tool, key) in [
        ("find_symbol", "name"),
        ("search_function", "query"),
        ("grep_body", "pattern"),
        ("grep_code", "regex"),
    ] {
        let args = |name: &str| format!(r#"{{"{key}":"{name}"}}"#);
        let answer = ask_with(&index, &Callbacks, tool, args("Строкой").as_str());
        let plain = ask(&index, tool, args("Строкой").as_str());
        assert_eq!(answer.to_text(), plain.to_text(), "{tool}");
        for name in ["Формой", "Обоими"] {
            let answer = ask_with(&index, &Callbacks, tool, args(name).as_str());
            let hint = str_at(&answer, "hint");
            let want = format!("У «{name}» есть привязка вне кода: процедуру выполняет платформа");
            assert!(hint.starts_with(want.as_str()), "{tool}: {hint}");
        }
    }
}

/// Подсказка `get_callers` говорит о тех видах записей, которые есть в ответе.
#[test]
fn get_callers_explains_callbacks() {
    let index = callbacks_index();
    let declared = "Часть записей — декларативные привязки";
    let named = "Записи callback_binding — не вызовы: имя процедуры отдано платформе строкой";
    for (name, extra, has_declared, has_named) in [
        ("Формой", "", true, false),
        ("Строкой", "", false, true),
        ("Обоими", "", true, true),
        // На странице осталась только запись, отданная строкой.
        ("Обоими", r#","offset":1"#, false, true),
    ] {
        let args = format!(r#"{{"function_name":"{name}"{extra}}}"#);
        let answer = ask_with(&index, &Callbacks, "get_callers", args.as_str());
        let hint = str_at(&answer, "hint");
        assert_eq!(hint.contains(declared), has_declared, "{args}: {hint}");
        assert_eq!(hint.contains(named), has_named, "{args}: {hint}");
    }
    // Без таких записей текст прежний до буквы.
    let answer = ask_with(
        &index,
        &Callbacks,
        "get_callers",
        r#"{"function_name":"Формой"}"#,
    );
    let want = "Часть записей — декларативные привязки (поле kind): вызова в коде у них нет, \
                процедуру выполняет платформа по записи в описании объекта. Строка привязки — в \
                файле из поля path.";
    assert_eq!(str_at(&answer, "hint"), want);
}
