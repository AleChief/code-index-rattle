//! Никакие аргументы не должны ронять процесс: паника инструмента убивает весь сервер.
//!
//! Аргументы собирает генератор с постоянным зерном. Проверяется, что каждый вызов
//! вернулся и что ответ — JSON, а отказ — непустой текст.

mod common;
#[path = "common/fixtures.rs"]
mod fixtures;

use ci_base::index::{Index, Ref};
use ci_json::Json;
use ci_tools::bindings::{Bindings, NoBindings};
use ci_tools::{Limits, Repo, Source, call_sources, specs};
use std::collections::HashMap;

/// Генератор xorshift: одна и та же последовательность при каждом запуске.
struct Dice {
    state: u64,
}

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        (self.state % sides as u64) as usize
    }
}

const KEYS: [&str; 30] = [
    "query",
    "name",
    "names",
    "function_name",
    "symbol",
    "path",
    "path_glob",
    "path_prefix",
    "pattern",
    "regex",
    "glob",
    "language",
    "limit",
    "from",
    "to",
    "root",
    "direction",
    "max_depth",
    "depth",
    "max_nodes",
    "max_response_bytes",
    "file_id",
    "module",
    "line_start",
    "line_end",
    "context_lines",
    "callee_path_glob",
    "include_event_xml",
    "brief",
    "нет такого ключа",
];

const TEXTS: [&str; 46] = [
    "",
    " ",
    "*",
    "**",
    "**/*",
    "*.py",
    "{a,b}",
    "{",
    "}{",
    "{{{,},},}",
    "[",
    "[^",
    "[]a]",
    "[z-a]",
    "\\",
    "(",
    ")",
    "(?i)",
    "(a*)*b",
    "a{1000}{1000}",
    "a{2,1}",
    "^$",
    "$",
    "\\p{Greek}",
    "\\xZZ",
    ".*",
    "\"",
    "\"незакрытая",
    "a OR",
    "NEAR(a b, 5)",
    "a:b",
    "-",
    "..",
    "../../etc/passwd",
    "/",
    "./a",
    "\u{0}",
    "\u{feff}",
    "и\u{306}",
    "İ",
    "🙂",
    "up",
    "down",
    "both",
    "python",
    "bsl",
];

const NUMBERS: [i64; 14] = [
    0,
    1,
    2,
    3,
    20,
    500,
    501,
    1000,
    65_536,
    -1,
    4_294_967_296,
    i64::MAX,
    i64::MIN,
    i64::MAX - 1,
];

/// Имена и пути из самих репозиториев, целиком и кусками.
fn words(repos: &[Repo]) -> Vec<String> {
    let mut out = Vec::new();
    for text in TEXTS {
        out.push(text.to_string());
    }
    for repo in repos {
        for at in 0..repo.index.files.len() {
            let file = repo.index.entry(at).unwrap();
            out.push(file.path.clone());
            for function in &file.parsed.functions {
                out.push(function.name.clone());
                out.push(function.name.to_uppercase());
                let half = function.name.chars().count() / 2;
                out.push(function.name.chars().take(half).collect());
            }
            for class in &file.parsed.classes {
                out.push(class.name.clone());
            }
            for call in &file.parsed.calls {
                out.push(call.callee.clone());
            }
        }
    }
    out.push("я".repeat(3000));
    out.push("(".repeat(2000));
    out.push("{a,".repeat(2000));
    out.push("a ".repeat(2000));
    out
}

fn value(dice: &mut Dice, words: &[String]) -> Json {
    match dice.roll(12) {
        0..=5 => Json::text(words[dice.roll(words.len())].as_str()),
        6..=8 => Json::Int(NUMBERS[dice.roll(NUMBERS.len())]),
        9 => Json::Bool(dice.roll(2) == 0),
        10 => Json::Null,
        _ => match dice.roll(5) {
            0 => Json::Float(f64::MAX),
            1 => Json::Float(-0.5),
            2 => Json::Array(vec![Json::Int(1), Json::Null]),
            3 => Json::Object(vec![("a".to_string(), Json::Null)]),
            _ => Json::Array(Vec::new()),
        },
    }
}

