//! Аргументы инструментов git: проверка типов и тексты ошибок `serde`.
//! Нераспознанные ключи здесь пропускаются — о них сообщает сервер.

use ci_json::Json;

const PREFIX: &str = "failed to deserialize parameters: ";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Обязательная строка.
    Text,
    MaybeText,
    /// Целое без знака.
    MaybeCount,
    MaybeFlag,
}

type Rule = (&'static str, Kind);

const REPO: Rule = ("repo", Kind::Text);
const REV: Rule = ("rev", Kind::MaybeText);
const FROM: Rule = ("from", Kind::MaybeText);
const TO: Rule = ("to", Kind::MaybeText);
const PATH: Rule = ("path", Kind::Text);
const PATH_GLOB: Rule = ("path_glob", Kind::MaybeText);
const LIMIT: Rule = ("limit", Kind::MaybeCount);
const MAX_CHARS: Rule = ("max_chars", Kind::MaybeCount);
const TZ: Rule = ("tz", Kind::MaybeText);
const OFFSET: Rule = ("offset", Kind::MaybeCount);

const LOG: [Rule; 6] = [REPO, REV, ("path", Kind::MaybeText), LIMIT, TZ, OFFSET];

const CHANGED_FILES: [Rule; 7] = [REPO, FROM, TO, PATH_GLOB, LIMIT, TZ, OFFSET];

const CHANGED_FUNCTIONS: [Rule; 11] = [
    REPO,
    ("files_offset", Kind::MaybeCount),
    FROM,
    TO,
    PATH_GLOB,
    LIMIT,
    ("include_entry_points", Kind::MaybeFlag),
    ("max_depth", Kind::MaybeCount),
    ("max_nodes", Kind::MaybeCount),
    TZ,
    OFFSET,
];

const CHANGES_BY_OBJECT: [Rule; 7] = [
    REPO,
    FROM,
    TO,
    LIMIT,
    ("include_files", Kind::MaybeFlag),
    TZ,
    OFFSET,
];

const DIFF: [Rule; 8] = [
    REPO,
    PATH,
    FROM,
    TO,
    ("context_lines", Kind::MaybeCount),
    MAX_CHARS,
    TZ,
    OFFSET,
];

const SHOW_FILE: [Rule; 8] = [
    REPO,
    PATH,
    REV,
    ("line_start", Kind::MaybeCount),
    ("line_end", Kind::MaybeCount),
    MAX_CHARS,
    TZ,
    OFFSET,
];

/// Поля в порядке объявления в оригинале: в нём ищется первое недостающее.
fn rules(tool: &str) -> Option<&'static [Rule]> {
    match tool {
        "git_log" => Some(&LOG),
        "git_changed_files" => Some(&CHANGED_FILES),
        "git_changed_functions" => Some(&CHANGED_FUNCTIONS),
        "git_changes_by_object" => Some(&CHANGES_BY_OBJECT),
        "git_diff" => Some(&DIFF),
        "git_show_file" => Some(&SHOW_FILE),
        _ => None,
    }
}

pub fn is_tool(name: &str) -> bool {
    rules(name).is_some()
}

/// Проверенные аргументы.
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

fn mismatch(value: &Json, expected: &str) -> String {
    let found = match value {
        Json::Null => "null".to_string(),
        Json::Bool(value) => format!("boolean `{value}`"),
        Json::Int(value) => format!("integer `{value}`"),
        Json::Float(value) => {
            let mut text = format!("{value}");
            if !text.contains('.') {
                text.push_str(".0");
            }
            format!("floating point `{text}`")
        }
        Json::String(value) => format!("string {value:?}"),
        Json::Array(_) => "sequence".to_string(),
        Json::Object(_) => "map".to_string(),
    };
    format!("invalid type: {found}, expected {expected}")
}

/// Код объявления для доказанного решения `ci_tools::args::verdict`.
fn kind_code(kind: Kind) -> u8 {
    match kind {
        Kind::Text => 0,
        Kind::MaybeText => 1,
        Kind::MaybeCount => 2,
        Kind::MaybeFlag => 4,
    }
}

fn expected(kind: Kind) -> &'static str {
    match kind {
        Kind::Text | Kind::MaybeText => "a string",
        Kind::MaybeFlag => "a boolean",
        Kind::MaybeCount => "usize",
    }
}

fn check(kind: Kind, value: &Json) -> Result<(), String> {
    match ci_tools::args::verdict(kind_code(kind), Some(value)) {
        0 | 1 => Ok(()),
        3 => match value {
            Json::Int(number) => Err(format!("invalid value: integer `{number}`, expected usize")),
            _ => Err(mismatch(value, expected(kind))),
        },
        _ => Err(mismatch(value, expected(kind))),
    }
}

impl Args {
    /// Разбирает аргументы инструмента. Ошибка — готовый текст ответа.
    pub fn parse(tool: &str, args: &Json) -> Result<Args, String> {
        let rules = match rules(tool) {
            Some(rules) => rules,
            None => return Err("tool not found".to_string()),
        };
        let mut out = Args::default();
        for (key, value) in sorted_fields(args) {
            for (name, kind) in rules {
                if *name == key {
                    if let Err(message) = check(*kind, value) {
                        return Err(format!("{PREFIX}{message}"));
                    }
                    out.values.push((*name, value.clone()));
                }
            }
        }
        for (name, kind) in rules {
            if out.get(name).is_none() && ci_tools::args::verdict(kind_code(*kind), None) == 4 {
                return Err(format!("{PREFIX}missing field `{name}`"));
            }
        }
        Ok(out)
    }

    fn get(&self, name: &str) -> Option<&Json> {
        for (key, value) in &self.values {
            if *key == name {
                return Some(value);
            }
        }
        None
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        match self.get(name) {
            Some(Json::String(text)) => Some(text.as_str()),
            _ => None,
        }
    }

    pub fn count(&self, name: &str) -> Option<usize> {
        match self.get(name) {
            Some(Json::Int(value)) => usize::try_from(*value).ok(),
            _ => None,
        }
    }

    pub fn flag(&self, name: &str) -> bool {
        matches!(self.get(name), Some(Json::Bool(true)))
    }
}
