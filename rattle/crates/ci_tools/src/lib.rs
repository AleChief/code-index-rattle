//! Инструменты MCP поверх `Index`: поиск, граф вызовов, чтение файлов, состояние.
//!
//! Модуль на инструмент или их группу; `args` проверяет аргументы, `multi`
//! обходит набор репозиториев, `specs` описывает инструменты для `tools/list`.
//! Нераспознанные ключи, маски алиасов и репозиторий по умолчанию — дело `ci_mcp`.

pub mod args;
pub mod bindings;
mod body;
mod cap;
pub mod check;
mod derived;
mod diag;
mod files;
mod fts;
mod graph;
mod grep;
mod hints;
mod json;
mod lookup;
pub mod multi;
mod names;
pub mod page;
mod path;
mod paths;
pub use paths::{is_linked, keep_passed, sqlite_glob};
mod records;
pub mod remote;
mod scope;
mod source;
mod specs;
pub mod store;
mod symbols;
mod tree;
mod view;

pub use ci_words::unicode;
pub use derived::stays_inside;
pub use diag::{DATA_VERSION, VERSION};
pub use multi::fit as fit_many;
pub use scope::{Limits, Scope, is_past};
pub use source::Source;

use args::Args;
use bindings::{Bindings, NoBindings};
use ci_base::index::Index;
use ci_json::Json;
use json::{error, ordered};
use std::sync::Arc;
use store::Kind;

pub struct Repo {
    pub alias: String,
    pub index: Arc<Index>,
}

pub struct ToolSpec {
    pub name: &'static str,
    pub description: String,
    pub input_schema: Json,
}

/// Текст ответа инструмента — JSON, как в оригинале.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub text: String,
    pub is_error: bool,
}

/// Инструменты в том порядке, в каком их отдаёт `tools/list`. Схемы исходные: без
/// перечня алиасов, без набора репозиториев и с массовым режимом.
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

/// Вызов с пределами ответа по умолчанию.
pub fn call(repos: &[Repo], name: &str, args: &Json) -> Reply {
    call_with(repos, name, args, &Limits::standard())
}

/// Вызов инструмента. `repo` — точный алиас; четырём поискам вместо него можно
/// передать `repos` — список точных алиасов.
pub fn call_with(repos: &[Repo], name: &str, args: &Json, limits: &Limits) -> Reply {
    let mut sources = Vec::new();
    for repo in repos {
        sources.push(Source {
            alias: repo.alias.as_str(),
            index: &repo.index,
            bindings: &NoBindings,
            language: None,
        });
    }
    call_sources(&sources, name, args, limits)
}

/// Вызов по одному репозиторию с тем, что его язык знает о вызовах. `repo` в `args`
/// можно не передавать, а переданный должен совпадать с `alias`.
pub fn call_bound(
    alias: &str,
    index: &Index,
    name: &str,
    args: &Json,
    limits: &Limits,
    bindings: &dyn Bindings,
) -> Reply {
    let source = Source {
        alias,
        index,
        bindings,
        language: None,
    };
    let mut args = args.clone();
    if let Json::Object(fields) = &mut args {
        let named = fields
            .iter()
            .any(|field| field.0 == "repo" || field.0 == "repos");
        if !named && args::needs_repo(name) {
            fields.push(("repo".to_string(), Json::text(alias)));
        }
    }
    call_sources(&[source], name, &args, limits)
}

/// То же для набора репозиториев, у каждого из которых свои привязки.
pub fn call_sources(sources: &[Source], name: &str, args: &Json, limits: &Limits) -> Reply {
    if !args::is_tool(name) {
        return refusal("tool not found".to_string());
    }
    if multi::is_multi(name) && args.get("repos").is_some() {
        return match search_many(sources, name, args, limits) {
            Ok(text) => Reply {
                text,
                is_error: false,
            },
            Err(message) => refusal(message),
        };
    }
    if let ("get_function" | "get_class", Some(names)) = (name, args.get("names")) {
        if !names.is_null() {
            return refusal(format!(
                "массовый режим ('names') для tool '{name}' выключен — добавьте его в \
                 [mcp].mass_mode_tools (daemon.toml) либо передайте одиночный параметр"
            ));
        }
    }
    let args = match Args::parse(name, args) {
        Ok(args) => args,
        // Четыре поиска оригинал отвечает на это обычным ответом.
        Err(message) if multi::is_multi(name) => {
            return Reply {
                text: ordered(error(message.as_str())),
                is_error: false,
            };
        }
        Err(message) => return refusal(message),
    };
    if name == "health" {
        return reply(diag::health(&named(sources), args.flag("brief")));
    }
    if name == "get_stats" {
        return reply(diag::get_stats(
            &named(sources),
            args.maybe("repo").as_deref(),
        ));
    }
    let alias = args.text("repo");
    let source = match find_source(sources, alias.as_str()) {
        Some(source) => source,
        None => {
            let known = known_aliases(sources);
            if multi::is_multi(name) {
                return refusal(diag::unknown_repo_message(alias.as_str(), &known));
            }
            let text = diag::unknown_repo(alias.as_str(), &known).to_text();
            return Reply {
                text,
                is_error: false,
            };
        }
    };
    if multi::is_multi(name) {
        return reply(search_one(
            &source,
            name,
            &args,
            &mut Scope::single(),
            limits,
        ));
    }
    let mut scope = Scope::until(limits.deadline);
    let answer = read_one(&source, name, &args, &mut scope, limits);
    if scope.is_cut() {
        // Ответ этих инструментов не говорит, что он неполный.
        return refusal(format!("{name}: вызов прерван по сроку"));
    }
    match damage(source.index, source.bindings) {
        Some(error) => reply(error),
        None => reply(answer),
    }
}

