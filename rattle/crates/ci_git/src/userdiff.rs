//! Как искать имя функции для заголовка hunk и какие файлы считать двоичными.
//!
//! Язык файла назначает атрибут `diff`: `*.py diff=python`. Правила языков
//! описаны заново по поведению git и сверены с ним в `tests/userdiff.rs`.

use std::collections::BTreeMap;
use std::rc::Rc;

use crate::attr::Value;
use crate::clock::Meter;
use crate::config::{Config, parse_bool};
use crate::ere::{Options, Regex, Trouble, too_big};
use crate::xdiff::{Algorithm, FunctionRule, cut_title};

/// Предел размера всех выражений одного вида вместе.
const MAX_STEPS: usize = 200_000;

/// Правило: выражение и что делать со строкой, которая ему подошла.
struct Step {
    skip: bool,
    regex: Regex,
}

/// Правила одного языка: действует первое подошедшее.
pub struct Titles {
    steps: Vec<Step>,
}

impl FunctionRule for Titles {
    fn title(&self, line: &[u8], meter: &mut Meter) -> Option<Vec<u8>> {
        let mut line = line;
        if let Some(rest) = line.strip_suffix(b"\n") {
            line = rest.strip_suffix(b"\r").unwrap_or(rest);
        }
        for step in self.steps.iter() {
            if let Some(found) = step.regex.find(line, meter) {
                if step.skip {
                    return None;
                }
                let (start, end) = found.group.unwrap_or((found.start, found.end));
                return Some(cut_title(&line[start..end]));
            }
        }
        None
    }
}

/// Разобрать правила: по одному на строке, `!` — такие строки пропускать.
fn compile(pattern: &str, options: Options) -> Result<Titles, String> {
    let lines: Vec<&str> = pattern.split('\n').collect();
    let mut steps = Vec::new();
    let mut total = 0;
    for (index, line) in lines.iter().enumerate() {
        let skip = line.starts_with('!');
        if skip && index + 1 == lines.len() {
            return Err(format!(
                "fatal: Last expression must not be negated: {line}"
            ));
        }
        let text = if skip { &line[1..] } else { line };
        match Regex::new(text.as_bytes(), options) {
            Ok(regex) => {
                total += regex.len();
                if total > MAX_STEPS {
                    return Err(too_big(text));
                }
                steps.push(Step { skip, regex });
            }
            Err(Trouble::TooBig) => return Err(too_big(text)),
            Err(Trouble::Invalid) => {
                return Err(format!(
                    "fatal: Invalid regexp to look for hunk header: {text}"
                ));
            }
        }
    }
    Ok(Titles { steps })
}

/// Свойства файлов одного вида.
#[derive(Clone, Default)]
pub struct Driver {
    /// `None` — решать по содержимому.
    pub binary: Option<bool>,
    pub algorithm: Option<Algorithm>,
    /// Правила из настроек вместо встроенных.
    custom: Option<(String, Options)>,
    /// Имя встроенных правил.
    language: Option<&'static str>,
}

pub struct Drivers {
    known: BTreeMap<String, Driver>,
    ready: BTreeMap<String, Rc<Titles>>,
}

/// Вид файла по значению атрибута `diff`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Class {
    /// `diff` — всегда текст.
    Text,
    /// `-diff` — всегда двоичный.
    Binary,
    Named(String),
}

impl Drivers {
    pub fn new(config: &Config) -> Drivers {
        let mut known: BTreeMap<String, Driver> = BTreeMap::new();
        for language in LANGUAGES.iter() {
            let driver = Driver {
                language: Some(language),
                ..Driver::default()
            };
            known.insert(language.to_string(), driver);
        }
        known.insert("default".to_string(), Driver::default());
        for (key, value) in config.entries.iter() {
            let rest = match key.strip_prefix("diff.") {
                Some(rest) => rest,
                None => continue,
            };
            let at = match rest.rfind('.') {
                Some(at) => at,
                None => continue,
            };
            let driver = known.entry(rest[..at].to_string()).or_default();
            configure(driver, &rest[at + 1..], value.as_deref());
        }
        Drivers {
            known,
            ready: BTreeMap::new(),
        }
    }

    /// Вид по значению атрибута `diff`; `None` — вид не назначен или неизвестен.
    pub fn class(&self, value: Option<&Value>) -> Option<Class> {
        match value {
            Some(Value::True) => Some(Class::Text),
            Some(Value::False) => Some(Class::Binary),
            Some(Value::Text(name)) if self.known.contains_key(name) => {
                Some(Class::Named(name.clone()))
            }
            _ => None,
        }
    }

    /// Двоичный ли файл по настройкам; `None` — решать по содержимому.
    pub fn binary(&self, class: &Class) -> Option<bool> {
        match class {
            Class::Text => Some(false),
            Class::Binary => Some(true),
            Class::Named(name) => self.known.get(name)?.binary,
        }
    }

