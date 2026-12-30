//! Инструменты MCP для конфигураций 1С.
//!
//! Модуль на инструмент; `common` и `names` — поиск объектов и имена, `cap` — урезание
//! ответа под предел, `json` — построение ответа с ключами по возрастанию.

mod bindings;
mod blocks;
pub mod callbacks;
mod cap;
pub mod common;
pub mod declarative_bindings;
mod disk;
pub mod externals;
mod find_data_path;
mod find_path_bsl;
mod find_references;
pub mod form_bindings;
mod form_xml;
mod get_data_links;
mod get_dcs_schema;
mod get_event_subscriptions;
mod get_form_handlers;
mod get_object_profile;
mod get_object_structure;
mod get_register_writers;
mod get_role_rights;
mod json;
pub mod literals;
pub mod names;
pub mod pages;
mod posting_map;
pub mod qualified_callers;
mod record_sets;
pub mod search_terms;
mod specs;
mod structure;
mod subscription_sources;
mod subscription_xml;
mod trigrams;
mod xml_details;

use ci_base::index::Index;
use ci_bsl_store::Tables;
use ci_json::Json;
use ci_tools::{Limits, Reply, ToolSpec, check};

/// Репозиторий 1С. Знание о нём для общих инструментов — `impl Bindings` в `bindings`.
pub struct BslRepo<'a> {
    pub alias: &'a str,
    pub index: &'a Index,
    /// Построены по этому же `index`.
    pub data: &'a Tables,
}

/// Инструменты по возрастанию имени. Схемы исходные: без перечня алиасов, без набора
/// репозиториев и с массовым режимом.
pub fn specs() -> Vec<ToolSpec> {
    let mut out = Vec::new();
    for (name, description, schema) in specs::TOOLS {
        out.push(ToolSpec {
            name,
            description: description.to_string(),
            input_schema: Json::parse(schema).unwrap_or(Json::Null),
        });
    }
    out
}

/// Ответ инструмента вместе со служебным `_meta`. `None` — это не инструмент 1С.
pub fn execute(repo: &BslRepo, name: &str, args: &Json, limits: &Limits) -> Option<Json> {
    // Оригинал перебирает аргументы по возрастанию ключей.
    let mut args = args.clone();
    args.sort_keys();
    let answer = match name {
        "find_data_path" => find_data_path::run(repo, &args, limits),
        "find_path_bsl" => find_path_bsl::run(repo, &args, limits),
        "find_references" => find_references::run(repo, &args, limits),
        "get_data_links" => get_data_links::run(repo, &args, limits),
        "get_dcs_schema" => get_dcs_schema::run(repo, &args, limits),
        "get_event_subscriptions" => get_event_subscriptions::run(repo, &args, limits),
        "get_form_handlers" => get_form_handlers::run(repo, &args, limits),
        "get_object_profile" => get_object_profile::run(repo, &args, limits),
        "get_object_structure" => get_object_structure::run(repo, &args, limits),
        "get_register_writers" => get_register_writers::run(repo, &args, limits),
        "get_role_rights" => get_role_rights::run(repo, &args, limits),
        "get_line_context" => structure::get_line_context(repo, &args),
        "get_node_structure" => structure::get_node_structure(repo, &args),
        "search_terms" => search_terms::run(repo, &args, limits),
        "posting_map" => posting_map::run(repo, &args, limits),
        "query_call_sites" => structure::query_call_sites(repo, &args),
        _ => return None,
    };
    Some(answer)
}

/// Переносит имя объекта, переданное под чужим ключом, в объявленный параметр. Вызывается до
/// проверки аргументов, поэтому такой ключ не считается неизвестным. `schema` — схема этого
/// инструмента.
pub fn adopt_object_name(tool: &str, schema: &Json, args: &mut Json) {
    match tool {
        "find_references" | "get_data_links" | "get_register_writers" | "posting_map" => {
            check::adopt_name(schema, "object", args);
        }
        "get_object_profile" => check::adopt_name(schema, "full_name", args),
        "get_object_structure" => {
            // Набор объектов задан — одиночное имя не ищется.
            let is_given =
                |key: &str| matches!(args.get(key), Some(value) if !matches!(value, Json::Null));
            if !is_given("full_names") && !is_given("name_like") {
                check::adopt_name(schema, "full_name", args);
            }
        }
        "get_dcs_schema" => get_dcs_schema::adopt_name(args),
        _ => {}
    }
}

/// Спрашивает ли набор репозиториев: он оставляет в `repos` имя того, до которого дошёл.
pub(crate) fn is_in_set(args: &Json) -> bool {
    matches!(args.get("repos"), Some(Json::Array(_)))
}

/// `None` — это не инструмент 1С.
pub fn call(repo: &BslRepo, name: &str, args: &Json, limits: &Limits) -> Option<Reply> {
    let mut answer = execute(repo, name, args, limits)?;
    // `_meta` клиент не видит. Набору оно нужно: оригинал снимает его только после
    // того, как поделит предел ответа между репозиториями.
    if !is_in_set(args) {
        if let Json::Object(fields) = &mut answer {
            fields.retain(|field| field.0 != "_meta");
        }
    }
    Some(Reply {
        text: answer.to_text(),
        is_error: false,
    })
}
