//! Аргументы инструментов: какие ключи читает каждый, проверка типов и тексты
//! ошибок `serde`. Нераспознанные ключи здесь пропускаются — о них сообщает сервер.

use crate::page::Window;
use ci_json::Json;

const PREFIX: &str = "failed to deserialize parameters: ";

/// Вид значения. У необязательных `null` равносилен пропуску ключа.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Обязательная строка.
    Text,
    MaybeText,
    /// Целое без знака.
    MaybeCount,
    /// Целое со знаком.
    MaybeInt,
    MaybeFlag,
    /// Логическое значение, без которого берётся `false`; `null` не допускается.
    Flag,
}

/// Ключ и его запасные имена.
struct Rule {
    name: &'static str,
    aliases: &'static [&'static str],
    kind: Kind,
}

const fn rule(name: &'static str, kind: Kind) -> Rule {
    Rule {
        name,
        aliases: &[],
        kind,
    }
}

const fn aliased(name: &'static str, aliases: &'static [&'static str], kind: Kind) -> Rule {
    Rule {
        name,
        aliases,
        kind,
    }
}

const REPO: Rule = rule("repo", Kind::Text);
const LANGUAGE: Rule = rule("language", Kind::MaybeText);
const LIMIT: Rule = rule("limit", Kind::MaybeCount);
const OFFSET: Rule = rule("offset", Kind::MaybeCount);
const PATH_GLOB: Rule = rule("path_glob", Kind::MaybeText);

const SEARCH: [Rule; 6] = [
    REPO,
    rule("query", Kind::Text),
    LIMIT,
    OFFSET,
    LANGUAGE,
    PATH_GLOB,
];

const FIND_SYMBOL: [Rule; 7] = [
    REPO,
    aliased("name", &["symbol", "query"], Kind::Text),
    LANGUAGE,
    PATH_GLOB,
    rule("path", Kind::MaybeText),
    LIMIT,
    OFFSET,
];

const GET_SYMBOL: [Rule; 6] = [
    REPO,
    rule("name", Kind::MaybeText),
    LANGUAGE,
    PATH_GLOB,
    rule("path", Kind::MaybeText),
    OFFSET,
];

const CALLS: [Rule; 6] = [
    REPO,
    aliased("function_name", &["name", "symbol"], Kind::Text),
    LANGUAGE,
    LIMIT,
    OFFSET,
    PATH_GLOB,
];

/// Дополнение `get_callers`: эти ключи оригинал разбирает раньше остальных.
const CALLERS_FIRST: [Rule; 2] = [
    rule("callee_path_glob", Kind::MaybeText),
    rule("include_event_xml", Kind::MaybeFlag),
];

const FIND_PATH: [Rule; 5] = [
    REPO,
    rule("from", Kind::Text),
    rule("to", Kind::Text),
    rule("max_depth", Kind::MaybeInt),
    LANGUAGE,
];

const CALL_TREE: [Rule; 9] = [
    REPO,
    rule("root", Kind::Text),
    rule("direction", Kind::MaybeText),
    rule("max_depth", Kind::MaybeInt),
    rule("depth", Kind::MaybeInt),
    rule("max_nodes", Kind::MaybeInt),
    LANGUAGE,
    rule("max_response_bytes", Kind::MaybeCount),
    OFFSET,
];

const IMPORTS: [Rule; 7] = [
    REPO,
    rule("file_id", Kind::MaybeInt),
    rule("path", Kind::MaybeText),
    rule("module", Kind::MaybeText),
    LANGUAGE,
    LIMIT,
    OFFSET,
];

const FILE: [Rule; 2] = [REPO, rule("path", Kind::Text)];

const SUMMARY: [Rule; 4] = [
    REPO,
    rule("path", Kind::Text),
    rule("list", Kind::MaybeFlag),
    OFFSET,
];

const READ_FILE: [Rule; 6] = [
    REPO,
    rule("path", Kind::Text),
    rule("line_start", Kind::MaybeCount),
    rule("line_end", Kind::MaybeCount),
    rule("start_line", Kind::MaybeCount),
    rule("end_line", Kind::MaybeCount),
];

const GREP: [Rule; 10] = [
    REPO,
    rule("pattern", Kind::MaybeText),
    rule("regex", Kind::MaybeText),
    rule("query", Kind::MaybeText),
    LANGUAGE,
    LIMIT,
    OFFSET,
    PATH_GLOB,
    rule("glob", Kind::MaybeText),
    rule("context_lines", Kind::MaybeCount),
];

const LIST_FILES: [Rule; 9] = [
    REPO,
    rule("pattern", Kind::MaybeText),
    rule("glob", Kind::MaybeText),
    PATH_GLOB,
    rule("path_prefix", Kind::MaybeText),
    rule("path", Kind::MaybeText),
    LANGUAGE,
    LIMIT,
    OFFSET,
];

const STATS: [Rule; 1] = [rule("repo", Kind::MaybeText)];

const HEALTH: [Rule; 1] = [rule("brief", Kind::Flag)];

/// Ключи инструмента по группам: сначала проверяется первая. `None` — инструмента нет.
fn rules(tool: &str) -> Option<(&'static [Rule], &'static [Rule])> {
    let found: &'static [Rule] = match tool {
        "search_function" | "search_class" | "search_text" => &SEARCH,
        "get_function" | "get_class" => &GET_SYMBOL,
        "get_callers" => return Some((&CALLERS_FIRST, &CALLS)),
        "get_callees" => &CALLS,
        "find_path" => &FIND_PATH,
        "get_call_tree" => &CALL_TREE,
        "find_symbol" => &FIND_SYMBOL,
        "get_imports" => &IMPORTS,
        "get_file_summary" => &SUMMARY,
        "stat_file" => &FILE,
        "get_stats" => &STATS,
        "grep_body" | "grep_text" | "grep_code" => &GREP,
        "list_files" => &LIST_FILES,
        "read_file" => &READ_FILE,
        "health" => &HEALTH,
        _ => return None,
    };
    Some((found, &[]))
}