/// Аргументы: обычно все ключи инструмента из схемы на месте, иногда — что попало.
fn arguments(dice: &mut Dice, schema: &Json, words: &[String]) -> Json {
    let mut fields: Vec<(String, Json)> = Vec::new();
    match dice.roll(20) {
        0 => {}
        1 => fields.push(("repo".to_string(), value(dice, words))),
        2 => fields.push(("repos".to_string(), value(dice, words))),
        3 => {
            let mut aliases = Vec::new();
            for alias in ["mix", "onec", "mini", "mix", "нет"] {
                if dice.roll(3) > 0 {
                    aliases.push(Json::text(alias));
                }
            }
            fields.push(("repos".to_string(), Json::Array(aliases)));
        }
        4..=9 => fields.push(("repo".to_string(), Json::text("onec"))),
        _ => fields.push(("repo".to_string(), Json::text("mix"))),
    }
    let known = match schema.get("properties") {
        Some(Json::Object(known)) => known.as_slice(),
        _ => &[],
    };
    let required = match schema.get("required") {
        Some(required) => required.to_text(),
        None => String::new(),
    };
    for (key, rule) in known {
        // Без обязательного ключа и с ключом массового режима вызов кончится отказом.
        let needed = required.contains(format!("\"{key}\"").as_str());
        let skipped = dice.roll(if needed { 20 } else { 3 }) == 0;
        let bulk = key == "names" && dice.roll(20) > 0;
        if key == "repo" || key == "repos" || skipped || bulk {
            continue;
        }
        // Чаще значение нужного вида: иначе вызов кончится на разборе аргументов.
        let kind = rule.get("type").map(|kind| kind.to_text());
        let kind = kind.unwrap_or_default();
        let value = if dice.roll(24) == 0 {
            value(dice, words)
        } else if kind.contains("integer") {
            // Отрицательные числа большинство ключей не принимает: берём их реже.
            let number = NUMBERS[dice.roll(NUMBERS.len())];
            Json::Int(if number < 0 && dice.roll(5) > 0 {
                2
            } else {
                number
            })
        } else if kind.contains("boolean") {
            Json::Bool(dice.roll(2) == 0)
        } else if key == "direction" && dice.roll(5) > 0 {
            // Прочие направления отвергаются до обхода.
            Json::text(["callers", "callees", "up", "down"][dice.roll(4)])
        } else {
            Json::text(words[dice.roll(words.len())].as_str())
        };
        fields.push((key.clone(), value));
    }
    for _ in 0..dice.roll(3) {
        let key = KEYS[dice.roll(KEYS.len())].to_string();
        fields.push((key, value(dice, words)));
    }
    Json::Object(fields)
}

/// Расширение языка, которое отвечает негодными ссылками и записями.
struct Wild;

fn wild_refs() -> Vec<Ref> {
    let mut out = Vec::new();
    for file in [0, 1, 7, 1_000_000, usize::MAX] {
        for item in [0, 1, 1_000_000, usize::MAX] {
            out.push(Ref { file, item });
        }
    }
    out
}

