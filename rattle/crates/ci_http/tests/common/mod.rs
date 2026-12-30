//! Сервер для проверок и обмен с ним сырыми байтами.
#![allow(dead_code)]

use ci_http::{Config, Event, Exchange, HttpError, Request, Response, Server, Stopper};
use ci_http::{PING, event_stream_headers};
use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

/// Что сервер проверок запоминает между запросами.
pub struct State {
    pub requests: AtomicUsize,
    pub gone: AtomicUsize,
}

pub fn handle(state: &State, request: &Request, exchange: &mut Exchange) -> Result<(), HttpError> {
    state.requests.fetch_add(1, Ordering::SeqCst);
    match request.path.as_str() {
        "/health" => exchange.respond(&Response::json(200, "{\"ok\":true}".to_string())),
        "/echo" => {
            let body = exchange.read_body(100_000)?;
            let mut response = Response::new(200);
            response.body = body;
            exchange.respond(&response)
        }
        "/describe" => {
            let mut text = format!("{} {} ?{}\n", request.method, request.path, request.query);
            for (name, value) in &request.headers.list {
                text.push_str(format!("{}={}\n", name, value).as_str());
            }
            exchange.respond(&Response::text(200, text.as_str()))
        }
        "/unread" => exchange.respond(&Response::text(403, "no")),
        "/pieces" => {
            let mut sizes = 0;
            loop {
                let piece = exchange.read_piece()?;
                if piece.is_empty() {
                    break;
                }
                sizes += piece.len();
            }
            exchange.respond(&Response::text(200, sizes.to_string().as_str()))
        }
        "/events" => {
            exchange.start_stream(200, &event_stream_headers())?;
            exchange.send(PING.as_bytes())?;
            exchange.send_event(&Event::new("{\"n\":1}"))
        }
        "/broken" => {
            exchange.start_stream(200, &event_stream_headers())?;
            exchange.send(b"half")?;
            Err(HttpError::Usage("середина".to_string()))
        }
        "/wait" => {
            // Поток, который живёт, пока клиент на месте и сервер работает.
            exchange.start_stream(200, &event_stream_headers())?;
            while !exchange.is_stopping() {
                if exchange.is_peer_gone() {
                    state.gone.fetch_add(1, Ordering::SeqCst);
                    return Ok(());
                }
                thread::sleep(Duration::from_millis(10));
            }
            exchange.send_event(&Event::new("bye"))
        }
        "/flood" => {
            // Пишет, пока получается.
            exchange.start_stream(200, &event_stream_headers())?;
            loop {
                if let Err(error) = exchange.send(&[b'x'; 65_536]) {
                    state.gone.fetch_add(1, Ordering::SeqCst);
                    return Err(error);
                }
            }
        }
        "/slow" => {
            thread::sleep(Duration::from_millis(500));
            exchange.respond(&Response::text(200, "slow"))
        }
        "/inject" => exchange.respond(&Response::new(200).with_header("x", "a\r\nset-cookie: b")),
        "/length" => exchange.respond(&Response::new(200).with_header("Content-Length", "1")),
        "/silent" => Ok(()),
        "/empty" => exchange.respond(&Response::new(204)),
        "/twice" => {
            exchange.respond(&Response::text(200, "one"))?;
            match exchange.respond(&Response::text(200, "two")) {
                Err(HttpError::Usage(_)) => Ok(()),
                _ => panic!("второй ответ на один запрос"),
            }
        }
        _ => exchange.respond(&Response::text(404, "no such path")),
    }
}

pub struct Running {
    pub address: SocketAddr,
    pub state: Arc<State>,
    pub stopper: Stopper,
    thread: thread::JoinHandle<usize>,
}

impl Running {
    pub fn url(&self, path: &str) -> String {
        format!("http://{}{}", self.address, path)
    }

    /// Останавливает сервер и возвращает число незакрытых соединений.
    pub fn stop(self) -> usize {
        self.stopper.stop();
        self.thread.join().unwrap()
    }
}

pub fn start(config: Config) -> Running {
    let server = Server::bind("127.0.0.1:0".parse().unwrap(), config).unwrap();
    let state = Arc::new(State {
        requests: AtomicUsize::new(0),
        gone: AtomicUsize::new(0),
    });
    let address = server.address();
    let stopper = server.stopper();
    let shared = Arc::clone(&state);
    let thread = thread::spawn(move || server.run(shared, handle));
    Running {
        address,
        state,
        stopper,
        thread,
    }
}

pub fn connect(address: SocketAddr) -> TcpStream {
    let stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    stream
}

/// Читает до закрытия соединения. Заголовок `date` выбрасывается: он всегда разный.
pub fn read_rest(stream: &mut TcpStream) -> String {
    let mut bytes = Vec::new();
    let mut piece = [0u8; 4096];
    loop {
        match stream.read(&mut piece) {
            Ok(0) | Err(_) => break,
            Ok(count) => bytes.extend_from_slice(&piece[..count]),
        }
    }
    let mut out = String::new();
    for line in String::from_utf8_lossy(&bytes).split_inclusive('\n') {
        if !line.starts_with("date: ") {
            out.push_str(line);
        }
    }
    out
}

/// Шлёт байты, закрывает свою сторону и возвращает всё, что ответил сервер.
pub fn ask(address: SocketAddr, bytes: &[u8]) -> String {
    let mut stream = connect(address);
    let _ = stream.write_all(bytes);
    let _ = stream.shutdown(Shutdown::Write);
    read_rest(&mut stream)
}

/// Статусы всех ответов подряд: `200 400`.
pub fn statuses(answer: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for part in answer.split("HTTP/1.1 ").skip(1) {
        out.push(&part[..3]);
    }
    out.join(" ")
}
