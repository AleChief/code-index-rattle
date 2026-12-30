//! Локальный HTTP демона. Пути, статусы и тела — как у оригинала.

use crate::clock;
use crate::ipc::{Health, PathInfo, PathStatus, ReloadReport, stopping};
use crate::signal::Signal;
use crate::state::State;
use ci_http::{Exchange, HttpError, OriginRules, Request, Response, check_service, query_pairs};
use ci_json::Json;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Сколько `/path-status` ждёт сверки папки с диском.
const CHECK_TIME: Duration = Duration::from_secs(1);

/// Что HTTP просит у основного потока.
pub enum Command {
    Reload(Sender<ReloadReport>),
    Stop(Sender<()>),
}

/// Общее для основного потока, потоков папок и HTTP.
pub struct Shared {
    pub version: String,
    pub state: State,
    /// Сигналы потоков папок.
    pub signals: Mutex<Vec<(String, Arc<Signal>)>>,
    pub commands: Mutex<Sender<Command>>,
}

impl Shared {
    fn signal(&self, path: &str) -> Option<Arc<Signal>> {
        let signals = match self.signals.lock() {
            Ok(signals) => signals,
            Err(error) => error.into_inner(),
        };
        for (known, signal) in signals.iter() {
            if known.as_str() == path {
                return Some(signal.clone());
            }
        }
        None
    }

    /// Передаёт команду. `None` — основной поток уже закончил работу.
    fn send(&self, command: Command) -> Option<()> {
        let commands = match self.commands.lock() {
            Ok(commands) => commands,
            Err(error) => error.into_inner(),
        };
        commands.send(command).ok()
    }
}

/// Дождаться ответа основного потока.
fn receive<T>(receiver: Receiver<T>) -> Option<T> {
    receiver.recv().ok()
}

pub fn handle(
    shared: &Shared,
    request: &Request,
    exchange: &mut Exchange,
) -> Result<(), HttpError> {
    // Страница чужого сайта не должна узнать о папках даже через подмену имени на 127.0.0.1.
    if let Err(response) = check_service(request, &OriginRules::local()) {
        return exchange.respond(&response);
    }
    let allowed = match request.path.as_str() {
        "/health" | "/update-status" | "/path-status" => "GET,HEAD",
        "/reload" | "/stop" => "POST",
        _ => return exchange.respond(&Response::new(404)),
    };
    let method = request.method.as_str();
    let is_allowed = match allowed {
        "POST" => method == "POST",
        _ => method == "GET" || method == "HEAD",
    };
    if !is_allowed {
        return exchange.respond(&Response::new(405).with_header("allow", allowed));
    }
    // `Origin` у POST ставит только браузер, а он демону не клиент.
    if method == "POST" && request.headers.get("origin").is_some() {
        return exchange.respond(&Response::text(
            403,
            "Forbidden: Origin header is not allowed",
        ));
    }
    let response = match request.path.as_str() {
        "/health" => json(200, &health(shared).to_json()),
        // Проверки обновлений в порте нет: она требует TLS.
        "/update-status" => json(200, &Json::Null),
        "/path-status" => path_status(shared, request.query.as_str()),
        "/reload" => reload(shared),
        _ => stop(shared),
    };
    exchange.respond(&response)
}

fn json(status: u16, body: &Json) -> Response {
    Response::json(status, body.to_text())
}

fn health(shared: &Shared) -> Health {
    Health {
        status: "running".to_string(),
        version: shared.version.clone(),
        pid: std::process::id(),
        uptime_sec: match shared.state.started.elapsed() {
            Ok(time) => time.as_secs(),
            Err(_) => 0,
        },
        started_at: clock::rfc3339(shared.state.started),
        paths: shared.state.all(),
    }
}

fn path_status(shared: &Shared, query: &str) -> Response {
    let mut path = None;
    let mut waited = Duration::ZERO;
    for (name, value) in query_pairs(query) {
        if name.as_str() == "waited_ms" {
            waited = Duration::from_millis(value.parse().unwrap_or(0));
        }
        if name.as_str() != "path" {
            continue;
        }
        if path.is_some() {
            return Response::text(
                400,
                "Failed to deserialize query string: duplicate field `path`",
            );
        }
        path = Some(value);
    }
    let Some(path) = path else {
        return Response::text(
            400,
            "Failed to deserialize query string: missing field `path`",
        );
    };
    if let Some(tracked) = shared.state.tracked(path.as_str()) {
        // Слежение идёт опросом, поэтому перед ответом папка сверяется с диском.
        if let Some(signal) = shared.signal(tracked.as_str()) {
            let now = Instant::now();
            signal.ask(CHECK_TIME, now.checked_sub(waited).unwrap_or(now));
        }
        if let Some(mut info) = shared.state.get(tracked.as_str()) {
            info.last_ready_at = None;
            return json(200, &info.to_json());
        }
    }
    let info = PathInfo {
        path,
        status: PathStatus::NotStarted,
        progress: None,
        error: Some(
            "Путь не отслеживается демоном — добавьте его в daemon.toml и вызовите reload"
                .to_string(),
        ),
        last_ready_at: None,
        unread_files: None,
    };
    json(200, &info.to_json())
}

fn reload(shared: &Shared) -> Response {
    let (sender, receiver) = channel();
    let failure = if shared.send(Command::Reload(sender)).is_none() {
        "Runner демона не принимает команды"
    } else {
        match receive(receiver) {
            Some(report) => return json(200, &report.to_json()),
            None => "Runner демона не ответил на reload",
        }
    };
    let report = ReloadReport {
        error: Some(failure.to_string()),
        ..ReloadReport::default()
    };
    json(503, &report.to_json())
}

fn stop(shared: &Shared) -> Response {
    let (sender, receiver) = channel();
    if shared.send(Command::Stop(sender)).is_some() && receive(receiver).is_some() {
        return json(200, &stopping(true));
    }
    json(503, &stopping(false))
}
