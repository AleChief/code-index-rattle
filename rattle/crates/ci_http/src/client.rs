//! Клиент: запросы по `http://` с повторным использованием соединений.

use crate::error::{HttpError, refused};
use crate::head::parse_response;
use crate::headers::{Framing, Headers, framing, is_token};
use crate::message::{has_body, push_header, push_headers, reason};
use crate::uri::{parse_uri, split_authority};
use crate::wire::{Body, Deadline, Probe, Wire};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Ответов `1xx` перед настоящим больше не бывает.
const MAX_INTERIM: usize = 16;

#[derive(Debug, Clone, Copy)]
pub struct ClientConfig {
    pub connect_time: Duration,
    /// Срок на весь запрос вместе с соединением и телом ответа.
    pub time: Duration,
    /// Байтов в теле ответа.
    pub max_body: usize,
    /// Байтов в заголовках ответа.
    pub max_head: usize,
    /// Сколько соединение хранится без дела и сколько таких соединений хранится.
    pub idle_time: Duration,
    pub max_idle: usize,
}

impl ClientConfig {
    pub fn new() -> ClientConfig {
        ClientConfig {
            connect_time: Duration::from_secs(5),
            time: Duration::from_secs(30),
            max_body: 64 * 1024 * 1024,
            max_head: 64 * 1024,
            idle_time: Duration::from_secs(60),
            max_idle: 32,
        }
    }
}

/// Запрос клиента.
#[derive(Debug, Clone)]
pub struct Call {
    pub method: String,
    /// `http://хост:порт/путь?запрос`
    pub url: String,
    pub headers: Headers,
    pub body: Vec<u8>,
    /// Вместо общих значений из `ClientConfig`.
    pub time: Option<Duration>,
    pub max_body: Option<usize>,
}

impl Call {
    pub fn get(url: &str) -> Call {
        Call {
            method: "GET".to_string(),
            url: url.to_string(),
            headers: Headers::new(),
            body: Vec::new(),
            time: None,
            max_body: None,
        }
    }

    pub fn post(url: &str, content_type: &str, body: Vec<u8>) -> Call {
        let mut call = Call::get(url);
        call.method = "POST".to_string();
        call.headers.push("content-type", content_type);
        call.body = body;
        call
    }

    pub fn post_json(url: &str, body: &str) -> Call {
        Call::post(url, "application/json", body.as_bytes().to_vec())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub status: u16,
    pub headers: Headers,
    pub body: Vec<u8>,
}

impl Answer {
    pub fn is_success(&self) -> bool {
        self.status >= 200 && self.status < 300
    }

    /// Тело как текст; байты не из UTF-8 заменяются на U+FFFD.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(self.body.as_slice()).to_string()
    }

    /// `404 Not Found`
    pub fn status_text(&self) -> String {
        let reason = reason(self.status);
        format!(
            "{} {}",
            self.status,
            if reason.is_empty() {
                "<unknown status code>"
            } else {
                reason
            }
        )
    }
}

/// Соединение, готовое к новому запросу.
struct Idle {
    host: String,
    wire: Wire,
    since: Instant,
}

/// Клиент. Один на все потоки: соединения берутся из общего запаса.
pub struct Client {
    config: ClientConfig,
    idle: Mutex<Vec<Idle>>,
}

impl Client {
    pub fn new(config: ClientConfig) -> Client {
        Client {
            config,
            idle: Mutex::new(Vec::new()),
        }
    }

    /// Отправляет запрос и читает ответ целиком. Любой статус — не ошибка.
    pub fn send(&self, call: &Call) -> Result<Answer, HttpError> {
        let mut incoming = self.open(call)?;
        let limit = call.max_body.unwrap_or(self.config.max_body);
        let body = incoming
            .body
            .read_all(&mut incoming.wire, limit, incoming.deadline)?;
        if incoming.is_reusable && incoming.wire.unread().is_empty() {
            self.keep(incoming.host, incoming.wire);
        }
        Ok(Answer {
            status: incoming.status,
            headers: incoming.headers,
            body,
        })
    }

