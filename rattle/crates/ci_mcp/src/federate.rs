//! Приём вызовов от серверов на других машинах: адреса `/federate/…`.
//!
//! Ответ уходит без отсева повторов и без общего предела размера: их применит сервер, к
//! которому обратился клиент. Список разрешённых инструментов тоже его дело; здесь он
//! действует только на поиск по набору. Кому можно обращаться, проверяет `http`.

use crate::answers;
use crate::fields::field;
use crate::http::{LOOK_TIME, read_json};
use crate::peers::refusal;
use crate::repos::{Repo, Step};
use crate::schema;
use crate::sets::object_of;
use crate::tools::{Call, Entry, Owner, Tools, Work, failure, is_enabled, is_listed, plain};
use ci_http::{Exchange, Request, Response};
use ci_json::Json;
use ci_tools::remote::{self, Request as Wanted, Response as Found};
use ci_tools::{Limits, Source};
use std::sync::Arc;
use std::time::{Duration, Instant};

const CORE: [&str; 18] = [
    "find_path",
    "find_symbol",
    "get_call_tree",
    "get_callees",
    "get_callers",
    "get_class",
    "get_file_summary",
    "get_function",
    "get_imports",
    "grep_body",
    "grep_code",
    "grep_text",
    "list_files",
    "read_file",
    "search_class",
    "search_function",
    "search_text",
    "stat_file",
];
const GIT: [&str; 6] = [
    "git_changed_files",
    "git_changed_functions",
    "git_changes_by_object",
    "git_diff",
    "git_log",
    "git_show_file",
];
/// Предел поиска по набору, если `[mcp].tool_timeout_sec` выключен.
const SET_TIME: Duration = Duration::from_secs(30);

/// Есть ли такой адрес.
pub fn is_known(name: &str) -> bool {
    matches!(name, "bounded_search" | "extension" | "get_stats")
        || CORE.contains(&name)
        || GIT.contains(&name)
}

pub fn answer(
    tools: &Arc<Tools>,
    own_ip: &str,
    name: &str,
    request: &Request,
    exchange: &mut Exchange,
) -> Response {
    let body = match read_json(request, exchange) {
        Ok(body) => body,
        Err(response) => return response,
    };
    if body.as_object().is_none() {
        return unreadable("invalid type, expected a map");
    }
    let outcome = match name {
        "bounded_search" => bounded(tools, &body, exchange),
        "extension" => extension(tools, own_ip, body, exchange),
        "get_stats" => stats(tools, body, exchange),
        _ => single(tools, name, body, exchange),
    };
    match outcome {
        Ok(response) | Err(response) => response,
    }
}

/// Тело не того вида, что ждёт адрес.
fn unreadable(reason: &str) -> Response {
    let text = format!("Failed to deserialize the JSON body into the target type: {reason}");
    Response::text(422, text.as_str())
}

fn done(value: &Json) -> Response {
    Response::json(200, value.to_text())
}

/// Ждёт работу, пока её ответ кому-то нужен. Отказ самого сервера — статус 503.
fn wait(tools: &Tools, work: &Work, exchange: &Exchange) -> Response {
    loop {
        let outcome = match tools.wait_work(work, LOOK_TIME) {
            Some(outcome) => outcome,
            None if exchange.is_peer_gone() || exchange.is_stopping() => tools.give_up(work),
            None => continue,
        };
        return match outcome {
            Ok(reply) if !reply.is_error => Response::json(200, reply.text),
            Ok(reply) => Response::text(503, reply.text.as_str()),
            Err(error) => Response::text(503, error.message.as_str()),
        };
    }
}

/// Репозиторий этой машины. Ошибка — ответ со статусом 200: вызывающая сторона отдаст его
/// клиенту вместо данных.
fn check_repo(tools: &Tools, alias: &str, tool: &str) -> Result<(), Response> {
    match tools.find(alias) {
        Some(Entry::Here(_)) => Ok(()),
        Some(Entry::There(peer)) => Err(done(&refusal(
            tool,
            peer.ip.as_str(),
            format!(
                "Конфиги разошлись: репо '{alias}' помечен local на удалённой стороне, но у нас \
                 он указывает на ip={}",
                peer.ip
            ),
        ))),
        None => Err(done(&answers::unknown_repo(
            alias,
            tools.aliases().as_slice(),
        ))),
    }
}

