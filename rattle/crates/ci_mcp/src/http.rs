//! Много клиентов по HTTP: streamable HTTP протокола MCP и служебные адреса.
//!
//! У каждого соединения свой поток. Ответ на запрос сессии — поток событий: первым идёт
//! событие с номером, по которому клиент, потерявший соединение, попросит ответ снова.

use crate::federate;
use crate::headers::{self, SESSION, plain};
use crate::protocol::{self, Conversation, Message, Meta, Request as Method, Work};
use crate::reload::Reloader;
use crate::sessions::{EventId, Session, Sessions, Turn};
use crate::settings;
use crate::tools::Tools;
use ci_config::whitelist;
use ci_daemon::log;
use ci_http::{
    Config, Event, Exchange, Headers, HttpError, OriginRules, PING, Request, Response, Server,
    accepts, check_foreign, check_service, event_stream_headers, has_content_type,
};
use ci_json::Json;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const JSON: &str = "application/json";
const EVENTS: &str = "text/event-stream";
/// Тело запроса в байтах. У `rmcp` столько же.
const MOST_BODY: usize = 4 * 1024 * 1024;
/// Тело служебного запроса: предел `axum`.
const MOST_SERVICE_BODY: usize = 2 * 1024 * 1024;
/// Как часто поток событий пишет клиенту, что он жив.
const PING_TIME: Duration = Duration::from_secs(15);
/// Как часто долгий ответ проверяет, ждут ли его ещё.
pub const LOOK_TIME: Duration = Duration::from_millis(250);
/// Через сколько миллисекунд клиенту переподключаться.
const RETRY: u64 = 3000;
/// Соединений одновременно и сколько из них могут занять открытые потоки уведомлений:
/// остальные всегда свободны для запросов.
const MOST_CONNECTIONS: usize = 512;
const MOST_STREAMS: usize = 256;

/// Открытый поток уведомлений.
struct Stream {
    session: Arc<Session>,
    number: u64,
}

pub struct Site {
    tools: Arc<Tools>,
    sessions: Sessions,
    rules: OriginRules,
    /// Федеративный режим: список машин, которым открыт сервер, и его перечитывание. Без
    /// него сервер открыт любым адресам.
    reloader: Option<Reloader>,
    /// По порядку открытия.
    streams: Mutex<Vec<Stream>>,
}

fn lock_of<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(error) => error.into_inner(),
    }
}

fn report(text: &str) {
    log::debug(format!("HTTP: {text}"));
}

/// Занимает адрес. Обслуживать его начинает `Server::run` с обработчиком `handle`.
pub fn bind(host: &str, port: u16) -> Result<Server, String> {
    let address = match format!("{host}:{port}").parse::<SocketAddr>() {
        Ok(address) => address,
        Err(error) => return Err(format!("Некорректный host:port '{host}:{port}': {error}")),
    };
    let config = Config {
        max_connections: MOST_CONNECTIONS,
        log: report,
        ..Config::new()
    };
    match Server::bind(address, config) {
        Ok(server) => Ok(server),
        Err(error) => Err(format!("Не удалось привязаться к {address}: {error}")),
    }
}

impl Site {
    /// `hosts` — допустимые значения `Host` кроме имён самой машины.
    pub fn new(
        tools: Arc<Tools>,
        hosts: Vec<String>,
        reloader: Option<Reloader>,
    ) -> Result<Site, String> {
        let sessions = Sessions::new(tools.settings.sessions)?;
        tools.dedup.manage_sessions();
        let mut rules = OriginRules::local();
        for host in hosts {
            let is_known = rules
                .allowed_hosts
                .iter()
                .any(|known| known.eq_ignore_ascii_case(host.as_str()));
            if !is_known {
                rules.allowed_hosts.push(host);
            }
        }
        rules.allowed_origins = settings::allowed_origins();
        log::info(format!(
            "MCP /mcp принимает Host: {:?}",
            rules.allowed_hosts
        ));
        if let Some(reloader) = &reloader {
            log::info(format!(
                "IP-whitelist активен ({} адресов, включая loopback).",
                reloader.allowed().len()
            ));
        }
        Ok(Site {
            tools,
            sessions,
            rules,
            reloader,
            streams: Mutex::new(Vec::new()),
        })
    }

