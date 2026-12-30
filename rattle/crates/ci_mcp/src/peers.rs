//! Вызовы к серверам на других машинах: адреса даёт `serve.toml`.
//!
//! Инструмент по репозиторию другой машины выполняет её сервер, ответ отдаётся клиенту как
//! есть. Шифрования и проверки `[me].token` в этом обмене нет, как и у оригинала: кому
//! можно обращаться, решает список адресов на той стороне.

use crate::fields::field;
use crate::settings::Peer;
use ci_http::{Answer, Call, Client, ClientConfig, HttpError};
use ci_json::Json;
use ci_tools::remote::{Request, Response};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

/// Срок обычного вызова. У поиска по набору свой: остаток времени набора.
const TIME: Duration = Duration::from_secs(5);
/// Сколько ждать ответа на проверочный запрос к узлу, не уложившемуся в срок.
const PROBE_TIME: Duration = Duration::from_secs(1);

/// Что показала проверка узла, от которого не пришёл ответ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeState {
    /// Сервер отвечает: не уложился сам запрос.
    Answers,
    /// Соединение принимается, но ответа нет.
    Silent,
    /// Соединение не устанавливается.
    Unreachable,
}

/// Причина отказа и совет по состоянию узла.
pub fn advice(node: NodeState, tool: &str, time: Duration) -> (&'static str, String) {
    let narrower = narrower(tool);
    match node {
        NodeState::Answers => {
            // Десятые доли секунды, с округлением.
            let tenths = (time.as_millis() + 50) / 100;
            let seconds = if tenths % 10 == 0 {
                format!("{}", tenths / 10)
            } else {
                format!("{}.{}", tenths / 10, tenths % 10)
            };
            let hint = format!(
                "Узел работает, но запрос не уложился в {seconds} с. Тот же запрос, скорее всего, \
                 снова не успеет: {narrower}."
            );
            ("timeout", hint)
        }
        NodeState::Silent => (
            "not_responding",
            // Узлы до 1.29.0 молчат и тогда, когда просто заняты тяжёлым запросом.
            format!(
                "Узел принимает соединение, но не отвечает и на проверочный запрос: завис либо \
                 занят тяжёлым запросом, возможно этим же. Сузьте запрос: {narrower}. Если не \
                 проходит и простой запрос, проверьте службу serve на этом узле."
            ),
        ),
        NodeState::Unreachable => (
            "unreachable",
            "Соединение с узлом не устанавливается: serve не запущен, узел выключен либо в \
             serve.toml неверный адрес или порт."
                .to_string(),
        ),
    }
}

/// Чем сузить запрос или каким инструментом его заменить.
fn narrower(tool: &str) -> &'static str {
    match tool {
        "search_function" | "search_class" => {
            "задайте или сузьте `path_glob` и `language`, а при известном имени возьмите \
             `find_symbol`"
        }
        "search_text" | "grep_body" | "grep_code" | "grep_text" | "find_symbol"
        | "get_function" | "get_class" | "get_callees" => {
            "задайте или сузьте `path_glob` и `language`"
        }
        "get_callers" => "задайте или сузьте `path_glob` и `callee_path_glob`",
        "list_files" => "задайте или сузьте `path_prefix` и `path_glob`",
        "query_call_sites" => {
            "укажите вызывающую процедуру в `caller` либо возьмите `get_callers` с `path_glob`"
        }
        "get_call_tree" => "уменьшите `depth` и `max_nodes`",
        "find_path" | "find_path_bsl" | "find_data_path" => "уменьшите `max_depth`",
        "get_data_links" | "posting_map" => "уменьшите `depth`",
        "find_references" => "запросите один раздел через `section`",
        "get_object_profile" | "get_object_structure" => {
            "запросите нужные разделы через `sections`"
        }
        "git_changed_files" => "сократите промежуток `from`–`to` или сузьте `path_glob`",
        "git_changed_functions" => {
            "сократите промежуток `from`–`to`, сузьте `path_glob` либо возьмите \
             `git_changed_files`, а затем `git_diff` по нужному файлу"
        }
        "git_changes_by_object" => {
            "сократите промежуток `from`–`to` либо возьмите `git_changed_files` с `path_glob`"
        }
        "git_diff" => "сократите промежуток `from`–`to`",
        "git_log" => "укажите файл или папку в `path`",
        "bsl_sql" => "добавьте в запрос условие отбора и `LIMIT` или разбейте его на части",
        _ => "уточните имя или путь в параметрах",
    }
}

