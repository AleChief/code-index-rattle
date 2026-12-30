//! Протокол MCP поверх JSON-RPC 2.0: одно сообщение на строку.
//!
//! Повторяет наблюдаемое поведение `rmcp` 3.11 в сервере оригинала. Клиент начинает
//! либо с `initialize`, либо, по версии 2026-07-28, сразу с запроса, у которого версия и
//! возможности клиента лежат в `_meta`.

use crate::VERSION;
use crate::fields::field;
use crate::greeting;
use crate::input::MAX_LINE;
use crate::rpc::{self, RpcError};
use crate::tools::{Answer, Tools};
use ci_json::Json;

pub const SERVER_NAME: &str = "code-index-mcp";

/// Версии, которые начинаются с `initialize`, по возрастанию.
const SESSION_VERSIONS: [&str; 4] = ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];
const LATEST_SESSION_VERSION: &str = "2025-11-25";
/// Версия без `initialize`.
pub const INLINE_VERSION: &str = "2026-07-28";

const META_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const META_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const META_SERVER: &str = "io.modelcontextprotocol/serverInfo";

const LOG_LEVELS: [&str; 8] = [
    "debug",
    "info",
    "notice",
    "warning",
    "error",
    "critical",
    "alert",
    "emergency",
];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    /// Клиент ещё не выбрал, как начать.
    Opening,
    Session,
    /// Каждый запрос несёт версию и возможности в `_meta`.
    Inline,
}

/// Запрос после проверки параметров.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Initialize {
        version: String,
    },
    Ping,
    Discover,
    ListTools,
    CallTool {
        name: String,
        arguments: Option<Json>,
    },
    /// Метод MCP, которого у сервера нет.
    Absent,
    /// Незнакомый метод или знакомый с неверными параметрами.
    Unknown,
}

/// Что запрос сообщил о клиенте в `_meta`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Meta {
    pub version: Option<String>,
    pub has_capabilities: bool,
}

/// Вызов инструмента: ответ на него ждут отдельно от остальных сообщений.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub id: Json,
    pub name: String,
    pub arguments: Option<Json>,
    pub is_modern: bool,
}

/// Что делать с сообщением.
#[derive(Debug, Clone, PartialEq)]
pub enum Work {
    Nothing,
    Answer(String),
    Call(ToolCall),
}

/// Сообщение клиента после разбора.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Request {
        id: Json,
        method: String,
        request: Request,
        meta: Meta,
    },
    Notification,
    /// Ответ клиента: сервер запросов не шлёт, поэтому он никому не нужен.
    Response,
    Unrecognized,
}

/// Состояние разговора с клиентом.
pub struct Conversation {
    phase: Phase,
}

pub fn too_long() -> String {
    let message = format!("Parse error: строка длиннее {MAX_LINE} байт");
    rpc::error(None, RpcError::new(rpc::PARSE_ERROR, message))
}

fn parse_error(reason: &str) -> Work {
    let message = format!("Parse error: {reason}");
    Work::Answer(rpc::error(None, RpcError::new(rpc::PARSE_ERROR, message)))
}

fn invalid_request() -> Work {
    let error = RpcError::new(rpc::INVALID_REQUEST, "Invalid request".to_string());
    Work::Answer(rpc::error(None, error))
}

/// Ответ на вызов инструмента.
pub fn call_answer(call: &ToolCall, outcome: Result<Answer, RpcError>) -> String {
    let id = call.id.clone();
    match outcome {
        Ok(answer) => rpc::result(id, call_result(answer, call.is_modern)),
        Err(error) => rpc::error(Some(id), error),
    }
}

/// Уведомление о том, что `tools/list` теперь отвечает иначе.
pub fn tools_changed() -> String {
    Json::Object(vec![
        field("jsonrpc", Json::text("2.0")),
        field("method", Json::text("notifications/tools/list_changed")),
    ])
    .to_text()
}

impl Default for Conversation {
    fn default() -> Conversation {
        Conversation::new()
    }
}

impl Conversation {
    pub fn new() -> Conversation {
        Conversation {
            phase: Phase::Opening,
        }
    }