    pub fn algorithm(&self, class: &Class) -> Option<Algorithm> {
        match class {
            Class::Named(name) => self.known.get(name)?.algorithm,
            _ => None,
        }
    }

    /// Правила вида; `None` — своих нет.
    pub fn titles(&mut self, class: &Class) -> Result<Option<Rc<Titles>>, String> {
        let name = match class {
            Class::Named(name) => name,
            _ => return Ok(None),
        };
        if let Some(ready) = self.ready.get(name) {
            return Ok(Some(ready.clone()));
        }
        let driver = match self.known.get(name) {
            Some(driver) => driver,
            None => return Ok(None),
        };
        let titles = if let Some((pattern, options)) = &driver.custom {
            compile(pattern, *options)?
        } else if let Some(language) = driver.language {
            let (pattern, ignore_case) = builtin(language);
            compile(
                &pattern,
                Options {
                    extended: true,
                    ignore_case,
                },
            )?
        } else {
            return Ok(None);
        };
        let titles = Rc::new(titles);
        self.ready.insert(name.clone(), titles.clone());
        Ok(Some(titles))
    }
}

fn configure(driver: &mut Driver, key: &str, value: Option<&str>) {
    match key {
        "funcname" | "xfuncname" => {
            if let Some(value) = value {
                let options = Options {
                    extended: key == "xfuncname",
                    ignore_case: false,
                };
                driver.custom = Some((value.to_string(), options));
            }
        }
        "binary" => {
            driver.binary = match value {
                None => Some(true),
                Some(value) if value.eq_ignore_ascii_case("auto") => None,
                Some(value) => parse_bool(value),
            };
        }
        "algorithm" => {
            driver.algorithm = value.and_then(Algorithm::from_name);
        }
        _ => {}
    }
}

const LANGUAGES: [&str; 25] = [
    "ada", "bash", "bibtex", "cpp", "csharp", "css", "dts", "elixir", "fortran", "fountain",
    "golang", "html", "java", "kotlin", "markdown", "matlab", "objc", "pascal", "perl", "php",
    "python", "ruby", "rust", "scheme", "tex",
];

const NAME: &str = "[A-Za-z_][A-Za-z_0-9]*";
/// Пробелы и табуляции.
const GAP: &str = "[ \t]+";
/// То же, но их может не быть.
const PAD: &str = "[ \t]*";

/// Строка целиком. Скобка нужна: в заголовок попадает первая группа.
fn whole(body: &str) -> String {
    format!("^({body})$")
}

/// Строка с отступом: захватить всё от первого знака, если она подходит к `body`.
fn indented(body: &str) -> String {
    format!("^{PAD}({body})$")
}

/// Пропустить строки, которые после отступа начинаются с одного из слов.
fn skip_words(words: &str) -> String {
    format!("!^{PAD}({words})")
}