    /// Перечитывает `serve.toml` и `daemon.toml`. `None` — сервер работает без федерации.
    pub fn reload(&self) -> Option<Json> {
        let (result, is_changed) = self.reloader.as_ref()?.reload(&self.tools);
        if is_changed {
            log::info("Перечень инструментов изменился, отправляю tools/list_changed.".to_string());
            self.notify(protocol::tools_changed().as_str());
        }
        Some(result)
    }

    /// Рассылает уведомление всем сессиям.
    pub fn notify(&self, text: &str) {
        self.sessions.notify(text);
    }

    /// Забывает отданные ответы, которые уже не повторить. Возвращает, сколько байт занимают
    /// остальные.
    pub fn forget_replies(&self) -> usize {
        self.sessions.forget_replies()
    }

    /// Забывает просроченные сессии.
    pub fn clean(&self) {
        self.forget(self.sessions.clean());
    }

    fn forget(&self, ids: Vec<String>) {
        for id in &ids {
            self.tools.dedup.forget(id.as_str());
        }
    }

    /// Место для потока уведомлений; если их слишком много, закрывается самый старый.
    fn admit(&self, session: &Arc<Session>, number: u64) {
        let mut streams = lock_of(&self.streams);
        if streams.len() >= MOST_STREAMS {
            let oldest = streams.remove(0);
            oldest.session.leave(oldest.number);
        }
        streams.push(Stream {
            session: session.clone(),
            number,
        });
    }

    fn dismiss(&self, session: &Arc<Session>, number: u64) {
        session.leave(number);
        lock_of(&self.streams)
            .retain(|stream| stream.number != number || !Arc::ptr_eq(&stream.session, session));
    }
}

/// Обработчик всех адресов.
pub fn handle(site: &Site, request: &Request, exchange: &mut Exchange) -> Result<(), HttpError> {
    if let Some(reloader) = &site.reloader {
        let peer = request.peer_ip();
        if !whitelist::is_allowed(reloader.allowed().as_slice(), peer) {
            log::warn(format!("IP-whitelist: отказ адресу {peer}"));
            exchange.close_after();
            return exchange.respond(&Response::json(403, whitelist::refusal(peer)));
        }
    }
    let path = request.path.as_str();
    if path == "/mcp" || path.starts_with("/mcp/") {
        return match serve_mcp(site, request, exchange) {
            Ok(outcome) => outcome,
            Err(response) => exchange.respond(&response),
        };
    }
    if let Err(response) = check_service(request, &site.rules) {
        log::warn(format!("отказ чужому Host или Origin: {path}"));
        exchange.close_after();
        return exchange.respond(&response);
    }
    if let Some(reloader) = &site.reloader {
        if let Some(response) = federated(site, reloader, request, exchange) {
            return exchange.respond(&response);
        }
    }
    let response = match path {
        "/mark-dirty" | "/invalidate" | "/dedup-reset" => {
            if request.method == "POST" {
                service(site, path, request, exchange)
            } else {
                Response::new(405).with_header("allow", "POST")
            }
        }
        "/cache-stats" => {
            if request.method == "GET" || request.method == "HEAD" {
                statistics(site)
            } else {
                Response::new(405).with_header("allow", "GET,HEAD")
            }
        }
        _ => Response::new(404),
    };
    exchange.respond(&response)
}

/// Адреса, которые есть только у федеративного сервера.
fn federated(
    site: &Site,
    reloader: &Reloader,
    request: &Request,
    exchange: &mut Exchange,
) -> Option<Response> {
    let tool = request.path.strip_prefix("/federate/");
    let is_known = match tool {
        Some(tool) => federate::is_known(tool),
        None => request.path == "/reload",
    };
    if !is_known {
        return None;
    }
    if request.method != "POST" {
        return Some(Response::new(405).with_header("allow", "POST"));
    }
    match tool {
        Some(tool) => Some(federate::answer(
            &site.tools,
            reloader.ip(),
            tool,
            request,
            exchange,
        )),
        None => Some(Response::json(200, site.reload()?.to_text())),
    }
}

// ---- Служебные адреса