fn wild_rows() -> Vec<Json> {
    vec![
        Json::Null,
        Json::Int(-1),
        Json::text("x"),
        Json::Array(vec![Json::Null]),
        Json::Object(Vec::new()),
        common::json(r#"{"path":5,"line":-1,"caller":null}"#),
        common::json(r#"{"path":"нет.bsl","line":"x","kind":"form_event","caller":"Форма"}"#),
        common::json(r#"{"file":"src/app.py","line":9223372036854775807,"event":{}}"#),
    ]
}

impl Bindings for Wild {
    fn add_event_xml(&self, _index: &Index, bindings: &mut Vec<Json>) {
        bindings.clear();
        bindings.push(Json::Null);
    }

    fn indirect_call_hint(&self, _index: &Index, name: &str) -> Option<String> {
        Some(name.repeat(3))
    }

    fn declarative_callers(&self, _index: &Index, _name: &str) -> Vec<Json> {
        wild_rows()
    }

    fn bindings_of_definition(&self, _index: &Index, _name: &str, _path: &str) -> Vec<Json> {
        wild_rows()
    }

    fn function_overrides(&self, _index: &Index, _name: &str, _path: &str) -> Vec<Json> {
        wild_rows()
    }

    fn indexed_entry_points(&self, _index: &Index, _path: &str, _name: &str) -> Vec<Json> {
        wild_rows()
    }

    fn qualified_callers(&self, _index: &Index, _name: &str) -> Vec<Ref> {
        wild_refs()
    }

    fn resolved_callers(
        &self,
        _index: &Index,
        name: &str,
        accept_path: &dyn Fn(&str) -> bool,
    ) -> Result<Vec<Ref>, String> {
        if accept_path("\u{0}") {
            return Err(name.to_string());
        }
        Ok(wild_refs())
    }

    fn callers_of_definition(&self, _index: &Index, _name: &str, _path: &str) -> Vec<Ref> {
        wild_refs()
    }

    fn bound_callees(
        &self,
        _index: &Index,
        path: &str,
        caller: &str,
    ) -> HashMap<String, (String, String)> {
        let mut out = HashMap::new();
        for callee in ["ПродолжитьВызов", "print", "", caller] {
            out.insert(callee.to_string(), (path.to_string(), String::new()));
        }
        out
    }
}

/// По 150 вызовов каждого инструмента; возвращает, на сколько из них он ответил.
fn storm(repos: &[Repo], bindings: &dyn Bindings, seed: u64) -> Vec<(&'static str, usize)> {
    let mut sources = Vec::new();
    for repo in repos {
        sources.push(Source {
            alias: repo.alias.as_str(),
            index: &repo.index,
            bindings,
            language: None,
        });
    }
    let words = words(repos);
    let mut dice = Dice { state: seed };
    let limits = Limits::standard();
    let mut out = Vec::new();
    for spec in specs() {
        let mut answers = 0;
        for _ in 0..150 {
            let args = arguments(&mut dice, &spec.input_schema, &words);
            let reply = call_sources(&sources, spec.name, &args, &limits);
            assert!(!reply.text.is_empty(), "{} {}", spec.name, args.to_text());
            if reply.is_error {
                continue;
            }
            answers += 1;
            assert!(
                Json::parse(reply.text.as_str()).is_ok(),
                "{} {}: {}",
                spec.name,
                args.to_text(),
                reply.text
            );
        }
        out.push((spec.name, answers));
    }
    assert_eq!(out.len(), 20);
    out
}

/// Большинство вызовов доходит до самого инструмента, а не кончается на аргументах.
fn assert_reached(answers: &[(&str, usize)]) {
    for (tool, count) in answers {
        assert!(*count > 75, "{tool}: ответов {count} из 150");
    }
}

#[test]
fn any_arguments_get_an_answer() {
    let folder = fixtures::Folder::new("arguments");
    let repos = folder.repos();
    assert_reached(&storm(&repos, &NoBindings, 0x9e37_79b9));
}

#[test]
fn wild_bindings_are_survived() {
    let folder = fixtures::Folder::new("bindings");
    let repos = folder.repos();
    assert_reached(&storm(&repos, &Wild, 0x1234_5678));
}

#[test]
fn arguments_of_a_wrong_kind_are_refused() {
    let folder = fixtures::Folder::new("kinds");
    let repos = folder.repos();
    for spec in specs() {
        for args in ["null", "[]", "5", "\"mix\"", "true", "1.5"] {
            let reply = ci_tools::call(&repos, spec.name, &common::json(args));
            assert!(!reply.text.is_empty(), "{} {args}", spec.name);
        }
    }
    let reply = ci_tools::call(&repos, "нет", &common::json("{}"));
    assert!(reply.is_error);
}

#[test]
fn no_repositories_at_all() {
    storm(&[], &Wild, 0xdead_beef);
}