/// Встроенные правила и важен ли регистр (`true` — не важен).
fn builtin(language: &str) -> (String, bool) {
    let rules = match language {
        "ada" => vec![
            format!("!^(.*[ \t])?(renames|is{GAP}(new|separate))([ \t].*)?$"),
            format!("!^{PAD}with[ \t]"),
            indented(&format!(
                "(procedure|function|package|protected|task){GAP}.*"
            )),
        ],
        // Открывающую скобку тела git требует только после слова function.
        "bash" => vec![format!(
            "^{PAD}({NAME}{PAD}\\({PAD}\\)|function{GAP}{NAME}({PAD}\\({PAD}\\)|{GAP}){PAD}([{{(]|\\[\\[|\\(\\())"
        )],
        "bibtex" => vec![format!("@[A-Za-z]+{PAD}\\{{?{PAD}[^ \t\"@',\\#{{}}~%]*")],
        "cpp" => vec![
            format!("!^{PAD}{NAME}:[[:space:]]*(//|/[*]|$)"),
            whole("(::[[:space:]]*)?[A-Za-z_].*"),
        ],
        "csharp" => return (csharp(), false),
        "css" => vec![
            "![:;][[:space:]]*$".to_string(),
            "^[@.#:[]?[0-9_a-z].*$".to_string(),
        ],
        "dts" => vec![
            "![;=]".to_string(),
            format!("^{PAD}((&?[A-Za-z_]|/{PAD}\\{{).*)"),
        ],
        "elixir" => {
            vec![indented(
                "(test|def|defp|defmacro|defmodule|defimpl|defprotocol)[ \t].*",
            )]
        }
        "fortran" => vec![
            format!("!^({PAD}!|[*C])"),
            format!("!^{PAD}module{GAP}procedure[ \t]"),
            indented(&format!(
                "((end{GAP})?(program|module|block{GAP}data)|([^!'\" \t]+{GAP})*(function|subroutine)){GAP}[a-z].*"
            )),
        ],
        "fountain" => vec![whole("(\\.[^.]|(int|ext|est|i/e|int\\.?/ext)[ .]).*")],
        "golang" => vec![
            format!("^{PAD}(func.*)"),
            format!("^{PAD}(type[ \t].*(interface|struct){PAD}(\\{{{PAD})?)"),
        ],
        "html" => vec![indented("<[Hh][1-6]([ \t].*)?>.*")],
        "java" => vec![
            skip_words("catch|do|for|if|instanceof|new|return|switch|throw|while"),
            indented(&format!(
                "([a-z-]+{GAP})*(class|enum|interface|record){GAP}.*"
            )),
            indented(&format!(
                "([A-Za-z_<>&][]?&<>.,A-Za-z_0-9[]*{GAP})+{NAME}{PAD}\\([^;]*"
            )),
        ],
        "kotlin" => vec![indented(&format!(
            "([a-z]+{GAP})*(class|fun|interface){GAP}.*"
        ))],
        "markdown" => vec!["^ ? ? ?#{1,6}[ \t].*".to_string()],
        "matlab" => vec![
            "^[[:space:]]*((function|classdef)[[:space:]].*)$|^(##|%%|%%%)[[:space:]].*$"
                .to_string(),
        ],
        "objc" => vec![
            skip_words("do|for|if|else|return|switch|while"),
            indented(&format!(
                "[-+]{PAD}\\({PAD}[A-Za-z_][A-Za-z_0-9* \t]*\\){PAD}[A-Za-z_].*"
            )),
            indented(&format!("({NAME}{GAP})+{NAME}{PAD}\\([^;]*")),
            whole("@(interface|implementation|protocol)[ \t].*"),
        ],
        "pascal" => vec![
            whole(&format!(
                "((class{GAP})?(function|procedure)|constructor|destructor|initialization|finalization|interface|implementation).*"
            )),
            whole(&format!(".*={PAD}(class|record).*")),
        ],
        "perl" => return (perl(), false),
        "php" => vec![
            indented(&format!(
                "((abstract|final|private|protected|public|static){GAP})*function.*"
            )),
            indented(&format!(
                "(((abstract|final){GAP})?class|enum|interface|trait).*"
            )),
        ],
        "python" => vec![indented(&format!("(class|def|async{GAP}def)[ \t].*"))],
        "ruby" => vec![indented("(def|class|module)[ \t].*")],
        "rust" => vec![indented(&format!(
            "(pub(\\([^\\)]+\\))?{GAP})?((async|const|unsafe|extern{GAP}\"[^\"]+\"){GAP})?(enum|fn|impl|macro_rules!|mod|struct|trait|union)[< \t][^;]*"
        ))],
        "scheme" => vec![indented(
            "\\(((define|def|defstruct|defsyntax|defclass|defmethod|defrules|defrecord|defproto|defalias)[-*/ \t]|(class|library|module|struct)[*+ \t]).*",
        )],
        "tex" => vec![whole("\\\\(part|chapter|(sub)*section)[*]?\\{.*")],
        _ => Vec::new(),
    };
    let ignore_case = matches!(language, "ada" | "css" | "fortran" | "fountain");
    (rules.join("\n"), ignore_case)
}

fn csharp() -> String {
    let access = "static|public|internal|private|protected|new|unsafe|sealed";
    let word = "[]<>@.~_[:alnum:][]+";
    let rules = [
        skip_words("do|while|for|if|else|instanceof|new|return|switch|case|throw|catch|using"),
        format!(
            "^{PAD}((({access}|virtual|override|async){GAP})*{word}{GAP}[<>@._[:alnum:]]+{PAD}\\(.*\\)){PAD}$"
        ),
        format!("^{PAD}((({access}|virtual|override){GAP})*{word}{GAP}[@._[:alnum:]]+){PAD}$"),
        indented(&format!(
            "(({access}|abstract|partial){GAP})*(class|enum|interface|record|struct){GAP}.*"
        )),
        indented(&format!("namespace{GAP}.*")),
    ];
    rules.join("\n")
}

fn perl() -> String {
    // После имени: скобка на той же строке и комментарий.
    let tail = format!("(\\{{{PAD})?(#.*)?$");
    let rules = [
        "^package .*".to_string(),
        format!("^sub [[:alnum:]_':]+{PAD}(\\([^)]*\\){PAD})?(:[^;#]*)?{tail}"),
        format!("^(AUTOLOAD|BEGIN|CHECK|DESTROY|END|INIT|UNITCHECK){PAD}{tail}"),
        "^=head[0-9] .*".to_string(),
    ];
    rules.join("\n")
}