    /// Отправляет запрос и читает только заголовки ответа. Нужен для потоков.
    pub fn open(&self, call: &Call) -> Result<Incoming, HttpError> {
        let url = parse_url(call.url.as_str())?;
        let deadline = Deadline::after(call.time.unwrap_or(self.config.time));
        let bytes = request_bytes(call, &url)?;
        let is_head = call.method.as_str() == "HEAD";
        // Повторять можно только то, что не меняет состояние сервера.
        let is_repeatable = is_head || call.method.as_str() == "GET";
        while let Some(wire) = self.take_idle(url.host.as_str()) {
            match talk(wire, bytes.as_slice(), deadline, is_head, &self.config) {
                Ok(incoming) => return Ok(incoming.at_host(url.host)),
                // Сервер закрыл соединение как раз перед нашим запросом.
                Err(HttpError::Closed) if is_repeatable => {}
                Err(error) => return Err(error),
            }
        }
        let wire = Wire::new(connect(&url, self.config.connect_time, deadline)?);
        let incoming = talk(wire, bytes.as_slice(), deadline, is_head, &self.config)?;
        Ok(incoming.at_host(url.host))
    }

    /// Живое соединение из запаса.
    fn take_idle(&self, host: &str) -> Option<Wire> {
        loop {
            let found = self.pick_idle(host)?;
            // Данные без запроса — чужой или лишний ответ, такое соединение не годится.
            if found.wire.probe() == Probe::Quiet {
                return Some(found.wire);
            }
        }
    }

    /// Последнее из отложенных соединений с этим хостом. Заодно выбрасывает устаревшие.
    fn pick_idle(&self, host: &str) -> Option<Idle> {
        let mut idle = match self.idle.lock() {
            Ok(idle) => idle,
            Err(error) => error.into_inner(),
        };
        let mut i = idle.len();
        while i > 0 {
            i -= 1;
            let is_old = idle[i].since.elapsed() >= self.config.idle_time;
            if is_old {
                idle.remove(i);
            } else if idle[i].host.as_str() == host {
                return Some(idle.remove(i));
            }
        }
        None
    }

    fn keep(&self, host: String, wire: Wire) {
        let mut idle = match self.idle.lock() {
            Ok(idle) => idle,
            Err(error) => error.into_inner(),
        };
        if self.config.max_idle == 0 {
            return;
        }
        if idle.len() >= self.config.max_idle {
            idle.remove(0);
        }
        idle.push(Idle {
            host,
            wire,
            since: Instant::now(),
        });
    }
}

/// Ответ, тело которого ещё читается.
pub struct Incoming {
    pub status: u16,
    pub headers: Headers,
    wire: Wire,
    body: Body,
    host: String,
    deadline: Deadline,
    is_reusable: bool,
}

impl Incoming {
    fn at_host(mut self, host: String) -> Incoming {
        self.host = host;
        self
    }

    /// Очередная часть тела, не длиннее 16 КиБ; пустая — ответ кончился. Срок `time`
    /// отсчитывается заново при каждом вызове.
    pub fn read_piece(&mut self, time: Duration) -> Result<Vec<u8>, HttpError> {
        self.body
            .read_piece(&mut self.wire, 16 * 1024, Deadline::after(time))
    }

    /// Остаток тела в пределах срока всего запроса.
    pub fn read_all(&mut self, limit: usize) -> Result<Vec<u8>, HttpError> {
        self.body.read_all(&mut self.wire, limit, self.deadline)
    }
}

struct Url {
    /// Хост с портом, как в заголовке `Host`.
    host: String,
    name: String,
    port: u16,
    target: String,
}

fn parse_url(text: &str) -> Result<Url, HttpError> {
    let wrong = |why: &str| Err(HttpError::Usage(format!("адрес {:?}: {}", text, why)));
    // Пробелы, управляющие знаки и буквы не из ASCII в адресе кодируются.
    let mut clean = String::with_capacity(text.len());
    for byte in text.as_bytes() {
        if *byte > 0x20 && *byte < 0x7F && *byte != b'"' {
            clean.push(*byte as char);
        } else {
            clean.push_str(format!("%{:02X}", *byte).as_str());
        }
    }
    let uri = match parse_uri(clean.as_str()) {
        Some(uri) => uri,
        None => return wrong("не разбирается"),
    };
    if uri.scheme.as_str() != "http" {
        return wrong("поддерживается только http://");
    }
    if uri.authority.contains('@') {
        return wrong("имя и пароль не поддерживаются");
    }
    let authority = split_authority(uri.authority.as_str());
    let has_port = uri.authority.len() > authority.host.len();
    if authority.host.is_empty() || (has_port && authority.port.is_none()) {
        return wrong("нет хоста или порт неверен");
    }
    let port = authority.port.unwrap_or(80);
    let mut host = authority.host.clone();
    if port != 80 {
        host.push_str(format!(":{}", port).as_str());
    }
    let mut target = uri.path;
    if !uri.query.is_empty() {
        target.push('?');
        target.push_str(uri.query.as_str());
    }
    let name = authority
        .host
        .trim_matches('[')
        .trim_matches(']')
        .to_string();
    Ok(Url {
        host,
        name,
        port,
        target,
    })
}

