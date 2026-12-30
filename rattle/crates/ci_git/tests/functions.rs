//! Случаи из тестов `git_tools/changed_functions.rs` оригинала.

mod common;

use ci_base::index::{FileEntry, Index, Ref};
use ci_base::types::{ParsedCall, ParsedFunction};
use ci_git::GitRepo;
use ci_git::clock::Clock;
use ci_git::entry_points::{Limits, NODE_CAP, is_binding_of, section};
use ci_git::functions::{Declaration, Hunk, Span, map_changes, parse_hunks};
use ci_json::Json;
use ci_tools::bindings::Bindings;
use common::writer::two_versions;
use common::{Folder, ask, at, json, str_at};

fn decl(name: &str, start: usize, end: usize) -> Declaration {
    Declaration {
        name: name.to_string(),
        qualified_name: None,
        line_start: start,
        line_end: end,
    }
}

fn hunk(old: Option<(usize, usize)>, new: Option<(usize, usize)>) -> Hunk {
    let span = |side: Option<(usize, usize)>| match side {
        Some((start, end)) => Some(Span { start, end }),
        None => None,
    };
    Hunk {
        old: span(old),
        new: span(new),
    }
}

#[test]
fn bindings_point_to_the_module_or_its_form() {
    let module = "Catalogs/A/Forms/F/Ext/Form/Module.bsl";
    let form = json(r#"{"kind":"form_binding","path":"Catalogs/A/Forms/F/Ext/Form.xml"}"#);
    let edt = json(r#"{"kind":"form_binding","path":"Catalogs/A/Forms/F/Form.form"}"#);
    let near = json(r#"{"kind":"subscription","path":"CommonModules/M/Ext/Other.xml"}"#);
    let common = json(r#"{"kind":"subscription","path":"CommonModules/M/Ext/Module.bsl"}"#);
    let vague = json(r#"{"kind":"form_binding_ambiguous"}"#);
    let cases = [
        (&form, "form_binding", module, true),
        (
            &form,
            "form_binding",
            "Catalogs/A/Forms/G/Ext/Form/Module.bsl",
            false,
        ),
        (&edt, "form_binding", "Catalogs/A/Forms/F/Module.bsl", true),
        (
            &common,
            "subscription",
            "CommonModules/M/Ext/Module.bsl",
            true,
        ),
        (
            &common,
            "subscription",
            "CommonModules/N/Ext/Module.bsl",
            false,
        ),
        // Соседнее описание подтверждает только привязку формы.
        (
            &near,
            "subscription",
            "CommonModules/M/Ext/Module.bsl",
            false,
        ),
        (&vague, "form_binding_ambiguous", module, false),
    ];
    for (binding, kind, module, wanted) in cases {
        let found = is_binding_of(binding, kind, module);
        assert_eq!(found, wanted, "{} {module}", binding.to_text());
    }
}

#[test]
fn hunk_headers_keep_both_sides() {
    let patch =
        "diff --git a/x b/x\n@@ -3,2 +3 @@ Процедура\n-a\n@@ -10,0 +11,4 @@\n@@ -20 +0,0 @@\n";
    assert_eq!(
        parse_hunks(patch),
        [
            hunk(Some((3, 4)), Some((3, 3))),
            hunk(None, Some((11, 14))),
            hunk(Some((20, 20)), None),
        ]
    );
}

#[test]
fn changes_map_to_both_sides_of_the_diff() {
    let old = [
        decl("Один", 1, 5),
        decl("Удалить", 7, 9),
        decl("Нетронутая", 11, 13),
    ];
    let new = [
        decl("ОДИН", 1, 6),
        decl("Нетронутая", 8, 10),
        decl("Новая", 12, 14),
    ];
    let hunks = [
        hunk(Some((3, 3)), Some((3, 4))),
        hunk(Some((6, 9)), None),
        hunk(None, Some((11, 14))),
        hunk(None, Some((11, 11))),
    ];
    let (changed, outside) = map_changes("m.bsl", None, &old, &new, &hunks, true);
    let mut found = Vec::new();
    for item in &changed {
        found.push((item.name.as_str(), item.change));
    }
    assert_eq!(
        found,
        [
            ("ОДИН", "modified"),
            ("Удалить", "deleted"),
            ("Новая", "added")
        ]
    );
    assert_eq!(changed[1].lines, None);
    assert_eq!(changed[1].old_lines, Some(Span { start: 7, end: 9 }));
    assert_eq!(changed[2].old_lines, None);
    assert_eq!(outside, 1);
    // В языках, где регистр важен, его смена — удаление и добавление.
    let (strict, _) = map_changes("m.py", None, &old, &new, &hunks, false);
    assert!(
        strict
            .iter()
            .any(|f| f.name == "Один" && f.change == "deleted")
    );
    assert!(
        strict
            .iter()
            .any(|f| f.name == "ОДИН" && f.change == "added")
    );
}

#[test]
fn module_level_edits_and_renamed_procedures() {
    let old = [decl("Старое", 3, 5)];
    let new = [decl("Новое", 3, 5)];
    let edit = [hunk(Some((3, 3)), Some((3, 3)))];
    let (changed, outside) = map_changes("n.bsl", Some("o.bsl"), &old, &new, &edit, true);
    assert_eq!(
        (changed[0].name.as_str(), changed[0].change),
        ("Новое", "added")
    );
    assert_eq!(
        (changed[1].name.as_str(), changed[1].change),
        ("Старое", "deleted")
    );
    assert!(
        changed
            .iter()
            .all(|f| f.old_path.as_deref() == Some("o.bsl"))
    );
    assert_eq!((changed.len(), outside), (2, 0));
    let comment = [hunk(Some((1, 1)), Some((1, 1)))];
    let (none, outside) = map_changes("n.bsl", None, &old, &old, &comment, true);
    assert_eq!((none.len(), outside), (0, 1));
}

#[test]
fn a_range_reports_procedures_from_both_revisions() {
    let folder = Folder::new("range");
    let empty = |name: &str| format!("Процедура {name}()\nКонецПроцедуры\n");
    let filled = |name: &str| format!("Процедура {name}()\n\tА = 7;\nКонецПроцедуры\n\n");
    let one = format!(
        "Процедура Один()\n\tА = 1;\nКонецПроцедуры\n\n{}",
        empty("Два")
    );
    let b = format!(
        "{}\n{}{}{}",
        empty("Один"),
        filled("Семь"),
        filled("Восемь"),
        filled("Девять")
    );
    let two = format!(
        "// шапка\nПроцедура Один()\n\tА = 2;\nКонецПроцедуры\n\n{}",
        empty("Три")
    );
    let c = format!("{b}\n{}", empty("Четыре"));
    two_versions(
        &folder,
        "a/.git",
        &[
            ("A.bsl", one.as_bytes()),
            ("B.bsl", b.as_bytes()),
            ("D.bsl", empty("Шесть").as_bytes()),
            ("notes.txt", b"x\n"),
        ],
        &[
            ("A.bsl", two.as_bytes()),
            ("C.bsl", c.as_bytes()),
            ("E.bsl", "Функция Пять()\nКонецФункции\n".as_bytes()),
            ("notes.txt", b"y\n"),
        ],
    );
    let root = folder.at("a");
    let args = r#"{"repo":"demo","from":"HEAD~1","include_entry_points":true}"#;
    let answer = ask(&root, "git_changed_functions", args);
    let mut found = Vec::new();
    for item in at(&answer, "functions").as_array().unwrap() {
        let name = str_at(item, "name");
        found.push(format!(
            "{} {name} {}",
            str_at(item, "path"),
            str_at(item, "change")
        ));
    }
    // Одноимённая «Один» переименованного модуля C не задета.
    assert_eq!(
        found,
        [
            "A.bsl Один modified",
            "A.bsl Два deleted",
            "A.bsl Три added",
            "C.bsl Четыре added",
            "D.bsl Шесть deleted",
            "E.bsl Пять added",
        ]
    );
    assert_eq!(str_at(&answer, "functions.3.old_path"), "B.bsl");
    assert_eq!(at(&answer, "files_truncated").as_bool(), Some(false));
    assert_eq!(str_at(&answer, "changes_outside_functions.0.path"), "A.bsl");
    assert_eq!(str_at(&answer, "files_skipped.0.path"), "notes.txt");
    assert_eq!(at(&answer, "entry_points.supported").as_bool(), Some(false));

    let answer = ask(&root, "git_changed_functions", r#"{"repo":"demo"}"#);
    assert_eq!(at(&answer, "empty_range").as_bool(), Some(true));
    assert_eq!(at(&answer, "functions_total").as_i64(), Some(0));
    assert!(answer.get("entry_points").is_none());
    let args = r#"{"repo":"demo","from":"нет-такой-ревизии"}"#;
    assert!(
        ask(&root, "git_changed_functions", args)
            .get("error")
            .is_some()
    );
}

/// Граф вызовов, заданный списком: вызываемая, файл определения, вызывающая.
struct Graph;

const FORM: &str = "F/Ext/Form/Module.bsl";
const EDGES: [(&str, &str, &str); 3] = [
    ("Изменённая", "A/Module.bsl", "ПриОткрытии"),
    ("ЕщёОдна", "A/Module.bsl", "ПриОткрытии"),
    ("Изменённая", "B/Module.bsl", "Чужая"),
];

impl Bindings for Graph {
    fn declarative_callers(&self, _index: &Index, name: &str) -> Vec<Json> {
        let binding = match name {
            "ПриОткрытии" => {
                r#"{"kind":"form_binding","caller":"Форма","path":"F/Ext/Form.xml"}"#
            }
            "Общая" => r#"{"kind":"subscription","caller":"Подписка","path":"X.xml"}"#,
            _ => return Vec::new(),
        };
        vec![json(binding)]
    }

    fn resolved_callers(
        &self,
        index: &Index,
        name: &str,
        accept_path: &dyn Fn(&str) -> bool,
    ) -> Result<Vec<Ref>, String> {
        let file = index.find(FORM).unwrap();
        let mut found = Vec::new();
        for (item, (callee, path, _)) in EDGES.iter().enumerate() {
            if *callee == name && accept_path(path) {
                found.push(Ref { file, item });
            }
        }
        Ok(found)
    }
}

fn walked_index() -> Index {
    let mut files = Vec::new();
    for (path, names) in [
        ("A/Module.bsl", &["Изменённая", "ЕщёОдна"][..]),
        ("B/Module.bsl", &["Изменённая"][..]),
        (FORM, &["ПриОткрытии", "Чужая"][..]),
        ("G/Module.bsl", &["Общая"][..]),
        ("H/Module.bsl", &["Общая"][..]),
    ] {
        let mut file = FileEntry::default();
        file.path = path.to_string();
        file.language = "bsl".to_string();
        for name in names {
            let function = ParsedFunction {
                name: name.to_string(),
                ..ParsedFunction::default()
            };
            file.parsed.functions.push(function);
        }
        if path == FORM {
            for (callee, _, caller) in EDGES {
                let (caller, callee) = (caller.to_string(), callee.to_string());
                file.parsed.calls.push(ParsedCall {
                    caller,
                    callee,
                    line: 1,
                });
            }
        }
        files.push(file);
    }
    Index::build(String::new(), files)
}

fn depth(depth: usize) -> Limits {
    Limits {
        depth,
        nodes: NODE_CAP,
        clock: Clock::default(),
    }
}

#[test]
fn the_entry_walk_keeps_homonyms_apart_and_reports_limits() {
    let index = walked_index();
    let repo = GitRepo {
        alias: "demo",
        index: &index,
        git_path: None,
        language: "bsl",
        bindings: &Graph,
        modules: &[],
    };
    let start = |path: &str, name: &str| (path.to_string(), name.to_string());
    let starts = [
        start("A/Module.bsl", "Изменённая"),
        start("G/Module.bsl", "Общая"),
        start("Z/Module.bsl", "Удалённая"),
    ];
    let found = section(&repo, &starts, &depth(3), false);
    assert_eq!(
        at(&found, "entry_points_total").as_i64(),
        Some(1),
        "{}",
        found.to_text()
    );
    assert_eq!(str_at(&found, "entry_points.0.name"), "ПриОткрытии");
    assert_eq!(
        str_at(&found, "entry_points.0.changed"),
        "A/Module.bsl::Изменённая"
    );
    assert_eq!(at(&found, "entry_points.0.depth").as_i64(), Some(1));
    // «Чужая» вызывает одноимённую процедуру модуля B и в обход не попала.
    assert_eq!(at(&found, "nodes_visited").as_i64(), Some(3));
    // У «Общая» два определения, привязка указывает на описание подписки.
    assert_eq!(at(&found, "unconfirmed_bindings").as_i64(), Some(1));
    assert_eq!(at(&found, "incomplete").as_bool(), Some(true));
    assert_eq!(str_at(&found, "not_in_index.0"), "Z/Module.bsl::Удалённая");

    let shared = [starts[0].clone(), start("A/Module.bsl", "ЕщёОдна")];
    let found = section(&repo, &shared, &depth(3), false);
    assert_eq!(
        at(&found, "entry_points_total").as_i64(),
        Some(2),
        "{}",
        found.to_text()
    );
    assert_eq!(
        str_at(&found, "entry_points.1.changed"),
        "A/Module.bsl::ЕщёОдна"
    );

    let shallow = section(&repo, &starts[..1], &depth(0), false);
    assert_eq!(at(&shallow, "depth_exhausted").as_bool(), Some(true));
    assert_eq!(at(&shallow, "entry_points_total").as_i64(), Some(0));
}

/// Обработчик, имя которого код отдаёт платформе строкой. Процедура «После» есть в модулях A, B и G, назначены первые
/// две; последняя запись — сводка о непоказанных назначениях.
struct Callbacks;

fn callback(file: &str) -> Json {
    json(&format!(
        r#"{{"kind":"callback_binding","caller":"Новый ОписаниеОповещения(\"После\") в Начать{file}","callee":"После","path":"{FORM}","line":3,"definition":"{file}/Module.bsl"}}"#
    ))
}

impl Bindings for Callbacks {
    fn declarative_callers(&self, _index: &Index, _name: &str) -> Vec<Json> {
        let rest = r#"{"kind":"callback_binding","caller":"всего назначений 3, показано 2","callee":"После","hint":"grep_code"}"#;
        vec![callback("A"), callback("B"), json(rest)]
    }

    fn indexed_entry_points(&self, _index: &Index, path: &str, _name: &str) -> Vec<Json> {
        match path {
            "A/Module.bsl" => vec![callback("A")],
            "B/Module.bsl" => vec![callback("B")],
            _ => Vec::new(),
        }
    }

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
fn a_handler_named_by_a_string_is_an_entry_point_of_its_own_module() {
    let mut files = Vec::new();
    for path in ["A/Module.bsl", "B/Module.bsl", "G/Module.bsl", FORM] {
        let mut file = FileEntry::default();
        file.path = path.to_string();
        file.language = "bsl".to_string();
        file.parsed.functions.push(ParsedFunction {
            name: "После".to_string(),
            ..ParsedFunction::default()
        });
        files.push(file);
    }
    let index = Index::build(String::new(), files);
    let repo = GitRepo {
        alias: "demo",
        index: &index,
        git_path: None,
        language: "bsl",
        bindings: &Callbacks,
        modules: &[],
    };
    // Форма здесь — файл, где стоит назначение, а не обработчик.
    for (path, caller) in [
        ("A/Module.bsl", Some("НачатьA")),
        ("G/Module.bsl", None),
        (FORM, None),
    ] {
        let starts = [(path.to_string(), "После".to_string())];
        let found = section(&repo, &starts, &depth(3), false);
        let text = found.to_text();
        let count = |name: &str| at(&found, name).as_i64();
        assert_eq!(count("unconfirmed_bindings"), Some(0), "{text}");
        assert_eq!(at(&found, "incomplete").as_bool(), Some(false), "{text}");
        let total = i64::from(caller.is_some());
        assert_eq!(count("entry_points_total"), Some(total), "{text}");
        assert_eq!(count("no_known_callers_total"), Some(1 - total), "{text}");
        if let Some(caller) = caller {
            assert_eq!(str_at(&found, "entry_points.0.path"), path);
            assert_eq!(str_at(&found, "entry_points.0.kind"), "callback_binding");
            assert!(str_at(&found, "entry_points.0.binding").ends_with(caller));
        }
    }
}
