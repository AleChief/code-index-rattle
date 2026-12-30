//! Описания инструментов: правки, которые оригинал вносит на уровне сервера.

use crate::fields::{field, get_mut, has_text, remove, remove_text, set};
use ci_json::Json;
use ci_tools::ToolSpec;

/// Инструменты, которые принимают набор репозиториев.
pub const MULTI_REPO_TOOLS: [&str; 5] = [
    "grep_code",
    "grep_text",
    "list_files",
    "find_symbol",
    "get_object_structure",
];

/// Инструменты с массовым режимом и параметр, который его включает.
const MASS_MODE_PARAMS: [(&str, &str); 3] = [
    ("get_function", "names"),
    ("get_class", "names"),
    ("get_object_structure", "full_names"),
];

const MASS_MODE_MARKER: &str = "МАССОВЫЙ РЕЖИМ";

/// Длиннее этого перечень алиасов обрезается.
const MAX_LISTED: usize = 20;

pub fn is_multi_repo(tool: &str) -> bool {
    for name in MULTI_REPO_TOOLS {
        if name == tool {
            return true;
        }
    }
    false
}

pub fn mass_mode_param(tool: &str) -> Option<&'static str> {
    for (name, param) in MASS_MODE_PARAMS {
        if name == tool {
            return Some(param);
        }
    }
    None
}

pub fn format_repo_list(aliases: &[String]) -> String {
    if aliases.len() <= MAX_LISTED {
        return aliases.join(", ");
    }
    format!(
        "{} … и ещё {} (полный список — get_stats)",
        aliases[..MAX_LISTED].join(", "),
        aliases.len() - MAX_LISTED
    )
}

/// Требует ли схема параметр `repo`.
pub fn needs_repo(schema: &Json) -> bool {
    let has_property = match schema.get("properties") {
        Some(properties) => properties.get("repo").is_some(),
        None => false,
    };
    has_property && has_text(schema.get("required"), "repo")
}

/// Ключи, которые инструмент принимает, по возрастанию. `None` — свойств в схеме нет.
pub fn allowed_params(spec: &ToolSpec) -> Option<Vec<String>> {
    let mut schema = spec.input_schema.clone();
    if is_multi_repo(spec.name) {
        widen_search(&mut schema, spec.name, &[], None);
    }
    let mut names = Vec::new();
    for (name, _) in schema.get("properties")?.as_object()? {
        names.push(name.clone());
    }
    names.sort_by(|a, b| a.cmp(b));
    Some(names)
}

/// Инструмент в том виде, в каком его отдаёт `tools/list`. `is_mass` — включён ли ему
/// массовый режим: без него ни параметра, ни рассказа о нём в описании нет.
pub fn listed(spec: &ToolSpec, aliases: &[String], default: Option<&str>, is_mass: bool) -> Json {
    let mut schema = spec.input_schema.clone();
    let mut description = spec.description.clone();
    let is_repo_needed = needs_repo(&schema);
    let excess = if is_mass {
        None
    } else {
        mass_mode_param(spec.name)
    };
    if let Some(param) = excess {
        forget_param(&mut schema, param);
        let kept = match description.split_once(MASS_MODE_MARKER) {
            Some((kept, _)) => Some(kept.trim_end().to_string()),
            None => None,
        };
        if let Some(kept) = kept {
            description = kept;
        }
    }
    if is_repo_needed {
        describe_repo(&mut schema, aliases, default);
    }
    if is_multi_repo(spec.name) {
        widen_search(&mut schema, spec.name, aliases, default);
    }
    schema.sort_keys();
    Json::Object(vec![
        field("name", Json::text(spec.name)),
        field("description", Json::String(description)),
        field("inputSchema", schema),
        field(
            "annotations",
            Json::Object(vec![field("readOnlyHint", Json::Bool(true))]),
        ),
    ])
}

/// Убирает из схемы параметр и упоминания о нём.
fn forget_param(schema: &mut Json, param: &str) {
    if let Some(properties) = get_mut(schema, "properties") {
        remove(properties, param);
        if let Json::Object(fields) = properties {
            for (_, property) in fields.iter_mut() {
                if let Some(Json::String(text)) = get_mut(property, "description") {
                    *text = without_sentences(text.as_str(), param);
                }
            }
        }
    }
    // Описание схемы целиком — комментарий к структуре, а не к параметру.
    let is_about = match schema.get("description").and_then(Json::as_str) {
        Some(text) => text.contains(param),
        None => false,
    };
    if is_about {
        remove(schema, "description");
    }
    if let Some(required) = get_mut(schema, "required") {
        remove_text(required, param);
    }
}