fn request_bytes(call: &Call, url: &Url) -> Result<Vec<u8>, HttpError> {
    if !is_token(call.method.as_bytes()) {
        return Err(HttpError::Usage(format!(
            "недопустимый метод {:?}",
            call.method
        )));
    }
    let mut out = format!("{} {} HTTP/1.1\r\n", call.method, url.target).into_bytes();
    push_headers(&mut out, &call.headers)?;
    if call.headers.get("accept").is_none() {
        push_header(&mut out, "accept", "*/*");
    }
    if call.headers.get("host").is_none() {
        push_header(&mut out, "host", url.host.as_str());
    }
    if !call.body.is_empty() || call.method.as_str() == "POST" {
        push_header(
            &mut out,
            "content-length",
            call.body.len().to_string().as_str(),
        );
    }
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(call.body.as_slice());
    Ok(out)
}

fn connect(url: &Url, time: Duration, deadline: Deadline) -> Result<TcpStream, HttpError> {
    let mut addresses: Vec<SocketAddr> = Vec::new();
    if let Ok(ip) = url.name.parse::<IpAddr>() {
        addresses.push(SocketAddr::new(ip, url.port));
    } else {
        match (url.name.as_str(), url.port).to_socket_addrs() {
            Ok(found) => {
                for address in found {
                    addresses.push(address);
                }
            }
            Err(error) => return Err(HttpError::Connect(error.to_string())),
        }
    }
    let mut last = "у имени нет адресов".to_string();
    for address in addresses {
        let left = match deadline.left()? {
            Some(left) => left.min(time),
            None => time,
        };
        match TcpStream::connect_timeout(&address, left) {
            Ok(stream) => return Ok(stream),
            Err(error) => last = format!("{}: {}", address, error),
        }
    }
    deadline.left()?;
    Err(HttpError::Connect(last))
}

/// Шлёт запрос и читает заголовки ответа. `Closed` — сервер не ответил ничего.
fn talk(
    mut wire: Wire,
    bytes: &[u8],
    deadline: Deadline,
    is_head: bool,
    config: &ClientConfig,
) -> Result<Incoming, HttpError> {
    // Сервер мог отказать, не дочитав тела: тогда запись обрывается, но ответ уже есть.
    let written = wire.write(bytes, config.time, deadline);
    let is_written = match written {
        Ok(()) => true,
        Err(HttpError::Closed) => false,
        Err(error) => return Err(error),
    };
    let mut interim = 0;
    loop {
        let head = match wire.read_head(config.max_head, deadline)? {
            Some(head) => parse_response(head.as_slice()).map_err(refused)?,
            None => return Err(HttpError::Closed),
        };
        if head.status < 200 {
            interim += 1;
            if head.status == 101 || interim > MAX_INTERIM {
                return Err(HttpError::Usage(format!(
                    "неожиданный ответ {}",
                    head.status
                )));
            }
            continue;
        }
        let framing = if is_head || !has_body(head.status) {
            None
        } else {
            match framing(&head.headers, head.minor).map_err(refused)? {
                Some(framing) => Some(framing),
                None => Some(Framing::UntilClose),
            }
        };
        let keeps_alive = if head.minor > 0 {
            !head.headers.has_word("connection", "close")
        } else {
            head.headers.has_word("connection", "keep-alive")
        };
        return Ok(Incoming {
            status: head.status,
            is_reusable: keeps_alive && is_written && framing != Some(Framing::UntilClose),
            headers: head.headers,
            body: Body::new(framing),
            wire,
            host: String::new(),
            deadline,
        });
    }
}