pub struct Peers {
    client: Client,
}

/// Почему другая машина не выполнила свою часть поиска по набору.
pub struct Trouble {
    pub payload: Json,
    /// Сколько файлов она успела просмотреть, неизвестно.
    pub is_count_lost: bool,
}

fn url_of(peer: &Peer, name: &str) -> String {
    // Адрес IPv6 в ссылке стоит в скобках.
    if peer.ip.contains(':') {
        format!("http://[{}]:{}/federate/{name}", peer.ip, peer.port)
    } else {
        format!("http://{}:{}/federate/{name}", peer.ip, peer.port)
    }
}

/// Ответ вместо данных: другая машина не согласна.
pub fn refusal(tool: &str, ip: &str, message: String) -> Json {
    let failure = HttpFailure {
        message,
        node: None,
        is_late: false,
    };
    explain(tool, tool, ip, failure)
}

/// Отказ с причиной и советом, если состояние узла проверено. `name` — часть адреса, `tool` —
/// инструмент: у инструментов расширения адрес общий.
fn explain(name: &str, tool: &str, ip: &str, failure: HttpFailure) -> Json {
    let mut fields = vec![
        field("status", Json::text("federation_error")),
        field("tool", Json::text(name)),
        field("ip", Json::text(ip)),
        field("message", Json::String(failure.message)),
    ];
    if let Some(node) = failure.node {
        let (reason, hint) = advice(node, tool, TIME);
        fields.push(field("reason", Json::text(reason)));
        fields.push(field("hint", Json::String(hint)));
    }
    let mut out = Json::Object(fields);
    out.sort_keys();
    out
}

impl Default for Peers {
    fn default() -> Peers {
        Peers::new()
    }
}

impl Peers {
    pub fn new() -> Peers {
        let mut config = ClientConfig::new();
        config.connect_time = TIME;
        config.time = TIME;
        Peers {
            client: Client::new(config),
        }
    }

    /// Все вызовы только читают, поэтому оборванный можно повторить: отложенное соединение
    /// другая сторона закрывает и в тот миг, когда по нему уходит запрос.
    fn send(&self, mut call: Call, time: Duration) -> Result<Answer, HttpError> {
        let started = Instant::now();
        call.time = Some(time);
        match self.client.send(&call) {
            Err(HttpError::Closed) => {
                call.time = Some(time.saturating_sub(started.elapsed()));
                self.client.send(&call)
            }
            outcome => outcome,
        }
    }

    /// Узел завис, недоступен или просто не успел? Ответом считается любой статус: узлы
    /// прежних версий этого адреса не знают и вернут 404.
    fn probe(&self, peer: &Peer) -> NodeState {
        let started = Instant::now();
        let mut is_open = false;
        if let Ok(addresses) = (peer.ip.as_str(), peer.port).to_socket_addrs() {
            for address in addresses {
                let left = PROBE_TIME.saturating_sub(started.elapsed());
                if !is_open && !left.is_zero() {
                    is_open = TcpStream::connect_timeout(&address, left).is_ok();
                }
            }
        }
        if !is_open {
            return NodeState::Unreachable;
        }
        let mut call = Call::get(url_of(peer, "ping").as_str());
        call.time = Some(PROBE_TIME.saturating_sub(started.elapsed()));
        match self.client.send(&call) {
            Ok(_) => NodeState::Answers,
            Err(_) => NodeState::Silent,
        }
    }

    /// Состояние узла после неудачи. Узел, который ответил ошибкой или оборвал соединение,
    /// проверять незачем.
    fn state_after(&self, peer: &Peer, error: &HttpError) -> Option<NodeState> {
        match error {
            HttpError::Timeout => Some(self.probe(peer)),
            HttpError::Connect(_) => Some(NodeState::Unreachable),
            _ => None,
        }
    }