fn service(site: &Site, path: &str, request: &Request, exchange: &mut Exchange) -> Response {
    if path == "/dedup-reset" {
        let sessions = site.tools.dedup.reset();
        log::info(format!(
            "POST /dedup-reset — память сессионного отсева сброшена ({sessions} сессий)"
        ));
        return headers::object(vec![
            ("ok", Json::Bool(true)),
            ("sessions_reset", Json::Int(sessions as i64)),
        ]);
    }
    let body = match read_json(request, exchange) {
        Ok(body) => body,
        Err(response) => return response,
    };
    let repo = match body.get("repo").or_else(|| body.get("base")) {
        Some(Json::String(repo)) => Json::text(repo.as_str()),
        _ => Json::Null,
    };
    if path == "/mark-dirty" {
        let mut marked = 0;
        for file in items_of(&body, "files") {
            let has_path = file.get("path").and_then(Json::as_str).is_some();
            if has_path && file.get("mtime").and_then(Json::as_i64).is_some() {
                marked += 1;
            }
        }
        return headers::object(vec![
            ("ok", Json::Bool(true)),
            ("repo", repo),
            ("marked", Json::Int(marked)),
        ]);
    }
    // Ответы здесь не запоминаются, поэтому забывать нечего.
    if body.get("all") == Some(&Json::Bool(true)) {
        return headers::object(vec![("removed", Json::Int(0)), ("all", Json::Bool(true))]);
    }
    let mut files = 0;
    for path in items_of(&body, "file_paths") {
        if path.as_str().is_some() {
            files += 1;
        }
    }
    headers::object(vec![
        ("removed", Json::Int(0)),
        ("repo", repo),
        ("files", Json::Int(files)),
    ])
}

fn items_of<'a>(body: &'a Json, name: &str) -> &'a [Json] {
    match body.get(name) {
        Some(Json::Array(items)) => items.as_slice(),
        _ => &[],
    }
}

pub fn read_json(request: &Request, exchange: &mut Exchange) -> Result<Json, Response> {
    if !has_content_type(&request.headers, JSON) {
        return Err(Response::text(
            415,
            "Expected request with `Content-Type: application/json`",
        ));
    }
    let body = match exchange.read_body(MOST_SERVICE_BODY) {
        Ok(body) => body,
        Err(error) => {
            exchange.close_after();
            // Про длину говорит только 413: испорченное или оборванное тело уменьшать незачем.
            let (status, reason) = match &error {
                HttpError::TooLarge(_) => (413, "length limit exceeded".to_string()),
                HttpError::Timeout => (408, error.to_string()),
                HttpError::Protocol(refusal) => (refusal.status, refusal.text.to_string()),
                _ => (400, error.to_string()),
            };
            let text = format!("Failed to buffer the request body: {reason}");
            return Err(Response::text(status, text.as_str()));
        }
    };
    parse(body.as_slice()).map_err(|reason| {
        let text = format!("Failed to parse the request body as JSON: {reason}");
        Response::text(400, text.as_str())
    })
}

fn parse(body: &[u8]) -> Result<Json, String> {
    let text = match std::str::from_utf8(body) {
        Ok(text) => text,
        Err(_) => return Err("тело не в UTF-8".to_string()),
    };
    Json::parse(text).map_err(|error| error.describe(text))
}

fn statistics(site: &Site) -> Response {
    let (sessions, elided) = site.tools.dedup.stats();
    let recovery = site.sessions.stats();
    let number = |value: u64| Json::Int(i64::try_from(value).unwrap_or(i64::MAX));
    let mut saved = Json::Object(vec![
        ("saved".to_string(), number(recovery.saved as u64)),
        ("bytes".to_string(), number(recovery.bytes as u64)),
        ("loads".to_string(), number(recovery.loads)),
        ("expired".to_string(), number(recovery.expired)),
        ("evicted".to_string(), number(recovery.evicted)),
        ("oversized".to_string(), number(recovery.oversized)),
    ]);
    saved.sort_keys();
    let mut fields = vec![
        ("enabled", Json::Bool(false)),
        ("dedup_enabled", Json::Bool(site.tools.dedup.is_enabled())),
        ("dedup_sessions", number(sessions as u64)),
        ("session_recovery", saved),
        ("dedup_elided_rows", number(elided)),
    ];
    for name in ["entries", "hits", "misses", "invalidations", "dirty_files"] {
        fields.push((name, Json::Int(0)));
    }
    headers::object(fields)
}

// ---- MCP

/// Ошибка — готовый ответ, который ещё не отправлен.
type Handled = Result<Result<(), HttpError>, Response>;