/// Есть ли такой инструмент.
pub fn is_tool(name: &str) -> bool {
    rules(name).is_some()
}

/// Требует ли инструмент ключ `repo`.
pub fn needs_repo(name: &str) -> bool {
    match rules(name) {
        Some((first, second)) => {
            for rule in first.iter().chain(second.iter()) {
                if rule.name == "repo" && rule.kind == Kind::Text {
                    return true;
                }
            }
            false
        }
        None => false,
    }
}

/// Проверенные аргументы под основными именами ключей.
#[derive(Debug, Clone, Default)]
pub struct Args {
    values: Vec<(&'static str, Json)>,
}

/// Поля объекта по возрастанию ключей; из повторов остаётся последний.
fn sorted_fields(args: &Json) -> Vec<(&str, &Json)> {
    let mut out: Vec<(&str, &Json)> = Vec::new();
    if let Json::Object(fields) = args {
        for (key, value) in fields {
            let mut at = 0;
            while at < out.len() && out[at].0.as_bytes() < key.as_bytes() {
                at += 1;
            }
            if at < out.len() && out[at].0 == key.as_str() {
                out[at].1 = value;
            } else {
                out.insert(at, (key.as_str(), value));
            }
        }
    }
    out
}

/// Число с точкой, как в сообщениях `serde`.
fn float_text(value: f64) -> String {
    let mut out = format!("{value}");
    if !out.contains('.') {
        out.push_str(".0");
    }
    out
}

fn mismatch(value: &Json, expected: &str) -> String {
    let found = match value {
        Json::Null => "null".to_string(),
        Json::Bool(value) => format!("boolean `{value}`"),
        Json::Int(value) => format!("integer `{value}`"),
        Json::Float(value) => format!("floating point `{}`", float_text(*value)),
        Json::String(value) => format!("string {value:?}"),
        Json::Array(_) => "sequence".to_string(),
        Json::Object(_) => "map".to_string(),
    };
    format!("invalid type: {found}, expected {expected}")
}

/// Код объявления для `ci_proved::judge`.
fn kind_code(kind: Kind) -> u8 {
    match kind {
        Kind::Text => 0,
        Kind::MaybeText => 1,
        Kind::MaybeCount => 2,
        Kind::MaybeInt => 3,
        Kind::MaybeFlag => 4,
        Kind::Flag => 5,
    }
}

/// Код пришедшего значения для `ci_proved::judge` и признак отрицательного целого.
pub fn got_code(value: Option<&Json>) -> (u8, bool) {
    match value {
        None => (0, false),
        Some(Json::Null) => (1, false),
        Some(Json::Bool(_)) => (2, false),
        Some(Json::Int(number)) => (3, *number < 0),
        Some(Json::Float(_)) => (4, false),
        Some(Json::String(_)) => (5, false),
        Some(Json::Array(_)) => (6, false),
        Some(Json::Object(_)) => (7, false),
    }
}

fn expected(kind: Kind) -> &'static str {
    match kind {
        Kind::Text | Kind::MaybeText => "a string",
        Kind::Flag | Kind::MaybeFlag => "a boolean",
        Kind::MaybeCount => "usize",
        Kind::MaybeInt => "i64",
    }
}