fn call_of(tools: &Tools, name: &str, owner: Owner, arguments: Json) -> Call {
    let started = Instant::now();
    Call {
        name: name.to_string(),
        owner,
        arguments,
        aliases: tools.aliases(),
        set: None,
        started,
        limits: tools.settings.limits.until(tools.tool_end(started)),
    }
}

/// Обычный инструмент по одному репозиторию.
fn single(
    tools: &Arc<Tools>,
    name: &str,
    body: Json,
    exchange: &Exchange,
) -> Result<Response, Response> {
    let is_git = GIT.contains(&name);
    let problem = if is_git {
        ci_git::check_args(name, &body).map(|reply| reply.text)
    } else {
        remote::check(name, &body).err()
    };
    if let Some(problem) = problem {
        let reason = problem.strip_prefix("failed to deserialize parameters: ");
        return Err(unreadable(reason.unwrap_or(problem.as_str())));
    }
    let alias = body.get("repo").and_then(Json::as_str).unwrap_or("");
    check_repo(tools, alias, name)?;
    let arguments = if is_git {
        body
    } else {
        match remote::receive(name, &body) {
            Ok(arguments) => arguments,
            Err(message) => {
                return Err(done(&Json::Object(vec![field(
                    "error",
                    Json::String(message),
                )])));
            }
        }
    };
    let owner = if is_git { Owner::Git } else { Owner::Core };
    let call = call_of(tools, name, owner, arguments);
    let work = tools.launch(name, tools.wait_time(name, false), move |tools| {
        Ok(tools.single(&call))
    });
    let response = wait(tools, &work, exchange);
    // Ответ этих инструментов оригинал не разбирает.
    if is_git || name == "stat_file" || name == "list_files" || response.status != 200 {
        return Ok(response);
    }
    Ok(done(&reprinted(response.body.as_slice())))
}

/// Ответ с ключами по возрастанию. Тексты ошибок поиска у оригинала бывают с кавычками без
/// экранирования, и такой ответ его приёмник заменяет общей ошибкой.
fn reprinted(body: &[u8]) -> Json {
    match Json::parse(String::from_utf8_lossy(body).as_ref()) {
        Ok(mut value) => {
            value.sort_keys();
            value
        }
        Err(_) => Json::Object(vec![field("error", Json::text("invalid tool JSON"))]),
    }
}

fn stats(tools: &Arc<Tools>, body: Json, exchange: &Exchange) -> Result<Response, Response> {
    if let Err(problem) = remote::check("get_stats", &body) {
        return Err(unreadable(problem.as_str()));
    }
    let alias = body.get("repo").and_then(Json::as_str).map(str::to_string);
    if let Some(alias) = &alias {
        match tools.find(alias.as_str()) {
            Some(Entry::There(peer)) => {
                let message = format!(
                    "Конфиги разошлись: репо '{alias}' помечен local у вызывающей стороны, у нас \
                     он remote (ip={})",
                    peer.ip
                );
                return Err(done(&refusal("get_stats", peer.ip.as_str(), message)));
            }
            _ => check_repo(tools, alias.as_str(), "get_stats")?,
        }
    }
    let work = tools.launch("get_stats", tools.tool_time(), move |tools| {
        let entry = match &alias {
            Some(alias) => tools.find(alias.as_str()),
            None => return Ok(plain(&answers::own_stats(tools))),
        };
        Ok(match entry {
            Some(Entry::Here(repo)) => plain(&answers::stats(tools, &repo)),
            _ => failure("репозиторий удалён из настроек"),
        })
    });
    Ok(wait(tools, &work, exchange))
}