fn not_allowed() -> Response {
    plain(405, "Method Not Allowed").with_header("allow", "POST")
}

fn no_session_id() -> Response {
    plain(400, "Bad Request: Session ID is required")
}

fn unknown_session() -> Response {
    Response::text(
        404,
        "Not Found: Session not found. Send initialize without Mcp-Session-Id, then retry.",
    )
}

fn serve_mcp(site: &Site, request: &Request, exchange: &mut Exchange) -> Handled {
    check_foreign(request, &site.rules)?;
    match request.method.as_str() {
        "POST" => post(site, request, exchange),
        "GET" => get(site, request, exchange),
        "DELETE" => delete(site, request, exchange),
        _ => Err(plain(405, "Method Not Allowed").with_header("allow", "GET, POST, DELETE")),
    }
}

fn post(site: &Site, request: &Request, exchange: &mut Exchange) -> Handled {
    if !accepts(&request.headers, JSON) || !accepts(&request.headers, EVENTS) {
        return Err(plain(
            406,
            "Not Acceptable: Client must accept both application/json and text/event-stream",
        ));
    }
    if !has_content_type(&request.headers, JSON) {
        return Err(plain(
            415,
            "Unsupported Media Type: Content-Type must be application/json",
        ));
    }
    let bytes = match exchange.read_body(MOST_BODY) {
        Ok(bytes) => bytes,
        Err(HttpError::TooLarge(_)) => {
            exchange.close_after();
            let text = format!("Payload Too Large: request body exceeds {MOST_BODY} bytes");
            return Err(plain(413, text.as_str()));
        }
        Err(error) => return Ok(Err(error)),
    };
    let unreadable = |reason: &str| {
        let text = format!("fail to deserialize request body {reason}");
        plain(415, text.as_str())
    };
    let body = match parse(bytes.as_slice()) {
        Ok(body) => body,
        Err(reason) => return Err(unreadable(reason.as_str())),
    };
    let message = protocol::read_message(&body);
    if message == Message::Unrecognized {
        return Err(unreadable("unrecognized JSON-RPC message"));
    }
    let own_headers = &request.headers;
    if !headers::needs_session(own_headers, Some(&message))? {
        headers::check_standard(own_headers, &body, &message)?;
        return inline(site, message, exchange);
    }
    if let Some(id) = headers::text_of(own_headers, SESSION) {
        let Some(session) = site.sessions.find(id) else {
            return Err(unknown_session());
        };
        headers::check_standard(own_headers, &body, &message)?;
        site.sessions.touch(&session);
        return in_session(site, &session, message, exchange);
    }
    let Message::Request {
        id,
        method,
        request: wanted,
        meta,
    } = message
    else {
        return Err(no_session_id());
    };
    if wanted == Method::Discover {
        let message = Message::Request {
            id,
            method,
            request: wanted,
            meta,
        };
        headers::check_standard(own_headers, &body, &message)?;
        return inline(site, message, exchange);
    }
    if !matches!(wanted, Method::Initialize { .. }) {
        return Err(no_session_id());
    }
    let opening = Message::Request {
        id: id.clone(),
        method: method.clone(),
        request: wanted.clone(),
        meta: meta.clone(),
    };
    headers::check_standard(own_headers, &body, &opening)?;
    let size = match body.get("params") {
        Some(params) => params.to_text().len(),
        None => 0,
    };
    let (session, forgotten) = match site.sessions.create(size) {
        Ok(created) => created,
        Err(error) => {
            log::warn(format!("сессия не создана: {error}"));
            return Err(plain(500, "Encounter an error when create session"));
        }
    };
    site.forget(forgotten);
    site.tools.dedup.register(session.id.as_str());
    let work = Conversation::new().answer(&site.tools, id, wanted, method.as_str(), &meta);
    let Work::Answer(text) = work else {
        return Err(Response::new(500));
    };
    let mut stream = event_stream_headers();
    stream.push(SESSION, session.id.as_str());
    Ok(send_first(exchange, &stream, text.as_str()))
}

/// Ответ на `initialize`: номеров запросов у него ещё нет.
fn send_first(exchange: &mut Exchange, headers: &Headers, text: &str) -> Result<(), HttpError> {
    exchange.start_stream(200, headers)?;
    exchange.send_event(&priming("0".to_string()))?;
    exchange.send_event(&Event::new(text))?;
    exchange.finish()
}