    /// Разговор, в котором `initialize` уже был.
    pub fn in_session() -> Conversation {
        Conversation {
            phase: Phase::Session,
        }
    }

    /// Запрос сам по себе: версия и возможности клиента лежат в нём.
    pub fn inline() -> Conversation {
        Conversation {
            phase: Phase::Inline,
        }
    }

    /// Прошёл ли клиент `initialize`: только такому шлются уведомления.
    pub fn is_initialized(&self) -> bool {
        self.phase == Phase::Session
    }

    /// Начал ли клиент разговор: `ping` и `server/discover` его ещё не начинают.
    pub fn is_started(&self) -> bool {
        self.phase != Phase::Opening
    }

    /// Разбирает строку без перевода строки.
    pub fn handle(&mut self, tools: &Tools, line: &[u8]) -> Work {
        let text = match std::str::from_utf8(line) {
            Ok(text) => text,
            Err(_) => return parse_error("сообщение не в UTF-8"),
        };
        let text = match text.strip_prefix('\u{feff}') {
            Some(rest) => rest,
            None => text,
        };
        if text.trim().is_empty() {
            return Work::Nothing;
        }
        let message = match Json::parse(text) {
            Ok(message) => message,
            Err(error) => return parse_error(error.describe(text).as_str()),
        };
        self.message(tools, &message)
    }

    fn message(&mut self, tools: &Tools, message: &Json) -> Work {
        match read_message(message) {
            Message::Request {
                id,
                method,
                request,
                meta,
            } => self.answer(tools, id, request, method.as_str(), &meta),
            Message::Notification | Message::Response => Work::Nothing,
            Message::Unrecognized if is_foreign(message) => Work::Nothing,
            Message::Unrecognized => invalid_request(),
        }
    }

    /// Отвечает на разобранный запрос.
    pub fn answer(
        &mut self,
        tools: &Tools,
        id: Json,
        request: Request,
        method: &str,
        meta: &Meta,
    ) -> Work {
        match self.request(tools, request, method, meta) {
            Ok(Outcome::Result(result)) => Work::Answer(rpc::result(id, result)),
            Ok(Outcome::Call {
                name,
                arguments,
                is_modern,
            }) => Work::Call(ToolCall {
                id,
                name,
                arguments,
                is_modern,
            }),
            Err(error) => Work::Answer(rpc::error(Some(id), error)),
        }
    }

    fn request(
        &mut self,
        tools: &Tools,
        request: Request,
        method: &str,
        meta: &Meta,
    ) -> Result<Outcome, RpcError> {
        if let Request::Initialize { version } = &request {
            if self.phase == Phase::Opening {
                self.phase = Phase::Session;
            }
            return Ok(Outcome::Result(initialize(version.as_str())));
        }
        if self.phase == Phase::Opening {
            // `ping` спецификация разрешает до начала сеанса.
            if request == Request::Ping {
                return Ok(Outcome::Result(Json::Object(Vec::new())));
            }
            check_metadata(meta)?;
        }
        if let Some(version) = &meta.version {
            check_version(version.as_str())?;
        }
        // Проба `server/discover` ничего не выбирает.
        if self.phase == Phase::Opening && request != Request::Discover {
            self.phase = Phase::Inline;
        }
        let is_modern = is_inline_version(&meta.version);
        let is_inline = is_modern || self.phase == Phase::Inline || request == Request::Discover;
        if is_inline {
            check_metadata(meta)?;
        }
        respond(tools, request, method, is_modern, is_inline)
    }
}

/// Разбирает сообщение клиента.
pub fn read_message(message: &Json) -> Message {
    let is_versioned = match message.get("jsonrpc") {
        Some(version) => version.as_str() == Some("2.0"),
        None => false,
    };
    if !is_versioned {
        return Message::Unrecognized;
    }
    let id = message.get("id");
    let method = match message.get("method") {
        Some(Json::String(method)) => method.as_str(),
        Some(_) => return Message::Unrecognized,
        None => {
            return if is_response(message, id) {
                Message::Response
            } else {
                Message::Unrecognized
            };
        }
    };
    if message.get("result").is_some() || message.get("error").is_some() {
        return Message::Unrecognized;
    }
    let params = match message.get("params") {
        None | Some(Json::Null) => None,
        Some(params) => {
            if params.as_object().is_none() {
                return Message::Unrecognized;
            }
            Some(params)
        }
    };
    let meta = match read_meta(params) {
        Some(meta) => meta,
        None => return Message::Unrecognized,
    };
    let id = match id {
        None => return Message::Notification,
        Some(id) => match read_id(id) {
            Some(id) => id,
            None => return Message::Unrecognized,
        },
    };
    Message::Request {
        id,
        method: method.to_string(),
        request: read_request(method, params),
        meta,
    }
}