/// Текст без предложений, где есть `word`.
fn without_sentences(text: &str, word: &str) -> String {
    if !text.contains(word) {
        return text.to_string();
    }
    let mut out = String::new();
    for sentence in text.split_inclusive(". ") {
        if !sentence.contains(word) {
            out.push_str(sentence);
        }
    }
    out.trim_end().to_string()
}

fn describe_repo(schema: &mut Json, aliases: &[String], default: Option<&str>) {
    let list = format_repo_list(aliases);
    let description = match default {
        Some(alias) => {
            format!("Алиас репозитория. Не передан — берётся '{alias}'. Доступные: {list}.")
        }
        None => format!("ОБЯЗАТЕЛЕН. Алиас репозитория. Доступные: {list}."),
    };
    if let Some(properties) = get_mut(schema, "properties") {
        if let Some(repo) = get_mut(properties, "repo") {
            set(repo, "description", Json::String(description));
        }
    }
    if default.is_some() {
        if let Some(required) = get_mut(schema, "required") {
            remove_text(required, "repo");
        }
    }
}

fn typed(kind: &str) -> Vec<(String, Json)> {
    vec![field("type", Json::text(kind))]
}

/// Единая схема пяти поисков: один репозиторий, маска или список.
fn widen_search(schema: &mut Json, tool: &str, aliases: &[String], default: Option<&str>) {
    let is_object = tool == "get_object_structure";
    if let Some(properties) = get_mut(schema, "properties") {
        let default = match default {
            Some(alias) => alias,
            None => "нет",
        };
        let mut repo = typed("string");
        repo.push(field(
            "description",
            Json::String(format!(
                "Зарегистрированный алиас либо маска алиасов (*, ?). Точный алиас имеет приоритет; \
                 максимум восемь repo. Несовместим с repos. Доступные: {}. Умолчание: {default}.",
                format_repo_list(aliases)
            )),
        ));
        set(properties, "repo", Json::Object(repo));

        let mut item = typed("string");
        item.push(field("minLength", Json::Int(1)));
        let mut repos = typed("array");
        repos.push(field("items", Json::Object(item)));
        repos.push(field("minItems", Json::Int(1)));
        repos.push(field("maxItems", Json::Int(8)));
        repos.push(field(
            "description",
            Json::text(
                "Непустой список зарегистрированных алиасов; повторы удаляются с сохранением \
                 порядка. Несовместим с repo. Ответ набора: result.repos с repo/status/payload.",
            ),
        ));
        set(properties, "repos", Json::Object(repos));

        let mut bytes = typed("integer");
        bytes.push(field("minimum", Json::Int(1)));
        bytes.push(field(
            "description",
            Json::text(if is_object {
                "Бюджет одиночного ответа либо всего набора repo в байтах; зажимается серверным \
                 потолком."
            } else {
                "Только multi-repo: общий бюджет всего ответа в байтах, зажимается серверным \
                 потолком."
            }),
        ));
        set(properties, "max_response_bytes", Json::Object(bytes));

        if properties.get("limit").is_none() {
            set(properties, "limit", Json::Object(typed("integer")));
        }
        if let Some(limit) = get_mut(properties, "limit") {
            set(
                limit,
                "description",
                Json::text(if is_object {
                    "Размер страницы списка объектов 1–50, default 50; для набора repo — общий \
                     лимит."
                } else {
                    "Multi-repo: общий лимит находок 1–500, default 100. В одиночном repo — размер \
                     страницы, умолчание и предел у инструмента свои."
                }),
            );
        }
    }
    if let Some(required) = get_mut(schema, "required") {
        remove_text(required, "repo");
    }
    set(
        schema,
        "description",
        Json::text(
            "Multi-repo: укажите либо repo, либо repos. Оба поля можно опустить при наличии \
             репозитория по умолчанию. Последовательное выполнение с общим бюджетом 4096 файлов, \
             64 MiB сжатых и 64 MiB распакованных данных, до 30 секунд и tool_timeout. \
             Дополнительный grep расходует тот же бюджет.",
        ),
    );
}