fn priming(id: String) -> Event {
    let mut event = Event::new("");
    event.id = Some(id);
    event.retry = Some(RETRY);
    event
}

/// Запрос, у которого версия и возможности клиента лежат в нём самом. Статус зависит от
/// ответа, поэтому сначала вычисляется ответ.
fn inline(site: &Site, message: Message, exchange: &mut Exchange) -> Handled {
    let (id, method, request, meta) = match message {
        Message::Request {
            id,
            method,
            request,
            meta,
        } => (id, method, request, meta),
        Message::Notification => return Ok(exchange.respond(&Response::new(202))),
        _ => {
            let error = crate::rpc::RpcError::new(
                crate::rpc::INVALID_REQUEST,
                "stateless server does not accept JSON-RPC responses".to_string(),
            );
            return Err(Response::json(400, crate::rpc::error(None, error)));
        }
    };
    let text = answer_inline(site, id, method.as_str(), request, &meta);
    let status = headers::status_of(text.as_str(), &meta);
    if status != 200 {
        return Err(Response::json(status, text));
    }
    let send = |exchange: &mut Exchange| {
        exchange.start_stream(200, &event_stream_headers())?;
        exchange.send_event(&Event::new(text.as_str()))?;
        exchange.finish()
    };
    Ok(send(exchange))
}

fn answer_inline(site: &Site, id: Json, method: &str, request: Method, meta: &Meta) -> String {
    // Полный `_meta` прежней версии — тоже запрос без сессии, но с прежними методами.
    let mut conversation = match &meta.version {
        Some(version) if protocol::is_session_version(version.as_str()) => {
            Conversation::in_session()
        }
        _ => Conversation::inline(),
    };
    let work = conversation.answer(&site.tools, id, request, method, meta);
    match work {
        Work::Call(call) => {
            let outcome = site
                .tools
                .call(call.name.as_str(), call.arguments.as_ref(), None);
            protocol::call_answer(&call, outcome)
        }
        Work::Answer(text) => text,
        Work::Nothing => String::new(),
    }
}

fn in_session(
    site: &Site,
    session: &Arc<Session>,
    message: Message,
    exchange: &mut Exchange,
) -> Handled {
    let Message::Request {
        id,
        method,
        request,
        meta,
    } = message
    else {
        return Ok(exchange.respond(&Response::new(202)));
    };
    let (number, owner) = session.begin();
    let outcome = write_reply(site, session, exchange, number, owner, || {
        Conversation::in_session().answer(&site.tools, id, request, method.as_str(), &meta)
    });
    session.end_writing();
    Ok(outcome)
}

/// Отдаёт ответ сессии потоком событий. Если клиент пропал, ответ всё равно вычисляется и
/// ждёт его в сессии.
fn write_reply<F: FnOnce() -> Work>(
    site: &Site,
    session: &Arc<Session>,
    exchange: &mut Exchange,
    number: u64,
    owner: u64,
    answer: F,
) -> Result<(), HttpError> {
    let mut outcome = exchange.start_stream(200, &event_stream_headers());
    if outcome.is_ok() {
        outcome = exchange.send_event(&priming(format!("0/{number}")));
    }
    let text = Arc::new(match answer() {
        Work::Answer(text) => text,
        Work::Nothing => String::new(),
        Work::Call(call) => {
            let started = site.tools.start(
                call.name.as_str(),
                call.arguments.as_ref(),
                Some(session.id.as_str()),
            );
            let answer = match started {
                Err(error) => Err(error),
                Ok(pending) => loop {
                    if let Some(answer) = site.tools.wait(&pending, PING_TIME) {
                        break answer;
                    }
                    if outcome.is_ok() {
                        outcome = exchange.send(PING.as_bytes());
                    }
                },
            };
            protocol::call_answer(&call, answer)
        }
    });
    if !session.complete(number, owner, &text) {
        // Ответ уже забрал другой поток.
        outcome?;
        return exchange.finish();
    }
    outcome?;
    let mut event = Event::new(text.as_str());
    event.id = Some(format!("1/{number}"));
    exchange.send_event(&event)?;
    exchange.finish()
}