/// Ищет в каждом репозитории набора по очереди. Ошибка — отказ всего вызова.
fn search_many(
    sources: &[Source],
    name: &str,
    args: &Json,
    limits: &Limits,
) -> Result<String, String> {
    let mut search = multi::Search::new(name, args, limits)?;
    for alias in listed_aliases(args) {
        let Some(own) = search.next(alias.as_str()) else {
            continue;
        };
        match find_source(sources, alias.as_str()) {
            Some(source) => search.here(&source, &own),
            None => search.miss(alias.as_str()),
        }
    }
    Ok(ordered(search.finish()?))
}

fn refusal(text: String) -> Reply {
    Reply {
        text,
        is_error: true,
    }
}

fn reply(answer: Json) -> Reply {
    Reply {
        text: ordered(answer),
        is_error: false,
    }
}

fn named<'a>(sources: &[Source<'a>]) -> Vec<diag::Named<'a>> {
    let mut out = Vec::new();
    for source in sources {
        out.push(diag::Named {
            alias: source.alias,
            index: source.index,
        });
    }
    out
}

fn known_aliases(sources: &[Source]) -> Vec<String> {
    let mut out = Vec::new();
    for source in sources {
        out.push(source.alias.to_string());
    }
    out.sort();
    out
}

fn listed_aliases(args: &Json) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(Json::Array(items)) = args.get("repos") {
        for item in items {
            if let Json::String(alias) = item {
                if !out.contains(alias) {
                    out.push(alias.clone());
                }
            }
        }
    }
    out
}

fn find_source<'a>(sources: &[Source<'a>], alias: &str) -> Option<Source<'a>> {
    for source in sources {
        if source.alias == alias {
            return Some(*source);
        }
    }
    None
}

/// Почему ответу верить нельзя: при чтении индекса или данных языка попалась испорченная
/// страница.
pub fn damage(index: &Index, bindings: &dyn Bindings) -> Option<Json> {
    let problem = match index.problem() {
        Some(problem) => problem,
        None => bindings.problem()?,
    };
    Some(error(
        format!(
            "индекс повреждён ({problem}): ответ был бы неполным. Перезапустите демон или \
             постройте индекс заново командой index --force"
        )
        .as_str(),
    ))
}

/// Поиски, которые работают и по одному репозиторию, и по набору.
fn search_one(
    source: &Source,
    name: &str,
    args: &Args,
    scope: &mut Scope,
    limits: &Limits,
) -> Json {
    scope.deadline = limits.deadline;
    let answer = found_in(source, name, args, scope, limits);
    match damage(source.index, source.bindings) {
        Some(error) => error,
        None => answer,
    }
}

fn found_in(source: &Source, name: &str, args: &Args, scope: &mut Scope, limits: &Limits) -> Json {
    match name {
        "find_symbol" => {
            let query = lookup::FindQuery {
                name: args.text("name"),
                language: args.maybe("language"),
                path_glob: args.first(&["path_glob", "path"]),
                window: args.window(),
            };
            lookup::find_symbol(source, &query, scope)
        }
        "list_files" => {
            let filter = files::FileFilter {
                pattern: args.first(&["pattern", "glob", "path_glob"]),
                path_prefix: args.first(&["path_prefix", "path"]),
                language: args.maybe("language"),
            };
            files::list_files(source.index, &filter, &args.window(), scope)
        }
        "grep_code" => grep_files(source, grep::Category::Code, args, scope),
        "grep_text" => grep_files(source, grep::Category::Text, args, scope),
        _ => read_one(source, name, args, scope, limits),
    }
}