    fn post(&self, peer: &Peer, name: &str, params: &Json) -> Result<String, HttpFailure> {
        let url = url_of(peer, name);
        let call = Call::post_json(url.as_str(), params.to_text().as_str());
        match self.send(call, TIME) {
            Ok(answer) if answer.is_success() => Ok(answer.text()),
            Ok(answer) => Err(HttpFailure {
                message: format!(
                    "{url} вернул статус {}: {}",
                    answer.status_text(),
                    answer.text()
                ),
                node: None,
                is_late: false,
            }),
            Err(error) => Err(HttpFailure {
                message: format!("HTTP-запрос к {url} упал: {error}"),
                node: self.state_after(peer, &error),
                is_late: error == HttpError::Timeout,
            }),
        }
    }

    /// Ответ другой машины или объяснение, почему его нет. `name` — часть адреса после
    /// `/federate/`.
    pub fn ask(&self, peer: &Peer, name: &str, params: &Json) -> String {
        match self.post(peer, name, params) {
            Ok(text) => text,
            Err(failure) => {
                let tool = params
                    .get("tool_name")
                    .and_then(|tool: &Json| tool.as_str());
                explain(name, tool.unwrap_or(name), peer.ip.as_str(), failure).to_text()
            }
        }
    }

    /// Строка о репозитории другой машины для `get_stats` без `repo`.
    pub fn stats(&self, peer: &Peer) -> Json {
        let row = |status: &str, name: &str, text: String| {
            Json::Object(vec![
                field("repo", Json::text(peer.alias.as_str())),
                field("ip", Json::text(peer.ip.as_str())),
                field("status", Json::text(status)),
                field(name, Json::String(text)),
            ])
        };
        let params = Json::Object(vec![field("repo", Json::text(peer.alias.as_str()))]);
        match self.post(peer, "get_stats", &params) {
            Ok(text) => match Json::parse(text.as_str()) {
                Ok(value) => value,
                Err(_) => row("parse_error", "raw", text),
            },
            Err(failure) if failure.is_late => row(
                "unreachable",
                "error",
                format!("timeout {}s", TIME.as_secs()),
            ),
            Err(failure) => explain("get_stats", "get_stats", peer.ip.as_str(), failure),
        }
    }

    /// Часть поиска по набору. Прежние версии сервера такого адреса не знают, а вызвать у
    /// них обычный инструмент нельзя: он ищет без общих пределов.
    pub fn search(&self, peer: &Peer, request: &Request) -> Result<Response, Trouble> {
        let url = url_of(peer, "bounded_search");
        let mut call = Call::post_json(url.as_str(), request.to_json().to_text().as_str());
        call.max_body = Some(request.most_bytes());
        let time = Duration::from_millis(request.time_ms);
        let trouble = |reason: &str, message: String, is_count_lost: bool| {
            Err(Trouble {
                payload: Json::Object(vec![
                    field("error", Json::String(format!("bounded_search: {message}"))),
                    field("reason", Json::text(reason)),
                ]),
                is_count_lost,
            })
        };
        let explained = |node: NodeState, message: String, is_count_lost: bool| {
            let (state, hint) = advice(node, request.tool.as_str(), time);
            Err(Trouble {
                payload: Json::Object(vec![
                    field("error", Json::String(format!("bounded_search: {message}"))),
                    field("hint", Json::String(hint)),
                    field("node", Json::text(state)),
                    field("reason", Json::text("remote_error")),
                ]),
                is_count_lost,
            })
        };
        let broken = |message: String| trouble("remote_error", message, true);
        let answer = match self.send(call, time) {
            Ok(answer) => answer,
            Err(HttpError::Connect(error)) => {
                let message = HttpError::Connect(error).to_string();
                return explained(NodeState::Unreachable, message, false);
            }
            Err(HttpError::Timeout) => {
                let message = "bounded_search timeout".to_string();
                return explained(self.probe(peer), message, true);
            }
            Err(HttpError::TooLarge(_)) => {
                return broken("bounded_search response_bytes".to_string());
            }
            Err(error) => return broken(error.to_string()),
        };
        if !answer.is_success() {
            let message = format!("bounded_search HTTP {}", answer.status_text());
            return if answer.status == 404 {
                trouble("unsupported_remote", message, false)
            } else {
                broken(message)
            };
        }
        let text = answer.text();
        let value = match Json::parse(text.as_str()) {
            Ok(value) => value,
            Err(error) => return broken(error.describe(text.as_str())),
        };
        match Response::from_json(&value, request) {
            Ok(response) => Ok(response),
            Err(message) => broken(message),
        }
    }
}

struct HttpFailure {
    message: String,
    node: Option<NodeState>,
    is_late: bool,
}