fn get(site: &Site, request: &Request, exchange: &mut Exchange) -> Handled {
    if !accepts(&request.headers, EVENTS) {
        return Err(plain(
            406,
            "Not Acceptable: Client must accept text/event-stream",
        ));
    }
    if !headers::needs_session(&request.headers, None)? {
        return Err(not_allowed());
    }
    let Some(id) = headers::text_of(&request.headers, SESSION) else {
        return Err(no_session_id());
    };
    let Some(session) = site.sessions.find(id) else {
        return Err(unknown_session());
    };
    headers::check_version(&request.headers, false)?;
    site.sessions.touch(&session);
    let last = match headers::text_of(&request.headers, "last-event-id") {
        None => None,
        Some(text) => match EventId::read(text) {
            Some(id) => Some(id),
            // Ошибка заставила бы клиента вечно повторять тот же запрос.
            None => return Ok(send_nothing(exchange)),
        },
    };
    if let Some(EventId {
        index,
        request: Some(number),
    }) = last
    {
        return Ok(repeat(&session, exchange, number, index));
    }
    let from = last.map(|id| id.index);
    let (stream, index) = match session.listen(from) {
        Ok(opened) => opened,
        Err(reason) => {
            log::warn(format!("поток уведомлений не продолжен: {reason}"));
            return Ok(send_nothing(exchange));
        }
    };
    site.admit(&session, stream);
    let outcome = listen(site, &session, exchange, stream, index, from.is_none());
    site.dismiss(&session, stream);
    Ok(outcome)
}

fn send_nothing(exchange: &mut Exchange) -> Result<(), HttpError> {
    exchange.start_stream(200, &event_stream_headers())?;
    exchange.finish()
}

/// Отдаёт уведомления, пока клиент слушает.
fn listen(
    site: &Site,
    session: &Arc<Session>,
    exchange: &mut Exchange,
    stream: u64,
    mut index: usize,
    is_new: bool,
) -> Result<(), HttpError> {
    exchange.start_stream(200, &event_stream_headers())?;
    if is_new {
        exchange.send_event(&priming("0".to_string()))?;
    }
    let mut written = Instant::now();
    loop {
        match session.wait_notice(stream, index, LOOK_TIME) {
            Turn::End => break,
            Turn::Message(number, text) => {
                let mut event = Event::new(text.as_str());
                event.id = Some(number.to_string());
                exchange.send_event(&event)?;
                written = Instant::now();
                index = number + 1;
            }
            Turn::Nothing => {
                if exchange.is_peer_gone() {
                    return Ok(());
                }
                if exchange.is_stopping() || site.sessions.is_idle(session) {
                    break;
                }
            }
        }
        if written.elapsed() >= PING_TIME {
            exchange.send(PING.as_bytes())?;
            written = Instant::now();
        }
    }
    exchange.finish()
}

/// Повторяет ответ на запрос `number`, начиная с события `index`.
fn repeat(
    session: &Arc<Session>,
    exchange: &mut Exchange,
    number: u64,
    index: usize,
) -> Result<(), HttpError> {
    let Some(owner) = session.take_over(number) else {
        return send_nothing(exchange);
    };
    exchange.start_stream(200, &event_stream_headers())?;
    if index == 0 {
        exchange.send_event(&priming(format!("0/{number}")))?;
    }
    let mut written = Instant::now();
    loop {
        match session.wait_reply(number, owner, LOOK_TIME) {
            Turn::End => break,
            Turn::Message(at, text) => {
                if index < at {
                    let mut event = Event::new(text.as_str());
                    event.id = Some(format!("{at}/{number}"));
                    exchange.send_event(&event)?;
                }
                break;
            }
            Turn::Nothing => {
                if exchange.is_peer_gone() || exchange.is_stopping() {
                    return Ok(());
                }
            }
        }
        if written.elapsed() >= PING_TIME {
            exchange.send(PING.as_bytes())?;
            written = Instant::now();
        }
    }
    exchange.finish()
}

fn delete(site: &Site, request: &Request, exchange: &mut Exchange) -> Handled {
    if !headers::needs_session(&request.headers, None)? {
        return Err(not_allowed());
    }
    let Some(id) = headers::text_of(&request.headers, SESSION) else {
        return Err(no_session_id());
    };
    headers::check_version(&request.headers, false)?;
    if !site.sessions.close(id) {
        log::warn("сессия MCP закрыта, хотя клиент дочитал не все ответы".to_string());
    }
    site.tools.dedup.forget(id);
    Ok(exchange.respond(&Response::new(202)))
}