/// Неразборчивое уведомление не из MCP, например от клиента LSP: на него не отвечают.
fn is_foreign(message: &Json) -> bool {
    let method = match message.get("method") {
        Some(Json::String(method)) => method.as_str(),
        _ => return false,
    };
    if message.get("id").is_none() {
        return !STANDARD_METHODS.contains(&method) && !STANDARD_NOTES.contains(&method);
    }
    method.starts_with("notifications/") && !STANDARD_NOTES.contains(&method)
}

const STANDARD_METHODS: [&str; 18] = [
    "initialize",
    "ping",
    "server/discover",
    "prompts/get",
    "prompts/list",
    "resources/list",
    "resources/read",
    "resources/subscribe",
    "resources/unsubscribe",
    "resources/templates/list",
    "subscriptions/listen",
    "tools/call",
    "tools/list",
    "completion/complete",
    "elicitation/create",
    "logging/setLevel",
    "roots/list",
    "sampling/createMessage",
];

const STANDARD_NOTES: [&str; 10] = [
    "notifications/cancelled",
    "notifications/initialized",
    "notifications/message",
    "notifications/progress",
    "notifications/prompts/list_changed",
    "notifications/resources/list_changed",
    "notifications/resources/updated",
    "notifications/roots/list_changed",
    "notifications/subscriptions/acknowledged",
    "notifications/tools/list_changed",
];

/// Результат запроса или вызов, который ещё предстоит выполнить.
enum Outcome {
    Result(Json),
    Call {
        name: String,
        arguments: Option<Json>,
        is_modern: bool,
    },
}

/// Отвечает на проверенный запрос. `is_inline` — у запроса нет сеанса.
fn respond(
    tools: &Tools,
    request: Request,
    method: &str,
    is_modern: bool,
    is_inline: bool,
) -> Result<Outcome, RpcError> {
    let result = match request {
        Request::Discover => discover(),
        Request::Ping if is_inline => return Err(absent(method)),
        Request::Ping => Json::Object(Vec::new()),
        Request::ListTools => list_tools(tools.list(), is_modern),
        Request::CallTool { name, arguments } => {
            return Ok(Outcome::Call {
                name,
                arguments,
                is_modern,
            });
        }
        Request::Absent => return Err(absent(method)),
        Request::Initialize { .. } | Request::Unknown => return Err(unknown(method)),
    };
    Ok(Outcome::Result(result))
}

fn is_inline_version(version: &Option<String>) -> bool {
    match version {
        Some(version) => version.as_str() == INLINE_VERSION,
        None => false,
    }
}

/// 2^53: дальше `f64` уже не говорит, какое целое прислали.
const EXACT_LIMIT: f64 = 9_007_199_254_740_992.0;