/// Решение о значении аргумента с объявлением `kind` (коды — у `ci_proved::judge`): 0 взять, 1 по умолчанию,
/// 2 не тот тип, 3 отрицательное, 4 нет обязательного. Им же пользуются инструменты git.
pub fn verdict(kind: u8, value: Option<&Json>) -> u8 {
    let (got, negative) = got_code(value);
    ci_proved::judge(kind, got, negative)
}

/// Решение о значении принимает доказанная `ci_proved::judge`: значение не того вида или
/// отрицательное число — отказ, ничего не подменяется.
fn check(kind: Kind, value: &Json) -> Result<(), String> {
    match verdict(kind_code(kind), Some(value)) {
        0 | 1 => Ok(()),
        3 => match value {
            Json::Int(number) => Err(format!("invalid value: integer `{number}`, expected usize")),
            _ => Err(mismatch(value, expected(kind))),
        },
        _ => Err(mismatch(value, expected(kind))),
    }
}

fn rule_for<'a>(rules: &'a [Rule], key: &str) -> Option<&'a Rule> {
    for rule in rules {
        if rule.name == key || rule.aliases.contains(&key) {
            return Some(rule);
        }
    }
    None
}

impl Args {
    /// Разбирает аргументы инструмента. Ошибка — готовый текст ответа.
    pub fn parse(tool: &str, args: &Json) -> Result<Args, String> {
        let (first, second) = match rules(tool) {
            Some(groups) => groups,
            None => return Err("tool not found".to_string()),
        };
        let fields = sorted_fields(args);
        let mut out = Args::default();
        for group in [first, second] {
            if let Err(message) = out.read(group, &fields) {
                return Err(format!("{PREFIX}{message}"));
            }
        }
        Ok(out)
    }

    fn read(&mut self, rules: &'static [Rule], fields: &[(&str, &Json)]) -> Result<(), String> {
        for (key, value) in fields {
            let rule = match rule_for(rules, key) {
                Some(rule) => rule,
                None => continue,
            };
            if self.get(rule.name).is_some() {
                return Err(format!("duplicate field `{}`", rule.name));
            }
            check(rule.kind, value)?;
            self.values.push((rule.name, (*value).clone()));
        }
        for rule in rules {
            if self.get(rule.name).is_none()
                && ci_proved::judge(kind_code(rule.kind), 0, false) == 4
            {
                return Err(format!("missing field `{}`", rule.name));
            }
        }
        Ok(())
    }

    /// Заданные ключи под основными именами. `null` — то же, что незаданный.
    pub fn fields(&self) -> Vec<(String, Json)> {
        let mut out = Vec::new();
        for (key, value) in &self.values {
            if !value.is_null() {
                out.push((key.to_string(), value.clone()));
            }
        }
        out
    }

    fn get(&self, name: &str) -> Option<&Json> {
        for (key, value) in &self.values {
            if *key == name {
                return Some(value);
            }
        }
        None
    }

    pub fn maybe(&self, name: &str) -> Option<String> {
        match self.get(name) {
            Some(Json::String(text)) => Some(text.clone()),
            _ => None,
        }
    }

    pub fn text(&self, name: &str) -> String {
        self.maybe(name).unwrap_or_default()
    }

    /// Первое заданное значение из нескольких ключей.
    pub fn first(&self, names: &[&str]) -> Option<String> {
        for name in names {
            if let Some(text) = self.maybe(name) {
                return Some(text);
            }
        }
        None
    }

    /// Первое значение из нескольких ключей, в котором есть не только пробелы.
    pub fn first_filled(&self, names: &[&str]) -> Option<String> {
        for name in names {
            if let Some(text) = self.maybe(name) {
                if !text.trim().is_empty() {
                    return Some(text);
                }
            }
        }
        None
    }

    pub fn int(&self, name: &str) -> Option<i64> {
        match self.get(name) {
            Some(Json::Int(value)) => Some(*value),
            _ => None,
        }
    }

    pub fn count(&self, name: &str) -> Option<usize> {
        match self.int(name) {
            Some(value) => usize::try_from(value).ok(),
            None => None,
        }
    }

    /// Окно выдачи из `limit` и `offset`.
    pub fn window(&self) -> Window {
        Window {
            limit: self.count("limit"),
            offset: self.offset(),
        }
    }

    pub fn offset(&self) -> usize {
        self.count("offset").unwrap_or(0)
    }

    pub fn flag(&self, name: &str) -> bool {
        match self.get(name) {
            Some(Json::Bool(value)) => *value,
            _ => false,
        }
    }
}