fn grep_files(source: &Source, category: grep::Category, args: &Args, scope: &mut Scope) -> Json {
    let by_regex = args.first_filled(&["regex", "query"]);
    let literal = args.first_filled(&["pattern"]);
    let regex = match (&by_regex, &literal) {
        (Some(regex), _) => regex.clone(),
        (None, Some(text)) => format!("(?i){}", ci_match::escape(text.as_str())),
        (None, None) => {
            let text = match category {
                grep::Category::Code => "grep_code: укажите regex либо pattern",
                grep::Category::Text => "grep_text: укажите regex либо pattern",
            };
            return error(text);
        }
    };
    let empty_hint = match (&by_regex, &literal) {
        (None, Some(text)) => grep::literal_hint(text.as_str()),
        _ => None,
    };
    let query = grep::GrepQuery {
        regex,
        path_glob: args.first_filled(&["path_glob", "glob"]),
        language: args.maybe("language"),
        window: args.window(),
        context: args.count("context_lines").unwrap_or(0),
        empty_hint,
    };
    grep::grep(source, category, &query, scope)
}

/// Инструменты, которые отвечают по одному репозиторию.
fn read_one(source: &Source, name: &str, args: &Args, scope: &mut Scope, limits: &Limits) -> Json {
    let index = source.index;
    match name {
        "search_function" | "search_class" | "search_text" => {
            search_words(source, name, args, scope)
        }
        "get_function" => get_one(source, Kind::Function, args, scope, limits),
        "get_class" => get_one(source, Kind::Class, args, scope, limits),
        "get_callers" => graph::get_callers(source, &call_query(args)),
        "get_callees" => graph::get_callees(source, &call_query(args)),
        "find_path" => {
            let query = path::PathQuery {
                from: args.text("from"),
                to: args.text("to"),
                max_depth: args.int("max_depth"),
                language: args.maybe("language"),
            };
            path::find_path(source, &query)
        }
        "get_call_tree" => {
            let query = tree::TreeQuery {
                repo: source.alias.to_string(),
                root: args.text("root"),
                direction: args.maybe("direction"),
                max_depth: args.int("max_depth").or(args.int("depth")),
                max_nodes: args.int("max_nodes"),
                language: args.maybe("language"),
                max_response_bytes: args.count("max_response_bytes"),
                offset: args.offset(),
            };
            tree::get_call_tree(source, &query, limits)
        }
        "get_imports" => {
            let query = lookup::ImportQuery {
                file_id: args.int("file_id"),
                path: args.maybe("path"),
                module: args.maybe("module"),
                language: args.maybe("language"),
                window: args.window(),
            };
            lookup::get_imports(index, &query)
        }
        "get_file_summary" => {
            let path = args.text("path");
            let budget = limits.response_bytes;
            lookup::get_file_summary(
                index,
                path.as_str(),
                args.flag("list"),
                args.offset(),
                budget,
            )
        }
        "stat_file" => files::stat_file(index, args.text("path").as_str()),
        "read_file" => {
            let start = args.count("line_start").or(args.count("start_line"));
            let end = args.count("line_end").or(args.count("end_line"));
            files::read_file(index, args.text("path").as_str(), start, end)
        }
        "grep_body" => {
            let (pattern, regex) = body::criterion(&args);
            let query = body::BodyQuery {
                pattern,
                regex,
                language: args.maybe("language"),
                path_glob: args.first_filled(&["path_glob", "glob"]),
                window: args.window(),
                context: args.count("context_lines").unwrap_or(0),
            };
            if query.pattern.is_none() && query.regex.is_none() {
                return error(
                    "grep_body: укажите pattern= (подстрока) или regex= (regexp). Для кода вне тел функций — grep_code(regex=…); по xml/md/yaml — grep_text(regex=…).",
                );
            }
            body::grep_body(source, &query, scope)
        }
        _ => error("tool not found"),
    }
}

fn search_words(source: &Source, name: &str, args: &Args, scope: &mut Scope) -> Json {
    let query = symbols::Query {
        text: args.text("query"),
        window: args.window(),
        language: args.maybe("language"),
        path_glob: args.maybe("path_glob"),
    };
    match name {
        "search_function" => symbols::search_symbols(source, Kind::Function, &query, scope),
        "search_class" => symbols::search_symbols(source, Kind::Class, &query, scope),
        _ => symbols::search_text(source.index, &query, scope),
    }
}

fn get_one(source: &Source, kind: Kind, args: &Args, scope: &mut Scope, limits: &Limits) -> Json {
    match args.maybe("name") {
        Some(name) => {
            let query = symbols::SymbolQuery {
                name,
                path_glob: args.first(&["path_glob", "path"]),
                language: args.maybe("language"),
                offset: args.offset(),
            };
            symbols::get_symbol(source, kind, &query, scope, limits)
        }
        None => error("missing parameter: передайте 'name' — точное имя символа (строка)"),
    }
}

fn call_query(args: &Args) -> graph::CallQuery {
    graph::CallQuery {
        name: args.text("function_name"),
        language: args.maybe("language"),
        window: args.window(),
        path_glob: args.maybe("path_glob"),
        callee_path_glob: args.maybe("callee_path_glob"),
        include_event_xml: args.flag("include_event_xml"),
    }
}