/// Инструмент 1С: `{"tool_name", "args"}`.
fn extension(
    tools: &Arc<Tools>,
    own_ip: &str,
    body: Json,
    exchange: &Exchange,
) -> Result<Response, Response> {
    let name = match body.get("tool_name") {
        Some(Json::String(name)) => name.clone(),
        Some(_) => return Err(unreadable("tool_name: invalid type, expected a string")),
        None => return Err(unreadable("missing field `tool_name`")),
    };
    let Some(arguments) = body.get("args") else {
        return Err(unreadable("missing field `args`"));
    };
    let refuse = |message: String| Err(done(&refusal(name.as_str(), own_ip, message)));
    let Some(alias) = arguments.get("repo").and_then(Json::as_str) else {
        return refuse("extension-tool вызван без обязательного 'repo' в args".to_string());
    };
    check_repo(tools, alias, name.as_str())?;
    if !tools.has_extra(name.as_str()) {
        return refuse(format!(
            "extension-tool '{name}' не зарегистрирован на этой ноде (возможно, сборка собрана \
             без bsl-extension)"
        ));
    }
    let call = call_of(tools, name.as_str(), Owner::Extra, arguments.clone());
    let work = tools.launch(name.as_str(), tools.tool_time(), move |tools| {
        Ok(tools.single(&call))
    });
    Ok(wait(tools, &work, exchange))
}

/// Поиск по одному репозиторию набора с остатками общих пределов.
fn bounded(tools: &Arc<Tools>, body: &Json, exchange: &Exchange) -> Result<Response, Response> {
    let refuse = |message: &str| {
        let text = format!("bounded_search: {message}");
        Err(Response::text(400, text.as_str()))
    };
    let wanted = match Wanted::from_json(body) {
        Ok(wanted) => wanted,
        Err(reason) => return Err(unreadable(reason.as_str())),
    };
    let name = wanted.tool.as_str();
    if !schema::is_multi_repo(name) {
        return refuse("tool запрещён");
    }
    if !is_enabled(&tools.settings, name) {
        return refuse("tool выключен whitelist");
    }
    if wanted.args.as_object().is_none() || wanted.args.get("repos").is_some() {
        return refuse("вложенный fan-out запрещён");
    }
    let is_mass = matches!(wanted.args.get("full_names"), Some(names) if !names.is_null());
    if is_mass && !is_listed(&tools.settings.mass_mode_tools, name) {
        return refuse("массовый режим выключен");
    }
    let Some(alias) = wanted.args.get("repo").and_then(Json::as_str) else {
        return refuse("repo должен быть строковым алиасом");
    };
    let Some(Entry::Here(repo)) = tools.find(alias) else {
        return refuse("требуется зарегистрированный локальный repo");
    };
    if !wanted.is_modest(&tools.settings.limits) {
        return refuse("неверный бюджет");
    }
    let mut time = Duration::from_millis(wanted.time_ms);
    time = time.min(tools.tool_time().unwrap_or(SET_TIME));
    let most_bytes = wanted.most_bytes();
    let own = wanted.clone();
    let limits = tools
        .settings
        .limits
        .until(Instant::now().checked_add(time));
    let work = tools.launch(name, Some(time), move |tools| {
        Ok(plain(&search(tools, &repo, &own, &limits).to_json()))
    });
    let response = wait(tools, &work, exchange);
    let response = if response.status == 200 {
        response
    } else if work.is_late() {
        // Поток ещё ищет: сколько он просмотрит, неизвестно.
        done(&Found::late().to_json())
    } else {
        let message = String::from_utf8_lossy(response.body.as_slice()).into_owned();
        done(&Found::of(Json::Object(vec![field("error", Json::String(message))])).to_json())
    };
    if response.body.len() > most_bytes {
        return refuse("response_bytes");
    }
    Ok(response)
}

fn search(tools: &Tools, repo: &Repo, wanted: &Wanted, limits: &Limits) -> Found {
    let alias = repo.alias.as_str();
    let is_object = wanted.tool.as_str() == "get_object_structure";
    if is_object && let Some(answer) = answers::other_language(repo, wanted.tool.as_str()) {
        return Found::of(answer);
    }
    let step = if is_object { Step::Full } else { Step::Text };
    let snapshot = match tools.ask(repo, step, Instant::now()) {
        Ok(snapshot) => snapshot,
        Err(answer) => return Found::of(answer),
    };
    if is_object {
        return Found::of(object_of(limits, alias, &snapshot, &wanted.own_args()));
    }
    let bound = snapshot.extra.bindings(alias, &snapshot.index);
    let live = repo.live();
    let source = Source {
        alias,
        index: &snapshot.index,
        bindings: bound.get(),
        language: live.language.as_deref(),
    };
    wanted.answer(&source, limits)
}