/// Строка или целое число; `1.0` и `1e2` — тоже целые.
fn read_id(id: &Json) -> Option<Json> {
    match id {
        Json::Int(number) => Some(Json::Int(*number)),
        Json::String(text) => Some(Json::text(text.as_str())),
        Json::Float(number) => {
            if *number <= -EXACT_LIMIT || *number >= EXACT_LIMIT {
                return None;
            }
            let whole = *number as i64;
            if whole as f64 == *number {
                Some(Json::Int(whole))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Правильный ли это ответ клиента: `result` с `id` или `error` с кодом и текстом.
fn is_response(message: &Json, id: Option<&Json>) -> bool {
    if message.get("result").is_some() {
        return match id {
            Some(id) => read_id(id).is_some(),
            None => false,
        };
    }
    match message.get("error") {
        Some(error) => {
            let has_code = match error.get("code") {
                Some(code) => code.as_i64().is_some(),
                None => false,
            };
            has_code && is_text(error, "message")
        }
        None => false,
    }
}

/// `None` — `_meta` есть, но это не объект.
fn read_meta(params: Option<&Json>) -> Option<Meta> {
    let mut meta = Meta {
        version: None,
        has_capabilities: false,
    };
    let value = match params {
        Some(params) => match params.get("_meta") {
            None | Some(Json::Null) => return Some(meta),
            Some(value) => value,
        },
        None => return Some(meta),
    };
    value.as_object()?;
    if let Some(Json::String(version)) = value.get(META_VERSION) {
        meta.version = Some(version.clone());
    }
    meta.has_capabilities = match value.get(META_CAPABILITIES) {
        Some(capabilities) => greeting::is_capabilities(capabilities),
        None => false,
    };
    Some(meta)
}

fn is_text(object: &Json, name: &str) -> bool {
    match object.get(name) {
        Some(value) => value.as_str().is_some(),
        None => false,
    }
}

fn is_object(object: &Json, name: &str) -> bool {
    match object.get(name) {
        Some(value) => value.as_object().is_some(),
        None => false,
    }
}

fn text_of(object: &Json, name: &str) -> Option<String> {
    match object.get(name) {
        Some(Json::String(text)) => Some(text.clone()),
        _ => None,
    }
}

fn read_request(method: &str, params: Option<&Json>) -> Request {
    match method {
        "ping" => return Request::Ping,
        "tools/list" => return Request::ListTools,
        "resources/list" | "resources/templates/list" | "prompts/list" | "skills/list" => {
            return Request::Absent;
        }
        _ => {}
    }
    // Остальным методам параметры обязательны.
    let params = match params {
        Some(params) => params,
        None => return Request::Unknown,
    };
    let is_valid = match method {
        "server/discover" => return Request::Discover,
        "initialize" => return read_initialize(params),
        "tools/call" => return read_call(params),
        "resources/read"
        | "resources/subscribe"
        | "resources/unsubscribe"
        | "skills/get"
        | "resources/directory/read" => is_text(params, "uri"),
        "prompts/get" => is_text(params, "name"),
        "tasks/get" | "tasks/cancel" => is_text(params, "taskId"),
        "tasks/update" => is_text(params, "taskId") && is_object(params, "inputResponses"),
        "completion/complete" => is_object(params, "ref") && is_object(params, "argument"),
        "subscriptions/listen" => is_object(params, "notifications"),
        "logging/setLevel" => is_log_level(params),
        _ => false,
    };
    if is_valid {
        Request::Absent
    } else {
        Request::Unknown
    }
}

fn is_log_level(params: &Json) -> bool {
    if let Some(Json::String(level)) = params.get("level") {
        for known in LOG_LEVELS {
            if known == level.as_str() {
                return true;
            }
        }
    }
    false
}

fn read_initialize(params: &Json) -> Request {
    let (Some(client), Some(capabilities)) = (params.get("clientInfo"), params.get("capabilities"))
    else {
        return Request::Unknown;
    };
    match text_of(params, "protocolVersion") {
        Some(version) if greeting::is_client(client) && greeting::is_capabilities(capabilities) => {
            Request::Initialize { version }
        }
        _ => Request::Unknown,
    }
}

fn read_call(params: &Json) -> Request {
    let arguments = match params.get("arguments") {
        None | Some(Json::Null) => None,
        Some(arguments) => {
            if arguments.as_object().is_none() {
                return Request::Unknown;
            }
            Some(arguments.clone())
        }
    };
    match text_of(params, "name") {
        Some(name) => Request::CallTool { name, arguments },
        None => Request::Unknown,
    }
}

/// Обязательные поля `_meta`, которых в запросе нет.
pub fn missing_metadata(meta: &Meta) -> Vec<&'static str> {
    let mut missing: Vec<&'static str> = Vec::new();
    if meta.version.is_none() {
        missing.push(META_VERSION);
    }
    if !meta.has_capabilities {
        missing.push(META_CAPABILITIES);
    }
    missing
}

fn check_metadata(meta: &Meta) -> Result<(), RpcError> {
    let missing = missing_metadata(meta);
    if missing.is_empty() {
        return Ok(());
    }
    Err(RpcError::invalid_params(format!(
        "request _meta is missing or has malformed required fields: {}",
        missing.join(", ")
    )))
}

fn supported_versions() -> Json {
    let mut versions = Vec::new();
    for version in SESSION_VERSIONS {
        versions.push(Json::text(version));
    }
    versions.push(Json::text(INLINE_VERSION));
    Json::Array(versions)
}

fn check_version(version: &str) -> Result<(), RpcError> {
    if version == INLINE_VERSION || is_session_version(version) {
        return Ok(());
    }
    let message = "Unsupported protocol version".to_string();
    let mut error = RpcError::new(rpc::UNSUPPORTED_VERSION, message);
    error.data = Some(Json::Object(vec![
        field("requested", Json::text(version)),
        field("supported", supported_versions()),
    ]));
    Err(error)
}

pub fn is_session_version(version: &str) -> bool {
    for known in SESSION_VERSIONS {
        if known == version {
            return true;
        }
    }
    false
}

fn absent(method: &str) -> RpcError {
    RpcError::new(rpc::METHOD_NOT_FOUND, method.to_string())
}

fn unknown(method: &str) -> RpcError {
    let mut error = RpcError::new(
        rpc::METHOD_NOT_FOUND,
        format!(
            "Method '{method}' is not supported. code-index serves the standard MCP methods: \
             initialize, notifications/initialized, tools/list, tools/call. The connection stays \
             open — send notifications/initialized, then tools/list."
        ),
    );
    let mut supported = Vec::new();
    for name in [
        "initialize",
        "notifications/initialized",
        "tools/list",
        "tools/call",
    ] {
        supported.push(Json::text(name));
    }
    error.data = Some(Json::Object(vec![field(
        "supported",
        Json::Array(supported),
    )]));
    error
}

fn server_info() -> Json {
    Json::Object(vec![
        field("name", Json::text(SERVER_NAME)),
        field("version", Json::text(VERSION)),
    ])
}

fn capabilities() -> Json {
    let tools = Json::Object(vec![field("listChanged", Json::Bool(true))]);
    Json::Object(vec![field("tools", tools)])
}

fn initialize(requested: &str) -> Json {
    let version = if is_session_version(requested) {
        requested
    } else {
        LATEST_SESSION_VERSION
    };
    Json::Object(vec![
        field("protocolVersion", Json::text(version)),
        field("capabilities", capabilities()),
        field("serverInfo", server_info()),
    ])
}

fn discover() -> Json {
    Json::Object(vec![
        field("resultType", Json::text("complete")),
        field("supportedVersions", supported_versions()),
        field("capabilities", capabilities()),
        field("ttlMs", Json::Int(0)),
        field("cacheScope", Json::text("private")),
        field(
            "_meta",
            Json::Object(vec![field(META_SERVER, server_info())]),
        ),
    ])
}

fn list_tools(tools: Json, is_modern: bool) -> Json {
    let mut fields = Vec::new();
    if is_modern {
        fields.push(field("resultType", Json::text("complete")));
        fields.push(field("ttlMs", Json::Int(0)));
        fields.push(field("cacheScope", Json::text("private")));
    }
    fields.push(field("tools", tools));
    Json::Object(fields)
}

fn call_result(answer: Answer, is_modern: bool) -> Json {
    let mut fields = Vec::new();
    if is_modern {
        fields.push(field("resultType", Json::text("complete")));
    }
    let block = Json::Object(vec![
        field("type", Json::text("text")),
        field("text", Json::String(answer.text)),
    ]);
    fields.push(field("content", Json::Array(vec![block])));
    if let Some(structured) = answer.structured {
        // До 2026-07-28 здесь разрешён только объект.
        if is_modern || structured.as_object().is_some() {
            fields.push(field("structuredContent", structured));
        }
    }
    fields.push(field("isError", Json::Bool(answer.is_error)));
    Json::Object(fields)
}
